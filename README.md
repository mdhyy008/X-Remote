# X远控（X-Remote）

局域网内的电脑远程控制工具。两台 Windows 电脑在同一网络下即可直连，不经过云端，
无需注册登录，装好即用。

## 功能

- **屏幕控制**：画质分档（流畅 / 均衡 / 高清 / 超高清），编码方式可选，全屏与多显示器切换，隐藏鼠标轨迹
- **文件传输**：远端文件管理器（单 / 双栏），浏览、上传、下载、新建、重命名、删除
- **远程终端**：基于 xterm 的远程命令行
- **剪贴板同步与文件粘贴**：本机复制文本或文件/文件夹，在被控端直接按 Ctrl+V 粘贴，带传输进度
- **设备发现**：局域网自动扫描设备，显示在线状态、设备类型与是否需要密码
- **连接过的设备**：记住设备地址、密码与平台，支持右键快速进入屏幕控制 / 文件管理 / 终端
- **网页控制**：被控端可开启一个带随机密钥的网页地址，浏览器打开即可看画面并操作
- **中继连接**：跨网络时经自建 Go 中继配对，主控端输入 9 位设备 ID 即可连接
- **被控权限控制**：键盘鼠标、剪贴板、文件粘贴、文件管理、终端、远程重启逐项开关
- **安全**：无密码 / 固定密码 / 一次性密码三种鉴权，可叠加双重认证验证码
- **外观**：浅色 / 深色主题、多套配色、自定义背景、中英文界面
- **稳定连接**：会话意外断开自动重连

## 截图

| 主界面 | 屏幕控制 |
| --- | --- |
| ![主界面](docs/screenshots/main.jpg) | ![屏幕控制](docs/screenshots/control.jpg) |

## 技术栈

- 桌面端：Tauri 2 + React 18 + TypeScript + Vite
- 后端：Rust（Tokio + tokio-tungstenite + flate2）
- 通信：WebSocket 自建协议，见 [docs/protocol.md](docs/protocol.md)

## 目录结构

```
desktop/         Windows 桌面端（Tauri：Rust 后端 + React 前端）
docs/            协议文档
android/         移动端（预留）
relay/           Go 中继服务端
```

## 中继部署

跨网络连接时，把 `relay/` 编译成单个可执行文件放到服务器上，经反向代理（Caddy / nginx）
接上域名与 TLS，再在两端「设置 → 网络 → 中继服务器」填写地址。详细步骤见
[relay/README.md](relay/README.md)。

## 构建

环境要求：Node.js 18+、Rust 1.77+、Visual Studio Build Tools（MSVC）、WebView2 Runtime。

```bash
cd desktop
npm install

# 开发调试
npm run tauri dev

# 构建可执行程序
npm run tauri build
```

## 许可

[MIT](LICENSE)

---

开发者：明灯花月夜 · [mdhyy.cn](https://mdhyy.cn)
