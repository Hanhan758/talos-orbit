<div align="center">

# TALOS Orbit

**AI 时代开发者专属原生 Mac 管家**  
*AI-Era Native macOS Manager for Apple Silicon & Agent Developers*

![macOS 14+](https://img.shields.io/badge/macOS-14%2B%20Apple%20Silicon-000000?style=flat-square&logo=apple)
![SwiftUI + Rust](https://img.shields.io/badge/Stack-SwiftUI%20%2B%20Rust-FF8A4C?style=flat-square&logo=rust)
![Bundle Size](https://img.shields.io/badge/App%20Size-8.2%20MB-2EC4B6?style=flat-square)
![Version](https://img.shields.io/badge/Release-v2.2.1-38B6FF?style=flat-square)
![License](https://img.shields.io/badge/License-Source--Available%20Non--Commercial-8F6BFF?style=flat-square)

**零 Python · 零 Bash · 零 Go 运行时依赖 · 单二进制 Rust 常驻引擎 · 120fps 原生 SwiftUI 仪表盘 · 内置 `orbit` CLI**

[下载 v2.2.1 版本包](https://github.com/Hanhan758/talos-orbit/releases/latest) · [Homebrew 一行安装](#安装与本地构建) · [核心能力](#核心能力一览) · [实机截图](#实机截图预览) · [性能实测](#性能实测) · [安全红线](#安全红线与事务底座)

</div>

---

## 为什么做 TALOS Orbit？

AI 与智能体开发时代，Apple Silicon MacBook 面临四个高频痛点：
1. **智能体与多语言缓存悄然吃光 SSD**：Cursor / Antigravity / Claude / Codex / Playwright / Xcode / Cargo / Node / uv / Homebrew 缓存分散各处，却又与珍贵的记忆库、对话历史和本地模型权重混在一起；
2. **代码仓构建产物难以全局盘点**：数十个仓库里的 `target/`、`node_modules/`、`.venv/` 动辄占用几十 GB；
3. **本地开发/Agent 端口与硬件负载不透明**：Apple Silicon CPU/GPU/内存/电池健康与失控的本地服务端口缺少一眼掌控的原生仪表盘；
4. **传统清理工具臃肿、文字堆砌且依赖重**：Electron 动辄上百 MB 内存，脚本胶水层慢且不可控。

**TALOS Orbit** 用 **SwiftUI + Rust 单二进制引擎**从零重写，彻底去掉长条形表格堆砌，以 **Sensei 弧形表盘 + DaisyDisk 旭日轮盘 + 60fps 物理引力彩色球 + 大图标卸载墙 + `TalosBall 0.3.0` 原生多状态动画** 打造 8.2 MB（压缩包 3.75 MB）的轻量级原生体验，同时提供 `orbit` 终端 CLI 与 Homebrew Cask 一行安装/升级。

---

## 核心能力一览

| 模块 | 核心能力 |
|---|---|
| **驾驶舱与菜单栏 HUD** | Apple Silicon CPU/GPU/内存/磁盘/电池健康弧形表盘、实时示波器、Top 进程矩阵与共享遥测流的菜单栏迷你 HUD |
| **空间气泡 & AI 资产体检** | 33 条 AI/开发者/容器/系统白名单规则（Cursor / Antigravity / Claude / Codex / Playwright / Ollama 日志 / LM Studio / Xcode DerivedData & CoreSimulator & iOS DeviceSupport / Docker 日志 / Cargo / npm / pnpm / Yarn / Bun / pip / uv / Go / CocoaPods / Gradle / Homebrew）；内置只读 **AI 资产全景体检**，清晰对比受保护模型权重/记忆库与可清理缓存占比 |
| **磁盘旭日轮盘 & 构建产物雷达** | 交互式多层旭日扇区 + 圆形收集篮（物理块精确统计、硬链接去重、不跨挂载点）；自动扫描代码仓 `target/`、`node_modules/`、`.venv/`、`.build/`、`.next/`，7 天活跃项目默认不勾选 |
| **应用卸载 & 孤立残留（Orphans）** | 大图标墙与体积彩色球双视图，自动保护共享数据与运行中应用；保守高精度扫描历史已卸载应用遗留在 `~/Library` 的反向域名残留（排除 Apple、TALOS 生态、SwiftPM、AI 资产与用户保护目录） |
| **开发工具、端口与启动项** | 并行探测 15 项编程工具版本与管理来源、Homebrew Formula/Cask 统一更新；本地开发/Agent/MCP/Ollama 监听端口雷达（仅对当前用户非系统进程发送 `SIGTERM`）；当前用户域 LaunchAgent 启停 |
| **内置 `orbit` 终端 CLI** | 通过 Homebrew 安装后自动注册 `orbit`，支持 `orbit status`、`orbit ai-audit`、`orbit clean --dry-run`、`orbit orphans --dry-run`、`orbit ports`、`orbit tools`，全部支持 `--json` 输出 |

---

## 实机截图预览

### 1. 驾驶舱（TalosBall 原生多态 + Sensei 弧形表盘 + 实时示波器 + 多彩进程圆环矩阵）
![驾驶舱](docs/screenshots/01-cockpit.png)

### 2. AI & 开发者空间气泡（60fps 物理引力 + 零重叠弹性挤压纯色彩色球）
![空间气泡](docs/screenshots/02-clean-bubbles.png)

### 3. 磁盘旭日轮盘（DaisyDisk 交互式多层扇区 + 圆形收集篮）
![磁盘旭日轮盘](docs/screenshots/03-disk-sunburst.png)

### 4. 代码仓构建产物雷达（自动探测 `target` / `node_modules` / `.venv`，7 天活跃项目自动保护）
![构建产物雷达](docs/screenshots/04-build-artifacts.png)

### 5. 应用卸载大图标墙（支持一键切换体积彩色球 + 共享/运行中应用保护）
![应用卸载](docs/screenshots/05-apps-grid.png)

### 6. 开发工具与运行时管理（15 项编程工具官方 Logo + Homebrew Formula/Cask 统一更新）
![开发工具](docs/screenshots/06-dev-tools.png)

---

## 性能实测

基于 Apple M1 Max（macOS arm64，常驻 `serve` 模式，LTO + strip Release 构建）：

| 能力 | 实测耗时 | 核心技术实现 |
|---|---:|---|
| 引擎协议往返 (`ping`) | **0.04 ms** | 单二进制常驻 NDJSON 管道，零 fork/exec |
| 安全占用锁检查 (`gate-status`) | **0.31 ms** | `O_NOFOLLOW` + `kern.bootsessionuuid` 校验 |
| 硬件 + 电池健康 + Top 进程 (`status`) | **43.7 ms** | 并行 IOKit + 轻量增量 `sysinfo` |
| 本地监听端口雷达 (`dev-ports`) | **49.4 ms** | `lsof` + 进程关联分类 |
| 15 项编程工具并行探测 (`dev-tools`) | **127.4 ms** | `rayon` 全核并行，剥离慢速 `brew` 阻塞 |
| 全盘白名单缓存扫描 (`clean-plan`) | **206.3 ms** | `rayon` 全核并行扫描 + 快照采集 |
| 界面切页 & 物理引擎空闲 CPU | **0 ms 瞬开 / 0% CPU** | 启动后台静默预热 + 主题静态缓存 + 球团静止自动休眠 |

---

## 安全红线与事务底座

TALOS Orbit 绝不做静默删除或黑箱操作，所有修改动作均受 Rust `crates/security` 强制约束，并经 **17 项 Rust 安全回归单测**与 **7 项真机沙箱端到端攻防演练**验证：

- **AI 资产硬编码黑名单 + APFS 大小写不敏感自定义保护**：永久跳过记忆库（`noos` / `sanctum` / `memory`）、对话记录（`brain` / `conversations` / `transcripts`）、Skills / Rules / MCP 配置、凭据密钥（`.ssh` / `.gnupg` / `.env` / `Keychains`）与本地大模型权重（Ollama / HuggingFace / LM Studio / `.gguf` / `.safetensors`）；设置页支持添加自定义保护目录（`0600` 原子持久化），在扫描与执行阶段基于 `canonicalize` + 大小写不敏感双重跳过。
- **签名计划 + 快照重验 + 防重放**：每次扫描签发 **HMAC-SHA256 签名计划**（1800 秒有效期，同时拒绝未来异常时间戳）；执行前强制要求快照存在并逐项重验 `dev / ino / size / mtime`，目标变化或被替换为符号链接立即跳过；计划一经执行禁止重放。
- **原子修改门禁 + 逐级符号链接拦截**：并发修改锁采用 `O_CREAT | O_EXCL | O_NOFOLLOW` 原子抢占，彻底消除 TOCTOU 竞态；路径校验逐级阻断中间目录符号链接越界（仅放行 macOS 根级 `/var` / `/tmp` / `/etc`）。
- **命令参数注入防护 + 同包信任链**：Homebrew 更新拒绝 `-` 前缀包名并追加 `--` 选项终止符；`launchctl` 严格校验启动项 Label 字符集并拒绝 `com.apple.` 与 `..`；正式 `.app` 包内优先加载同包签名引擎二进制，防止外部环境变量劫持。
- **可恢复废纸篓 + 链式审计日志**：所有清理、卸载、孤立残留与构建产物均移入系统废纸篓（可在 Finder 恢复）；私有状态目录严格 `0700`、密钥与链式 HMAC 审计日志严格 `0600`（`~/Library/Application Support/TALOS Orbit/private/journals`）。
- **7 天活跃项目与进程护栏**：代码仓构建产物雷达对最近 7 天内有修改的项目默认不勾选；端口雷达仅允许向当前用户非系统进程发送 `SIGTERM` 优雅退出。

---

## 系统架构

```text
TALOS Orbit.app (8.2 MB, arm64)
├── Contents/MacOS/TalosOrbit                   # SwiftUI + AppKit 原生薄壳 + MenuBarExtra 迷你 HUD
├── Contents/Resources/Tools/talos-orbit-engine # 单一 Rust 原生引擎 (NDJSON / serve 常驻模式 + orbit CLI)
├── Contents/Resources/Tools/askpass            # 独立提权辅助程序
├── Contents/Resources/TalosBall/               # TalosBall 0.3.0 离线原 runtime
└── Contents/Resources/DevToolLogos/            # 15 项开发工具高清离线官方 Logo
```

---

## 安装与本地构建

### 方式 1：Homebrew Tap / Cask 一行安装与升级（推荐）
直接通过仓库内置 Cask 安装桌面应用并自动注册终端命令 `orbit`：

```bash
# 一行安装（自动清理 quarantine 并链接 orbit CLI）
brew tap Hanhan758/talos-orbit https://github.com/Hanhan758/talos-orbit && brew install --cask talos-orbit

# 日常一行升级
brew upgrade --cask talos-orbit

# 终端快捷体验
orbit status
orbit ai-audit
orbit clean --dry-run
orbit orphans --dry-run
```

### 方式 2：直接下载 Release 版本包
前往 [Releases](https://github.com/Hanhan758/talos-orbit/releases/latest) 下载 `TALOS-Orbit-2.2.1-arm64.zip`，解压后将 `TALOS Orbit.app` 拖入 `/Applications` 即可使用。
*(注：当前版本使用本地 ad-hoc 签名，首次打开若提示未公证，可在「系统设置 → 隐私与安全性」中点击“仍要打开”，或在终端执行 `xattr -dr com.apple.quarantine "/Applications/TALOS Orbit.app"`；使用 Homebrew Cask 安装会自动处理。)*

### 方式 3：从源码本地构建与发版打包
前置要求：macOS 14+（Apple Silicon）、Rust toolchain（`cargo`）、Swift 6+（Xcode Command Line Tools）。

```bash
# 1. 运行全量 Rust 单元测试
cd engine && cargo test && cd ..

# 2. 构建并安装到系统应用程序目录 /Applications/TALOS Orbit.app
./scripts/build-app.sh /Applications

# 3. 生成 Release Zip 并自动回填 Casks/talos-orbit.rb 的 SHA256（支持可选 Apple 公证环境变量）
./scripts/release-cask.sh
```

---

## 授权协议（License）

本项目采用 **Source-Available Non-Commercial License**（详见根目录 [LICENSE](LICENSE)）：
- **允许**：个人免费使用、学习、研究与非商业目的修改；
- **限制**：未经版权所有者书面商业授权，**禁止任何形式的商业使用、收费分发、闭源打包或移除 TALOS / TalosBall 品牌与版权声明**；
- 内置组件 `TalosBall 0.3.0` 继续遵循 `app/Resources/TalosBall/runtime/LICENSE-COMMERCIAL.md` 与 `NOTICE.md` 的原有条款。
