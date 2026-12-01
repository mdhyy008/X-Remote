package main

import (
	crand "crypto/rand"
	"encoding/hex"
	"encoding/json"
	"log"
	"math/rand/v2"
	"net"
	"net/http"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/gorilla/websocket"
)

// Config 中继的运行参数，由命令行 flag 决定。
type Config struct {
	MaxSessionsPerHost int           // 每台被控端并发会话上限
	AttachTimeout      time.Duration // 主控端等待被控端回拨的超时
	MaxConnsPerIP      int           // 单 IP 并发连接上限
	MaxMessageBytes    int64         // 单条 WS 消息上限
}

type hostConn struct {
	id     string
	name   string
	os     string
	ws     *websocket.Conn
	ctrlMu sync.Mutex // 串行化控制通道写（incoming / registered）
}

func (hc *hostConn) writeJSON(v any) {
	hc.ctrlMu.Lock()
	defer hc.ctrlMu.Unlock()
	_ = hc.ws.SetWriteDeadline(time.Now().Add(10 * time.Second))
	_ = hc.ws.WriteJSON(v)
}

// pendingClient 是一条已进入排队、等待被控端回拨 tunnel 的主控端连接。
type pendingClient struct {
	id     string // 目标被控端 ID
	client *websocket.Conn
	peer   string
	paired bool                    // 已由 HandleTunnel 抢占
	tunnel chan *websocket.Conn    // 回拨连接投递
	done   chan struct{}           // 会话结束通知
}

type Hub struct {
	cfg Config

	mu        sync.Mutex
	hosts     map[string]*hostConn        // 被控端 ID -> 控制通道
	pending   map[string]*pendingClient   // 会话 sid -> 等待回拨的主控端
	sessions  map[string]map[string]bool  // 被控端 ID -> 活跃 sid 集合
	connsByIP map[string]int              // 单 IP 并发连接计数
}

func NewHub(cfg Config) *Hub {
	return &Hub{
		cfg:       cfg,
		hosts:     make(map[string]*hostConn),
		pending:   make(map[string]*pendingClient),
		sessions:  make(map[string]map[string]bool),
		connsByIP: make(map[string]int),
	}
}

var upgrader = websocket.Upgrader{
	ReadBufferSize:  64 << 10,
	WriteBufferSize: 64 << 10,
	CheckOrigin:     func(*http.Request) bool { return true },
}

// acquireIP 计入一次并发连接；返回 false 表示超过单 IP 上限。
func (h *Hub) acquireIP(r *http.Request) (func(), bool) {
	ip := clientIP(r)
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.connsByIP[ip] >= h.cfg.MaxConnsPerIP {
		return nil, false
	}
	h.connsByIP[ip]++
	return func() {
		h.mu.Lock()
		if h.connsByIP[ip]--; h.connsByIP[ip] <= 0 {
			delete(h.connsByIP, ip)
		}
		h.mu.Unlock()
	}, true
}

func clientIP(r *http.Request) string {
	if xff := r.Header.Get("X-Forwarded-For"); xff != "" {
		if i := strings.IndexByte(xff, ','); i >= 0 {
			return strings.TrimSpace(xff[:i])
		}
		return strings.TrimSpace(xff)
	}
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		return r.RemoteAddr
	}
	return host
}

