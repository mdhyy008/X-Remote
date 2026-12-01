# X远控 通信协议（v0.1）

内网直连：被控端（Windows）作为 WebSocket 服务端，主控端作为客户端连接
`ws://<ip>:<port>`（默认端口 41050）。协议与直连细节解耦，帧为自描述字节流，
后期 Go 中继只需把两端的消息按原样转发（纯管道），无需理解画面/输入语义。

## 消息类型

WebSocket 上复用两类消息：
- **文本帧（JSON）**：握手、控制、输入、心跳。
- **二进制帧**：画面。

### 主控端 -> 被控端（JSON）

```jsonc
{ "t": "hello", "password": "可选", "name": "主控端名称", "mode": "screen|term|files" }
{ "t": "verifyCode", "code": "123456" }
{ "t": "selectMonitor", "id": 0 }
{ "t": "setPreset", "preset": "smooth|balance|hd|ultra" }
{ "t": "setCodec", "codec": "auto|lossless|webp|h264|h265" }
{ "t": "input", "ev": { "k": "move",  "x": 100, "y": 200 } }
{ "t": "input", "ev": { "k": "down",  "x": 100, "y": 200, "button": 0 } }
{ "t": "input", "ev": { "k": "up",    "x": 100, "y": 200, "button": 0 } }
{ "t": "input", "ev": { "k": "wheel", "x": 100, "y": 200, "delta": -120 } }
{ "t": "input", "ev": { "k": "key",   "scan": 30, "extended": false, "down": true } }
{ "t": "clipboard", "text": "主控端复制的文本" }
{ "t": "pasteBegin", "id": 11 }
{ "t": "pasteMkdir", "paths": ["<暂存目录>/文件夹/子目录"] }
{ "t": "pasteSetClipboard", "paths": ["<暂存目录>/a.txt", "<暂存目录>/文件夹"] }
{ "t": "exec", "id": 1, "cmd": "dir" }
{ "t": "reboot" }
{ "t": "ping", "ts": 0 }
```

终端连接（`mode=term`）：

```jsonc
{ "t": "termInput", "data": "按键字节（UTF-8 文本）" }
{ "t": "termResize", "cols": 120, "rows": 30 }
```

文件管理连接（`mode=files`）：

```jsonc
{ "t": "fsDrives", "id": 1 }
{ "t": "fsQuick", "id": 9 }
{ "t": "fsList", "id": 2, "path": "C:\Users" }
{ "t": "fsDownload", "id": 3, "path": "C:\a.txt" }
{ "t": "fsUploadStart", "id": 4, "path": "C:\b.bin" }
{ "t": "fsUploadChunk", "id": 4, "data": "base64 分块" }
{ "t": "fsUploadEnd", "id": 4 }
{ "t": "fsMkdir", "id": 5, "path": "C:\新建文件夹" }
{ "t": "fsDelete", "id": 6, "paths": ["C:\a.txt"] }
{ "t": "fsRename", "id": 7, "path": "C:\a.txt", "name": "b.txt" }
```

`mode` 缺省为 `screen`。`term` / `files` 为独立会话，不推送画面：`term` 受
「使用终端」开关约束，`files` 受「允许文件管理」开关约束，未开启直接返回
`error` 并断开。即使会话已建立，被控端在会话中途关闭该开关后，`fsDrives` /
`fsQuick` / `fsList` 等浏览请求也会一律返回 `ok:false` 与提示文字。
主控端自行维护标签页。

`button`：0=左 1=中 2=右 3=X1 4=X2。
`key`：`scan` 为物理扫描码（set 1），中文由被控端输入法组词。
`x/y` 为主控端换算后的**屏幕物理坐标**（含显示器偏移）。

### 被控端 -> 主控端（JSON）

```jsonc
{ "t": "welcome", "name": "PC", "os": "windows", "monitors": [{ "id":0,"name":"...","x":0,"y":0,"w":1920,"h":1080,"primary":true }], "tile": 32, "canDeflate": true, "preset": "balance", "codec": "auto", "codecs": ["auto","lossless","webp","h264","h265"] }
{ "t": "waiting" }
{ "t": "needCode" }
{ "t": "error", "message": "连接密码错误" }
{ "t": "clipboard", "text": "被控端复制的文本" }
{ "t": "pasteDir", "id": 11, "ok": true, "path": "<被控端暂存目录>" }
{ "t": "execResult", "id": 1, "output": "命令输出（GBK 已转 UTF-8）" }
{ "t": "reboot", "ok": true }
{ "t": "notice", "message": "未允许远程重启" }
{ "t": "pong", "ts": 0 }
```

终端连接：

```jsonc
{ "t": "termData", "data": "终端输出（UTF-8 文本，可分块）" }
{ "t": "termExit" }
```

文件管理连接：

