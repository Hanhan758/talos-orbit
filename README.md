<div align="center">

# TALOS Orbit

**AI 时代开发者专属原生 Mac 管家**  
*AI-Era Native macOS Manager for Apple Silicon & Agent Developers*

![macOS 14+](https://img.shields.io/badge/macOS-14%2B%20Apple%20Silicon-000000?style=flat-square&logo=apple)
![SwiftUI + Rust](https://img.shields.io/badge/Stack-SwiftUI%20%2B%20Rust-FF8A4C?style=flat-square&logo=rust)
![Bundle Size](https://img.shields.io/badge/App%20Size-6.3%20MB-2EC4B6?style=flat-square)
![License](https://img.shields.io/badge/License-Source--Available%20Non--Commercial-8F6BFF?style=flat-square)

**零 Python · 零 Bash · 零 Go 运行时依赖 · 单二进制 Rust 常驻引擎 · 120fps 原生 SwiftUI 图形仪表盘**

[下载 v2.2.0 版本包](https://github.com/Hanhan758/talos-orbit/releases/latest) · [Homebrew 一行安装](#安装与本地构建) · [实机截图](#实机截图预览) · [性能实测](#性能实测) · [安全红线](#安全红线与事务底座)

</div>

---

## 为什么做 TALOS Orbit？

AI 与智能体开发时代，Apple Silicon MacBook 面临四个高频痛点：
1. **智能体与多语言缓存悄然吃光 SSD**：Cursor / Antigravity / Claude / Codex / Playwright / Xcode / Cargo / Node / uv / Homebrew 缓存分散各处，却又与珍贵的记忆库、对话历史和本地模型权重混在一起；
2. **代码仓构建产物难以全局盘点**：数十个仓库里的 `target/`、`node_modules/`、`.venv/` 动辄占用几十 GB；
3. **本地开发/Agent 端口与硬件负载不透明**：Apple Silicon CPU/GPU/内存/电池健康与失控的本地服务端口缺少一眼掌控的原生仪表盘；
4. **传统清理工具臃肿、文字堆砌且依赖重**：Electron 动辄上百 MB 内存，脚本胶水层慢且不可控。

**TALOS Orbit** 用 **SwiftUI + Rust 单二进制引擎**从零重写，彻底去掉长条形表格堆砌，以 **Sensei 弧形表盘 + DaisyDisk 旭日轮盘 + 60fps 物理引力彩色球 + Pearcleaner 大图标墙 + `TalosBall 0.3.0` 原生多状态动画** 打造 6.1 MB 的轻量级原生体验。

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

TALOS Orbit 绝不做静默删除或黑箱操作，所有修改动作均受 Rust `crates/security` 强制约束：

- **AI 资产硬编码黑名单 + 用户自定义保护目录**：永久跳过记忆库（`noos` / `sanctum` / `memory`）、对话记录（`brain` / `conversations` / `transcripts`）、Skills / Rules / MCP 配置、凭据密钥（`.ssh` / `.gnupg` / `.env` / `Keychains`）与本地大模型权重（Ollama / HuggingFace / LM Studio / `.gguf` / `.safetensors`）；并支持在设置页添加自定义保护目录，在扫描与执行阶段双重跳过。
- **AI 资产全景体检 & 孤立残留扫描**：支持只读盘点本机大模型权重、Agent 记忆库与可清理 AI 缓存占比；在「应用与端口 → 孤立残留」中保守高精度扫描历史已卸载应用的遗留目录与偏好设置。
- **终端 `orbit` CLI 快捷体验**：通过 Homebrew 安装后自动注册 `orbit` 命令，支持 `orbit status`、`orbit clean --dry-run`、`orbit orphans --dry-run`、`orbit ai-audit`、`orbit ports`、`orbit tools` 及 `--json` 输出。
- **签名计划 + 快照重验**：每次扫描签发 **HMAC-SHA256 签名计划**（1800 秒有效期）；执行前逐项重验 `dev / ino / size / mtime`，目标变化立即跳过。
- **可恢复废纸篓 + 链式审计日志**：所有清理、卸载与构建产物均移入系统废纸篓（可在 Finder 恢复）；逐项写入链式 HMAC 审计日志（`~/Library/Application Support/TALOS Orbit/private/journals`），严禁异常后自动重放。
- **7 天活跃项目与进程护栏**：代码仓构建产物雷达对最近 7 天内有修改的项目默认不勾选；端口雷达仅允许向当前用户非系统进程发送 `SIGTERM` 优雅退出。

---

## 系统架构

```text
TALOS Orbit.app (6.1 MB, arm64)
├── Contents/MacOS/TalosOrbit                   # SwiftUI + AppKit 原生薄壳 + MenuBarExtra 迷你 HUD
├── Contents/Resources/Tools/talos-orbit-engine # 单一 Rust 原生引擎 (NDJSON / serve 常驻模式)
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
前往 [Releases](https://github.com/Hanhan758/talos-orbit/releases/latest) 下载 `TALOS-Orbit-2.2.0-arm64.zip`，解压后将 `TALOS Orbit.app` 拖入 `/Applications` 即可使用。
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