// HandleHost 处理被控端常驻控制通道：注册、心跳、接收回拨指令。
func (h *Hub) HandleHost(w http.ResponseWriter, r *http.Request) {
	release, ok := h.acquireIP(r)
	if !ok {
		http.Error(w, "too many connections", http.StatusTooManyRequests)
		return
	}
	defer release()

	ws, err := upgrader.Upgrade(w, r, nil)
	if err != nil {
		return
	}
	defer ws.Close()
	ws.SetReadLimit(h.cfg.MaxMessageBytes)

	_ = ws.SetReadDeadline(time.Now().Add(10 * time.Second))
	_, data, err := ws.ReadMessage()
	if err != nil {
		return
	}
	var reg struct {
		T    string `json:"t"`
		ID   string `json:"id"`
		Name string `json:"name"`
		OS   string `json:"os"`
	}
	if json.Unmarshal(data, &reg) != nil || reg.T != "register" {
		_ = ws.WriteJSON(map[string]any{"t": "error", "message": "需要先注册"})
		log.Printf("控制通道注册失败：%s", clientIP(r))
		return
	}

	h.mu.Lock()
	id := reg.ID
	if !validID(id) {
		id = ""
	}
	if id == "" {
		for {
			id = newID()
			if _, exists := h.hosts[id]; !exists {
				break
			}
		}
	}
	old := h.hosts[id]
	hc := &hostConn{id: id, name: reg.Name, os: reg.OS, ws: ws}
	h.hosts[id] = hc
	h.mu.Unlock()

	if old != nil {
		// 同 ID 重连：踢掉旧连接，新连接接管
		_ = old.ws.Close()
	}
	hc.writeJSON(map[string]any{"t": "registered", "id": id})
	log.Printf("被控端上线：%s（%s）来自 %s", id, reg.Name, clientIP(r))

	defer func() {
		h.mu.Lock()
		if h.hosts[id] == hc {
			delete(h.hosts, id)
		}
		h.mu.Unlock()
		log.Printf("被控端下线：%s", id)
	}()

	const pongWait = 40 * time.Second
	const pingPeriod = 15 * time.Second
	_ = ws.SetReadDeadline(time.Now().Add(pongWait))
	ws.SetPongHandler(func(string) error {
		return ws.SetReadDeadline(time.Now().Add(pongWait))
	})

	stop := make(chan struct{})
	go func() {
		t := time.NewTicker(pingPeriod)
		defer t.Stop()
		for {
			select {
			case <-stop:
				return
			case <-t.C:
				if err := ws.WriteControl(websocket.PingMessage, nil, time.Now().Add(5*time.Second)); err != nil {
					_ = ws.Close()
					return
				}
			}
		}
	}()
	defer close(stop)

	for {
		if _, _, err := ws.ReadMessage(); err != nil {
			return
		}
	}
}

// HandleClient 处理主控端排队连接：登记待配对，通知被控端回拨，配对后纯字节转发。
func (h *Hub) HandleClient(w http.ResponseWriter, r *http.Request) {
	release, ok := h.acquireIP(r)
	if !ok {
		http.Error(w, "too many connections", http.StatusTooManyRequests)
		return
	}
	defer release()

	id := r.URL.Query().Get("id")
	ws, err := upgrader.Upgrade(w, r, nil)
	if err != nil {
		return
	}
	ws.SetReadLimit(h.cfg.MaxMessageBytes)

	h.mu.Lock()
	host := h.hosts[id]
	h.mu.Unlock()
	if host == nil {
		_ = ws.WriteJSON(map[string]any{"t": "error", "message": "设备不在线"})
		_ = ws.Close()
		return
	}

	sid := newSid()
	pc := &pendingClient{
		id:     id,
		client: ws,
		peer:   clientIP(r),
		tunnel: make(chan *websocket.Conn, 1),
		done:   make(chan struct{}),
	}
	h.mu.Lock()
	h.pending[sid] = pc
	h.mu.Unlock()

	host.writeJSON(map[string]any{"t": "incoming", "sid": sid, "peer": pc.peer})

	var tunnel *websocket.Conn
	timer := time.NewTimer(h.cfg.AttachTimeout)
	select {
	case tunnel = <-pc.tunnel:
		timer.Stop()
	case <-timer.C:
	}

	var expired bool
	h.mu.Lock()
	if h.pending[sid] == pc {
		if !pc.paired {
			delete(h.pending, sid)
			expired = true
		}
	}
	h.mu.Unlock()

	if tunnel == nil {
		if expired {
			_ = ws.WriteJSON(map[string]any{"t": "error", "message": "被控端未回应"})
			_ = ws.Close()
			close(pc.done)
			return
		}
		// paired 已置位但投递尚未完成，补收一次
		tunnel = <-pc.tunnel
	}

	h.mu.Lock()
	if h.pending[sid] == pc {
		delete(h.pending, sid)
	}
	h.mu.Unlock()

	pipe(ws, tunnel, h.cfg.MaxMessageBytes)
	close(pc.done)
}

