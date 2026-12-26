<img src="website/img/logo-256.png" alt="RIARS 标志" width="110" align="right">

# RIARS — 开源电台自动化播出系统

[English / Español](README.md) · **简体中文**

RIARS 是一套免费、开源（MIT 许可证）的电台自动化播出软件，能全天候运行一整座电台：从节目表一直到发射机。它可以编排音乐、播出广告、打开话筒，在网络、调频（FM）或两者同时播出；还内置 MCP 服务器，让 Claude 等 AI 助手和你一起运营电台。界面支持 39 种语言，包括简体中文和繁体中文。

**[下载](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/releases/latest)** · **[中文网站](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/zh/)** · **[使用手册（英文）](https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/en/manual/)**

![RIARS 主窗口：正在播放、下一首、播出中的播放列表和曲库](website/img/screens/playlist-en-1600.jpg)

## 功能

- **长期自动化**：节目时钟、周节目表（支持按日期例外）以及带规则的分类，可提前几天甚至几周排好播放列表
- **广告**：广告主、广告活动、时段、每小时上限、冠名，以及给广告主的播出证明报告
- **直播**：一开口就自动压低音乐的话筒、片花按钮墙，自动、辅助和手动三种模式，录制所有播出内容
- **声音**：EBU R128 响度统一、交叉淡入淡出、静音检测、自动识别前奏和结尾
- **播出**：推流到 Icecast；把 RDS（PS、RadioText、RT+）发送给外部编码器；内置调频立体声编码器，用一块 192 kHz 声卡就能生成带 RDS 的完整 MPX 信号
- **远程**：外场主持人可以用桌面版或 Android 应用 RIARS DJ 远程上线直播
- **控制**：REST + WebSocket API、与桌面界面一致的网页控制台，以及供 AI 助手使用的 MCP 服务器（108 个工具）
- **平台**：Windows、macOS、Linux 桌面应用；树莓派和 Linux 服务器上的无屏服务器；Android 远程主持应用（测试版）

需要在一台服务器上运行多座电台？请看同一家族的另一个程序 **RIARSCast**：基于 Docker 的多电台服务器，带用户与角色、网页面板、听众页面、点歌、播客和统计，可替代 AzuraCast。

## 技术栈

音频引擎用 Rust 编写（cpal、symphonia），音频回调中不分配内存、不加锁、不做 I/O；桌面端用 Tauri v2 + React 19 + TypeScript；数据库为 SQLite。详见 [AGENTS.md](AGENTS.md)。

```bash
# 桌面应用（需要 Rust 和 Node.js）
npm install
npm run tauri dev

# 无屏服务器（只需 Rust，可在树莓派上运行）
cargo run -p riars-server
```

## 参与

- 在真实的电台里试用，并在 [Discussions](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/discussions) 告诉我们缺什么
- 帮忙审校中文界面：[#153](https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-/issues/153)
- 欢迎用中文、英文或西班牙文提 issue

如果 RIARS 对你有用，欢迎点个 ⭐。作者：[Kike Silva](https://www.kikesilva.es)（西班牙）。
