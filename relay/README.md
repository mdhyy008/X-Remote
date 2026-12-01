# X远控 中继服务端

单个可执行程序，纯 HTTP + WebSocket。主控端与被控端都主动连它，它按会话配对后
双向原样转发数据，不解析内容。TLS 交给前方的反向代理处理。

## 编译

```bash
cd relay
go build -o xrelay .
```

交叉编译到 Linux 服务器：

```bash
GOOS=linux GOARCH=amd64 go build -trimpath -ldflags="-s -w" -o xrelay_linux_amd64 .
```

## 运行

```bash
./xrelay -listen :41051
```

| 参数           | 默认    | 说明                       |
|----------------|---------|----------------------------|
| `-listen`      | `:41051` | 监听地址                   |
| `-max-sessions`| `8`     | 每台被控端并发会话上限      |
| `-wait`        | `15s`   | 主控端等待被控端回拨的超时  |
| `-max-ip`      | `32`    | 单 IP 并发连接上限          |

## 接口

| 路径                      | 用途                                     |
|---------------------------|------------------------------------------|
| `/ws/host`                | 被控端常驻控制通道（注册、心跳、回拨指令）|
| `/ws/client?id=<设备ID>`  | 主控端连接入口                            |
| `/ws/tunnel?id=&sid=`     | 被控端为某一会话回拨的隧道                |
| `/api/devices`            | 在线设备名单 JSON（允许跨域）             |
| `/status`                 | 运行状态 JSON，供运维查看                 |

设备 ID 由中继分配，9 位数字。被控端断线重连会带上原 ID。

## 反向代理

中继本身不做 TLS，请在前面接一层支持 WebSocket 的反向代理，并把客户端真实 IP
以 `X-Forwarded-For` 传给中继（否则单 IP 上限会按代理 IP 计算）。

### Caddy

```caddyfile
relay.example.com {
    reverse_proxy 127.0.0.1:41051
}
```

Caddy 自动签发证书，默认带 WebSocket 升级和 `X-Forwarded-For`。

### nginx

```nginx
server {
    listen 443 ssl;
    server_name relay.example.com;

    ssl_certificate     /etc/ssl/relay.crt;
    ssl_certificate_key /etc/ssl/relay.key;

    location / {
        proxy_pass http://127.0.0.1:41051;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_read_timeout 3600s;
    }
}
```

部署好后，在 X远控「设置 → 网络 → 中继服务器」填 `relay.example.com`
（域名走 `wss://…`；填 IP 如 `1.2.3.4:41051` 则走 `ws://…`）。