// HandleTunnel 处理被控端为某个会话回拨的隧道连接，交给对应的主控端配对。
func (h *Hub) HandleTunnel(w http.ResponseWriter, r *http.Request) {
	release, ok := h.acquireIP(r)
	if !ok {
		http.Error(w, "too many connections", http.StatusTooManyRequests)
		return
	}
	defer release()

	id := r.URL.Query().Get("id")
	sid := r.URL.Query().Get("sid")
	ws, err := upgrader.Upgrade(w, r, nil)
	if err != nil {
		return
	}
	ws.SetReadLimit(h.cfg.MaxMessageBytes)

	h.mu.Lock()
	pc := h.pending[sid]
	if pc == nil || pc.id != id || pc.paired {
		h.mu.Unlock()
		_ = ws.WriteJSON(map[string]any{"t": "error", "message": "会话已失效"})
		_ = ws.Close()
		return
	}
	if len(h.sessions[id]) >= h.cfg.MaxSessionsPerHost {
		h.mu.Unlock()
		_ = ws.WriteJSON(map[string]any{"t": "error", "message": "会话数已达上限"})
		_ = ws.Close()
		return
	}
	pc.paired = true
	ss := h.sessions[id]
	if ss == nil {
		ss = make(map[string]bool)
		h.sessions[id] = ss
	}
	ss[sid] = true
	h.mu.Unlock()

	pc.tunnel <- ws
	<-pc.done

	h.mu.Lock()
	if ss := h.sessions[id]; ss != nil {
		delete(ss, sid)
		if len(ss) == 0 {
			delete(h.sessions, id)
		}
	}
	h.mu.Unlock()
}

// HandleDevices 返回在线被控端名单，供主控端设备列表使用。
func (h *Hub) HandleDevices(w http.ResponseWriter, r *http.Request) {
	h.mu.Lock()
	list := make([]map[string]string, 0, len(h.hosts))
	for _, hc := range h.hosts {
		list = append(list, map[string]string{"id": hc.id, "name": hc.name, "os": hc.os})
	}
	h.mu.Unlock()
	sort.Slice(list, func(i, j int) bool { return list[i]["id"] < list[j]["id"] })

	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Access-Control-Allow-Origin", "*")
	w.Header().Set("Cache-Control", "no-store")
	_ = json.NewEncoder(w).Encode(map[string]any{"devices": list})
}

// HandleStatus 返回运行状态，供运维查看。
func (h *Hub) HandleStatus(w http.ResponseWriter, r *http.Request) {
	h.mu.Lock()
	hosts := len(h.hosts)
	pending := len(h.pending)
	sessions := 0
	for _, ss := range h.sessions {
		sessions += len(ss)
	}
	h.mu.Unlock()

	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	_ = json.NewEncoder(w).Encode(map[string]any{
		"hosts":    hosts,
		"pending":  pending,
		"sessions": sessions,
	})
}

// pipe 双向原样转发两条 WS 连接的消息，任一端断开即双关。
func pipe(a, b *websocket.Conn, max int64) {
	done := make(chan struct{}, 2)
	copyLoop := func(dst, src *websocket.Conn) {
		defer func() { done <- struct{}{} }()
		for {
			mt, data, err := src.ReadMessage()
			if err != nil {
				return
			}
			if int64(len(data)) > max {
				return
			}
			if err := dst.WriteMessage(mt, data); err != nil {
				return
			}
		}
	}
	go copyLoop(a, b)
	go copyLoop(b, a)
	<-done
	_ = a.Close()
	_ = b.Close()
	<-done
}

func newID() string {
	b := make([]byte, 9)
	b[0] = byte('1' + rand.IntN(9))
	for i := 1; i < 9; i++ {
		b[i] = byte('0' + rand.IntN(10))
	}
	return string(b)
}

func validID(id string) bool {
	if len(id) != 9 || id[0] == '0' {
		return false
	}
	for i := 0; i < len(id); i++ {
		if id[i] < '0' || id[i] > '9' {
			return false
		}
	}
	return true
}

func newSid() string {
	var b [16]byte
	_, _ = crand.Read(b[:])
	return hex.EncodeToString(b[:])
}
