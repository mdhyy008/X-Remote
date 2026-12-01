// X远控中继服务端：单可执行程序，纯 HTTP + WebSocket，TLS 交给反代。
package main

import (
	"context"
	"flag"
	"log"
	"net/http"
	"os"
	"os/signal"
	"syscall"
	"time"
)

func main() {
	listen := flag.String("listen", ":41051", "监听地址")
	maxSessions := flag.Int("max-sessions", 8, "每台被控端并发会话上限")
	wait := flag.Duration("wait", 15*time.Second, "主控端等待被控端回拨的超时")
	maxIP := flag.Int("max-ip", 32, "单 IP 并发连接上限")
	flag.Parse()

	hub := NewHub(Config{
		MaxSessionsPerHost: *maxSessions,
		AttachTimeout:      *wait,
		MaxConnsPerIP:      *maxIP,
		MaxMessageBytes:    16 << 20,
	})

	mux := http.NewServeMux()
	mux.HandleFunc("/ws/host", hub.HandleHost)
	mux.HandleFunc("/ws/client", hub.HandleClient)
	mux.HandleFunc("/ws/tunnel", hub.HandleTunnel)
	mux.HandleFunc("/api/devices", hub.HandleDevices)
	mux.HandleFunc("/status", hub.HandleStatus)

	srv := &http.Server{
		Addr:              *listen,
		Handler:           mux,
		ReadHeaderTimeout: 10 * time.Second,
	}

	go func() {
		log.Printf("xrelay 监听 %s", *listen)
		if err := srv.ListenAndServe(); err != nil && err != http.ErrServerClosed {
			log.Fatalf("启动失败: %v", err)
		}
	}()

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	<-ctx.Done()

	shutdownCtx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	_ = srv.Shutdown(shutdownCtx)
	log.Println("已退出")
}
