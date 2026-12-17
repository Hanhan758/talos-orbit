# TALOS Orbit

面向 Apple Silicon Mac 的原生系统监测与开发空间管理工具。用立体圆环查看磁盘占用，回看 CPU 峰值时的进程，在清理缓存前了解哪些内容需要重新编译或下载。

**macOS 14 及以上 · Apple Silicon · SwiftUI + Rust**

[下载 v2.3.0（arm64 ZIP）](https://github.com/Hanhan758/talos-orbit/releases/download/v2.3.0/TALOS-Orbit-2.3.0-arm64.zip) · [版本说明](https://github.com/Hanhan758/talos-orbit/releases/tag/v2.3.0) · [安装与升级](#安装与升级) · [终端命令](#终端命令) · [许可](#许可)

![Orbit 概览，立体圆环显示磁盘构成，四个仪表显示 CPU、内存、GPU 和电池读数](docs/screenshots/09-overview-light.png)

本页使用示例数据，从 v2.3.0 的 SwiftUI 视图离屏导出截图。侧栏图标、按钮和毛玻璃使用静态兼容样式。实际读数和可清理项目取决于设备与权限。

## v2.3.0 新界面

### 看清磁盘占用

圆环中心显示可用空间。将指针移到扇区或右侧分类，查看对应的容量。应用和缓存大小来自扫描估算，分类数据不足时显示已用与可用空间。

**首次启动默认使用浅色外观**。可在“设置 → 外观”中选择深色或跟随系统。升级时保留已保存的外观偏好。侧栏与工具栏使用 macOS 原生控件，支持的系统会显示 Liquid Glass 效果。右上角的黑洞由 Metal 在本机绘制，开启“减弱动态效果”后显示静帧。

![深色外观下的 Orbit 概览](docs/screenshots/01-cockpit.png)

### 找出峰值时的高占用进程

打开“系统监测”，选择 CPU 或内存，点“查看峰值”或直接选择环形刻度。进程列表会切换到该次采样，点“返回实时”继续跟踪。最近 40 次采样保存在内存中，覆盖的时间长度取决于采样间隔。网络页显示整机收发速率和主要接口。

![系统监测的环形时间刻度与同一时刻的进程列表](docs/screenshots/07-monitor.png)

### 先核对，再清理

在“缓存清理”中点选一行，检查器会显示位置和清理影响。查看详情不会改变勾选。可按来源筛选，或切到“已选”和“需下载”检查范围。切换筛选条件时，隐藏的已选项目仍保留在清单中。

例如，清理 Xcode 编译缓存后，下一次构建可能更慢。移除 Playwright 浏览器内核后，运行测试前可能要重新下载。出差或离线开发前，建议保留这类依赖。

![缓存清理表格和右侧检查器，显示项目大小和清理后果](docs/screenshots/08-clean-review.png)

扫描总量、已选大小和立即腾出的空间可能不同。点“核对所选”查看完整清单，确认后才会将所选文件移入废纸篓。文件仍在废纸篓中时，可以在访达里尝试恢复，磁盘可用空间也可能暂时不变。

## 更多功能

| 功能 | 使用方式 |
| --- | --- |
| 磁盘地图 | 选择目录扫描，在扇区和列表中查看占用，点文件夹进入下一级。 |
| 构建产物 | 查找 `target`、`.build`、`node_modules`、`.venv`、`.next` 等目录。最近 7 天有改动的项目或产物默认不勾选，可手动调整。 |
| AI 资产 | 只读盘点已识别的本地模型、会话、记忆库与缓存。在“设置”中可添加额外保护目录。 |
| 应用管理 | 在列表、图标和气泡之间切换，核对卸载项目、检查疑似残留，管理当前用户的启动项。 |
| 开发工具 | 查看工具版本和安装来源，检查由 Homebrew 管理的软件更新。 |
| 端口与进程 | 按服务名、地址、端口或 PID 搜索。停止进程前核对同一 PID 的监听端口，退出进程会影响它们对应的连接。 |
| 菜单栏速览 | 关闭主窗口后仍可查看负载、打开主窗口或退出 Orbit。 |

<details>
<summary>展开查看 AI 资产、空间气泡、磁盘地图、构建产物、应用管理和开发工具截图</summary>

#### AI 资产

![AI 资产体检，将受保护的模型、会话、配置和缓存分开统计](docs/screenshots/10-ai-assets.png)

#### 空间气泡

![气泡视图展示体积较大的项目，列表保留全部项目](docs/screenshots/02-clean-bubbles.png)

#### 磁盘地图

![磁盘地图与目录明细](docs/screenshots/03-disk-sunburst.png)

#### 构建产物

![构建产物清单](docs/screenshots/04-build-artifacts.png)

#### 应用管理

![应用管理中的图标视图](docs/screenshots/05-apps-grid.png)

#### 开发工具

![开发工具版本与安装来源](docs/screenshots/06-dev-tools.png)

</details>

## 安装与升级

### 下载应用

1. 从 [GitHub Release](https://github.com/Hanhan758/talos-orbit/releases/tag/v2.3.0) 下载 `TALOS-Orbit-2.3.0-arm64.zip`。
2. 在下载目录运行下方命令，将输出与[发行页](https://github.com/Hanhan758/talos-orbit/releases/tag/v2.3.0)上的 SHA-256 对照。若不一致，请勿打开。
3. 升级前先在菜单栏退出 Orbit。解压 ZIP，将 `TALOS Orbit.app` 拖到“应用程序”文件夹。

```sh
shasum -a 256 TALOS-Orbit-2.3.0-arm64.zip
```

此版本使用本地 ad-hoc 签名，未经过 Apple 公证。macOS 可能阻止首次启动。若系统无法验证来源，可按下方说明自行构建。

### Homebrew

新版配方保留 macOS 的下载隔离检查。首次安装会同时注册 `orbit` 终端命令。

```sh
brew tap Hanhan758/talos-orbit https://github.com/Hanhan758/talos-orbit
brew install --cask talos-orbit
```

通过 Homebrew 安装的用户可以在退出 Orbit 后升级。

```sh
brew update
brew upgrade --cask talos-orbit
```

## 终端命令

```sh
orbit status             # 硬件负载与可用空间
orbit ai-audit           # 只读盘点 AI 资产
orbit clean --dry-run    # 预览缓存清单
orbit orphans --dry-run  # 预览疑似卸载残留
orbit ports              # 查看监听端口
orbit tools              # 查看开发工具
orbit status --json      # 供脚本读取
```

直接下载 ZIP 的用户也可以调用包内引擎。例如，应用安装在默认位置时运行以下命令。

```sh
"/Applications/TALOS Orbit.app/Contents/Resources/Tools/talos-orbit-engine" status --human
```

## 从源码构建

在 Apple Silicon Mac 上准备 Swift 6 工具链（推荐 Xcode 26）、macOS SDK 和支持 Rust 2024 edition 的工具链。进入仓库根目录后运行以下命令。构建输出写到新的临时目录，不会覆盖现有安装。

```sh
(cd engine && cargo test --locked)
(cd app && swift test)
out="$(mktemp -d)"
./scripts/build-app.sh "$out"
open "$out/TALOS Orbit.app"
```

## 许可

TALOS Orbit 采用 [Source-Available Non-Commercial License](LICENSE)。本次发行面向个人学习、非商业研究与技术交流。请保留品牌、版权和组件许可声明。

等待动画使用 [sam70361/emotion-ball](https://github.com/sam70361/emotion-ball/tree/b406eeb20a1b1ae0084d4006e77cc74e28be009d) 的引擎和表情数据。球形角色的视觉形象禁止商用。详见 [来源记录](app/Resources/TalosBall/runtime/SOURCE_ATTRIBUTION.md)、[组件许可](app/Resources/TalosBall/runtime/LICENSE)、[商业许可说明](app/Resources/TalosBall/runtime/LICENSE-COMMERCIAL.md) 和 [NOTICE](app/Resources/TalosBall/runtime/NOTICE.md)。