```jsonc
{ "t": "fsResult", "id": 1, "ok": true, "kind": "drives", "drives": [{ "path": "C:\\", "name": "本地磁盘 (C:)", "letter": "C" }] }
{ "t": "fsResult", "id": 9, "ok": true, "kind": "quick", "drives": [{ "path": "C:\\Users\\x\\Desktop", "name": "桌面", "letter": "" }] }
{ "t": "fsResult", "id": 2, "ok": true, "kind": "list", "path": "C:\\", "entries": [{ "name": "Users", "dir": true, "size": 0, "mtime": 1700000000 }] }
{ "t": "fsResult", "id": 7, "ok": true, "kind": "op", "message": "" }
{ "t": "fsChunk", "id": 3, "data": "base64 分块（384KB 原始字节/块）" }
{ "t": "fsDone", "id": 3, "ok": true, "message": "", "size": 12345 }
{ "t": "fsUploadDone", "id": 4, "ok": true, "message": "", "size": 12345 }
```

`fsResult.kind`：`drives`（盘符）、`quick`（桌面/下载/文档/图片等常用目录）、
`list`（目录，文件夹在前）、`op`（新建/删除/重命名等通用结果）、`uploadStart`
（上传会话建立结果）。
下载时先有若干 `fsChunk`，最后是 `fsDone`；上传先 `fsUploadStart`，
主控端逐块 `fsUploadChunk`，收尾 `fsUploadEnd` 后被控端回 `fsUploadDone`。

剪贴板、终端、重启均受被控端「被控权限」开关约束；未开启时 `exec` 返回
`execResult`（output 为提示文字）、重启返回 `notice`。交互终端用独立
`mode=term` 连接，不再走 `exec`。

## 画面二进制帧

```
[0]     kind     0=瓦片差分  1=整帧 JPEG
[1]     flags    bit0=payload 为 zlib(deflate) 压缩
[2..3]  width    u16 LE（画面宽）
[4..5]  height   u16 LE
[6..9]  len      u32 LE（payload 字节数）
[10..]  payload
```

### kind = 0（瓦片差分）

payload（若 flags.bit0 则整体先 zlib 解压）：

```
u16 dirtyCount
repeat dirtyCount:
  u16 x          瓦片左上角（像素）
  u16 y
  u8  tw         瓦片宽
  u8  th         瓦片高
  tw*th*4 字节   RGBA 像素
```

瓦片尺寸 32px。切显示器/分辨率变化时基准清零，下一帧整帧发送。

### kind = 1（整帧 JPEG）

payload 直接为 JPEG 字节。瓦片变化比例过高（>60%）或首帧时使用。

## 局域网发现（UDP 41051）

- 主控端向 `255.255.255.255:41051` 广播文本 `XREMOTE_DISCOVER`。
- 被控端应答 JSON：`{ "name": "...", "port": 41050, "locked": true|false, "os": "windows" }`
  （`os` 取 `windows` / `android` / `macos` / `linux`，供主控端显示设备类型图标）。

## 画质预设

| preset  | 最大宽度 | 帧率 | JPEG 质量 | 说明                     |
|---------|---------|------|-----------|--------------------------|
| smooth  | 2560    | 60   | 25        | 2×2 像素平均，降细节     |
| balance | 2560    | 30   | 65        |                          |
| hd      | 2560    | 30   | 92        |                          |
| ultra   | 2560    | 60   | 100       |                          |

## 画面编码方式

`auto`（瓦片差分 + 整帧 JPEG 混合，默认）、`lossless`（逐像素无损差分）、
`webp`、`h264`、`h265`（需被控端有可用硬件编码器，否则不出现在 `codecs` 列表）。
主控端可按设备记忆上次选择的编码方式，重新连接时自动恢复。

## 中继服务

Go 中继（`relay/`，部署见其 README）作为纯字节管道：主控端与被控端各自连它，按会话
配对后双向原样转发上面的文本 / 二进制帧，不解析内容。TLS 交给前方反向代理。

1. 被控端连 `/ws/host`，首条文本消息注册：
   `{ "t": "register", "id": "可空，重连时带上", "name": "PC", "os": "windows" }`
2. 中继回 `{ "t": "registered", "id": "9 位数字" }`。ID 由中继分配，被控端保存，
   断线重连带上以保持同一身份（同 ID 重连会顶掉旧连接）。
3. 主控端连 `/ws/client?id=<设备ID>`，中继向被控端控制通道下发
   `{ "t": "incoming", "sid": "<会话ID>", "peer": "<主控端IP>" }`。
4. 被控端回拨 `/ws/tunnel?id=<设备ID>&sid=<会话ID>`，中继把它与主控端连接配对后
   开始转发；配对失败时向对应 WS 发 `{ "t": "error", "message": "…" }`。
5. 控制通道每 15 秒 Ping 一次，40 秒无响应判定断线。

| 接口            | 说明                                                         |
|-----------------|--------------------------------------------------------------|
| `GET /api/devices` | 在线设备名单 `{ "devices": [{ "id", "name", "os" }] }`，允许跨域 |
| `GET /status`      | 运行状态 `{ "hosts", "pending", "sessions" }`                |

主控端在地址框输入 9 位纯数字即视为中继 ID，用「设置 → 网络 → 中继服务器」中的地址
拼成 `/ws/client?id=…` 连接，忽略端口框。
