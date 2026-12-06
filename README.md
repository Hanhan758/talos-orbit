# TALOS Orbit

**AI 时代开发者专属原生 Mac 管家** —— 基于 **SwiftUI + Rust 单二进制引擎**（macOS 14+ / Apple Silicon），零 Python / Bash / Go 运行时依赖，完整 `.app` 体积仅 **6.1 MB**。

> 原生 120fps 图形仪表盘 · 60fps 物理引力纯色彩色球 · DaisyDisk 风格交互式旭日轮盘 · 15 项编程工具官方 Logo 管理 · 菜单栏常驻迷你 HUD · 银行级签名计划与链式审计安全底座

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

### 6. 开发工具与运行时管理（真实官方 Logo + Homebrew Formula/Cask 统一更新）
![开发工具](docs/screenshots/06-dev-tools.png)

---

## 核心特性

- **极致性能（Rust 常驻 `serve` 引擎 + `rayon` 全核并行）**
  - 协议往返 **`0.04 ms`**，安全锁检查 **`0.31 ms`**，全量硬件 + 电池 + Top 进程采样 **`43.7 ms`**，15 项编程工具并行探测 **`127 ms`**；
  - 启动后台静默预热 + `TalosTheme` 静态缓存 + 物理引力引擎静止自动休眠（空闲 0% CPU），切页 **0 ms 瞬开**。
- **零长条形图形语言**
  - 驾驶舱采用 **Sensei 风格半圆弧形刻度表盘** + 平滑贝塞尔示波器 + 多彩进程圆环磁贴；
  - 清理、构建产物与应用体积统一采用 **60fps 物理引力纯色彩色球**（向心引力、严格零重叠、碰撞挤压弹性形变）；
  - 磁盘分析采用 **DaisyDisk 交互式旭日轮盘**（点击中心返回上级、悬停外扩、点击下钻、圆形收集篮）；
  - 全部扫描与等待态由 **`TalosBall 0.3.0` 原生多状态动画**驱动。
- **AI 时代开发者安全红线**
  - **严格资产黑名单**：硬编码永不扫描、永不触碰记忆库、对话历史、Skills/Rules/MCP 配置、凭据密钥（`.ssh`/`.gnupg`/`.env`/`Keychains`）与本地大模型权重（Ollama/HuggingFace/GGUF/safetensors）；
  - **事务级安全底座**：所有修改操作强制走 **HMAC-SHA256 签名计划（1800s 时效）→ 用户显式确认 → 执行前文件快照重验 → 移入系统废纸篓（可恢复）→ 链式哈希审计日志（禁止自动重放）→ 基于 `kern.bootsessionuuid` 的持久化修改占用锁**；
  - **本地端口雷达护栏**：仅允许向当前用户拥有的非系统开发/Agent 进程发送 `SIGTERM` 优雅停止，严禁触碰系统/root 进程。

---

## 系统架构

```text
TALOS Orbit.app (6.1 MB, arm64)
├── Contents/MacOS/TalosOrbit                  # SwiftUI + AppKit 原生薄壳 + MenuBarExtra
├── Contents/Resources/Tools/talos-orbit-engine # 单一 Rust 原生引擎 (NDJSON / serve 模式)
├── Contents/Resources/Tools/askpass           # 独立提权辅助程序
├── Contents/Resources/TalosBall/              # TalosBall 0.3.0 离线原 runtime
└── Contents/Resources/DevToolLogos/           # 15 项开发工具高清离线官方 Logo
```

- **Rust Workspace（`engine/`）**：`protocol`、`security`、`monitor`、`disk`（含 `artifacts`）、`cleaner`、`apps`（含 `dev_tools`）、`runtime`、`cli`。
- **SwiftPM（`app/`）**：macOS 14+ 原生 `NavigationSplitView` + `MenuBarExtra`，零第三方 Swift 依赖。

---

## 本地构建与安装

前置要求：macOS 14+（Apple Silicon）、Rust toolchain（`cargo`）、Swift 6+（Xcode Command Line Tools）。

```bash
# 运行 Rust 单元测试
cd engine && cargo test && cd ..

# 构建并安装到系统应用程序目录 /Applications/TALOS Orbit.app
./scripts/build-app.sh /Applications
```

---

## License

MIT License
