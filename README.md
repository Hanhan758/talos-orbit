# TALOS Orbit

面向 Apple Silicon Mac 的原生系统监测与存储管理工具。查看哪些目录增长最快，区分可重建的缓存和需要保留的工作资料，在清理或去重前核对影响范围。

**macOS 14 及以上 · Apple Silicon · SwiftUI + Rust**

[下载 v2.6.2（arm64 DMG）](https://github.com/Hanhan758/talos-orbit/releases/download/v2.6.2/TALOS-Orbit-2.6.2-arm64.dmg)（[SHA-256](https://github.com/Hanhan758/talos-orbit/releases/download/v2.6.2/TALOS-Orbit-2.6.2-arm64.dmg.sha256)） · [下载 v2.6.2（arm64 ZIP）](https://github.com/Hanhan758/talos-orbit/releases/download/v2.6.2/TALOS-Orbit-2.6.2-arm64.zip)（[SHA-256](https://github.com/Hanhan758/talos-orbit/releases/download/v2.6.2/TALOS-Orbit-2.6.2-arm64.zip.sha256)） · [发行说明](https://github.com/Hanhan758/talos-orbit/releases/tag/v2.6.2) · [安装与升级](#安装与升级) · [终端命令](#终端命令) · [隐私与安全](PRIVACY.md) · [许可](#许可)

![Orbit 浅色概览，磁盘容量圆环、系统活动与 AI 生态空间入口](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/09-overview-light.png)

本页 20 张截图均由 v2.6.0 SwiftUI 界面使用合成示例数据离屏渲染（2240×1440 sRGB），未采集个人文件、本机路径或真实用量。部分原生控件和材质使用静态兼容样式，路径、项目及读数仅作演示。

## v2.6.2 有什么变化

| 操作 | 新版行为 |
| --- | --- |
| 修复单次状态采样进程 CPU 为零 | 修复 `status` / MCP `orbit_status` 单次采样在 macOS `sysinfo` 首次刷新未建立进程时间基线且等待窗口低于 `MINIMUM_CPU_UPDATE_INTERVAL (200ms)` 导致的 `topCpuProcesses` 全为 `0.0%` 与网卡速率归零问题，恢复真实进程 CPU 排行与实时吞吐采样。 |
| 解锁 `uv` `archive-v0` 安全缓存 | 在继续严格拦截文件级凭据（`.env`、同名 `credentials` 文件、私钥）与数据库红线的前提下，放行 `~/.cache/uv/archive-v0` 内第三方 Python wheel 解压产生的 `credentials/`、`mail/`、`messages/`、`customers/`、`secrets/` 源码子模块目录，准确按 APFS 独占块统计可安全回收的 `uv` 缓存。 |
| 消除腾讯系 Bugly SDK 孤儿误报 | `orphans` 伴随白名单补充 `com.tencent.tds.bugly`（仅在微信、腾讯会议、QQ 音乐或 QQ 已安装时生效；全部卸载后仍可正常检出）。 |
| 消除 AI 审计父子重复计容并扩展覆盖 | `ai-audit` 对同时命中的父子目录规则（如 `.codex` 与 `.codex/log`、`.local/share/opencode` 与 `log`）自动从父级保护项扣除最大直接子规则字节数，消除重复计容；同步补全 Chrome 端侧模型（`OptGuideOnDeviceModel`）、Claude Desktop 本地会话/沙箱、DeepSeek Harness 运行时/会话/附件与 OpenCode 数据目录的保护性盘点。 |

> 历史版本 `v2.6.1` 主要变更（已包含于本版）：

| 操作 | 新版行为 |
| --- | --- |
| 消除孤立残留误报 | `orphans` 扫描现已自动识别已安装应用内部嵌套的 Helper / PlugIn / LoginItem Bundle ID、跨 TLD 同名包（如 `org.freecad.FreeCAD` 与 `com.freecad.FreeCAD.plist`）、活跃 `LaunchAgents` / `LaunchDaemons` Label 以及已安装主应用的官方伴随前缀，不再将 Docker、FreeCAD、Epic Games、腾讯会议、Google Keystone 等在用应用组件误判为卸载残留。 |
| 修复端口孤儿守护误判 | `ports` 进程血缘归因新增 `launchctl list` 活跃服务核对：由 `LaunchAgent` 正常托管的本地常驻服务（如 `noos`、本地模型网关等 `ppid=1` 守护进程）不再误标为「脱离宿主的孤儿节点」，改为精确展示 `LaunchAgent (<label>)`。 |
| 扩展缓存与 AI 资产覆盖 | 在严格保留数据库（`.db`/`.sqlite`）、硬凭据（`.env`/私钥）与私密目录红线的前提下，放行 `Library/Caches/Homebrew` 下载缓存、标准 `Library/Caches/<app>/Cache.db` 及 `~/.cache/uv` 干净子目录；`ai-audit` 同步补全 `~/Models`、`ModelScope`、Antigravity（`conversations`/`scratch`/更新缓存）、Codex 缓存、Claude Code 与 Gemini CLI 任务记录覆盖。 |
| 改进 CLI 目录参数兼容 | `projects-audit`、`backup-audit`、`duplicates-plan` 与 `growth-scan` 新增直接命令行 `--path <目录>` / `--root <目录>` 与位置目录参数支持（同时兼容 stdin `path` / `root` JSON 字段），并更新 `--help`、`llms.txt` 与 Agent 技能文档。 |

> 历史版本 `v2.6.0` 主要变更（已包含于本版）：

| 操作 | 新版行为 |
| --- | --- |
| 统一更新中心与一键更新 | 新增独立「更新中心」导航与 `orbit updates --json` / `updates-preflight --json`，按安装身份与发行来源统一核对独立桌面应用、macOS 系统更新、Homebrew Formula/Cask、npm 全局包及命令行开发工具；支持单项预检、断点或限定厂商备用源最多三次重试、安装包改名身份复核（Bundle ID、开发者团队、架构、版本与公证）、安装后签名与实际版本复核及自动复扫。 |
| 权限隔离与安全升级边界 | 「一键更新」仅处理当前筛选或勾选范围内可批量安全执行的项目，将系统授权、原厂安装器、运行中需先退出的应用与辅助进程及来源未核实程序单列核对；系统级 npm 先在当前用户私有临时前缀试装并按普通用户权限复核入口与版本，管理员授权后校验软件包摘要并禁用安装脚本。 |
| 全局界面重构与低噪交互 | 重构概览、更新中心、AI 生态管家、缓存清理、磁盘地图与存储体检等全套页面；采用自适应卡片减少长列表阅读负担，统一黑白低噪选中态与真实应用及开发工具图标，兼顾简写版本号展示与完整详情核对。 |
| 操作进度与回归验证 | 新增按任务隔离的操作进度与状态提示，准确区分执行进度、主动取消与完成回执；补充更新报告与状态机回归测试（Rust 163 项 + Swift 53 项），同步随包依赖许可声明。 |
| 双格式安装包与 Homebrew Cask | 同时提供 `TALOS-Orbit-2.6.0-arm64.dmg` 磁盘映像与 `TALOS-Orbit-2.6.0-arm64.zip` 压缩包（均附 `.sha256` 校验文件），同步更新 Homebrew Cask 配方至 `2.6.0`（`depends_on macos: :sonoma`）。 |

> 历史版本 `v2.5.1` 主要变更（已包含于本版）：

| 操作 | 新版行为 |
| --- | --- |
| 只读 CLI 别名 | `clean`、`orphans`、`ai-audit`、`ports`、`tools` 在 `--json` 下统一走零落盘只读通道（不创建密钥、不写计划、不返回 `planId` / `stopToken`），`--dry-run` 为兼容保留的空操作；人类可读汇总不再把受保护项计入"可安全释放"。 |
| 进程生命周期与客户端稳定性 | 修复未启动 `Process` 调用 `terminate()` 的闪退竞态；`applicationWillTerminate` 退出时同步清理子进程；处理 `SIGPIPE`；`serve` 通道增加 60s 请求超时且不自动重试；`teardownServe` 不再跨线程关闭正在读取的句柄。 |
| 安全边界与清理规则 | 修改锁新增进程存活与启动时间比对防 PID 复用，归档文件名校验并追加随机后缀；`.gemini/tmp`、`.qwen/tmp` 降级为 `reviewSlim` 并保护 `logs.json`、`checkpoint-*.json` 与 `chats/`；内置保护补充 `/usr/local/**` 与 `/opt/homebrew/**`；清理候选去重改为大小写不敏感。 |
| 去重与系统监测 | `lsof` 改为分批仅查目标文件并容忍无关告警；扫描时报告遗留 `.orbit-share-*` 暂存文件；目录同步补 `F_FULLFSYNC`；`ioreg` 加超时并移除 `join().unwrap()` panic 路径。 |
| MCP 与信号处理 | 改用无 `SA_RESTART` 的 `sigaction` 处理 SIGTERM/SIGINT；区分非法 UTF-8（`-32700`）与超长行；校验 JSON-RPC `id` 类型；明确 `orbit_tools` 的 `openWorldHint: true` 与 `--version` 行为；只读 CLI 别名跳过读 stdin。 |
| 发布脚本与界面细节 | 发布脚本默认 `mktemp -d`、校验 `Info.plist` 与 `Cargo.toml` 版本一致并自动生成 `.sha256`；确认弹窗执行前核对当前计划 id 快照；菜单栏 HUD 监听嵌套 `AiEcosystemStore`；`TalosBallWebView` 改用 `callAsyncJavaScript` 并补 `dismantleNSView`。 |

> 历史版本 `v2.5.0` 主要变更（已包含于本版）：

| 操作 | 新版行为 |
| --- | --- |
| AI 生态管家与清理 | 声明式覆盖 64+ 主流 AI 工具与启发式发现，统一按 `wholeDir` 子项展开口径统计，避免受保护子项掩盖可清理缓存；设置更新保护目录后同步重置并重扫 `AiEcosystemStore`。 |
| 只读 MCP 与 CLI | 新增零依赖 `orbit mcp` stdio 服务（7 个诊断/预览工具），走独立零落盘只读通道：不创建密钥或计划文件、不返回 `planId` / `stopToken`，并校验 JSON-RPC 2.0、空参数与 4 MiB 单行上限。 |
| 清理与安全边界 | 默认生产构建不再接受 `TALOS_ORBIT_SANDBOX_TRASH` 环境变量旁路，强制经原生 `NSFileManager` 移入废纸篓；重复文件扫描前置剪枝统一使用大小写不敏感自定义保护匹配。 |
| 客户端并发与错误提示 | 计划生成与全盘审计走独立进程避免 `serve` 重试双落盘；修复退出时 `terminateAll()` 主线程死锁隐患，区分主动取消与引擎异常退出并输出退出码/诊断摘要。 |
| 界面与视觉 | 全宽 Bento 磁贴与星轨视图、真实对象 Logo 替换及统一 L1 语义令牌；移除仓库遗留的 `TalosAskpass` 死代码。 |

> 历史版本 `v2.4.1` 安全性变更（已包含于本版）：

| 操作 | 行为 |
| --- | --- |
| 检查构建目录 | 可清理和受保护容量分开显示。同名目录列出所属项目，点击图例可按技术栈筛选。 |
| APFS 去重 | 交换前后核对文件身份、摘要、属性和占用状态。遇到并发写入或状态不明时优先保留两个版本，回执提供复核位置。 |
| 卸载应用 | 先核对应用本体。身份不明、重新运行、受保护或本体移除失败时，保留关联资料。 |
| 查看和停止进程 | 按进程展示监听地址，不采集完整命令行。停止前再次核对进程实例与监听端点。 |
| 检查项目与备份 | 工作树限于所选目录。修复默认备份入口，损坏或无法核验的清单会显示提示。 |
| 更新开发工具 | 按需探测工具，核对来源、权限和运行状态。Homebrew 更新前复核版本，完成后检查实际安装版本。 |

主程序和内置引擎分别签名并启用强化运行时，安装包不再包含旧密码助手。请先阅读[签名与安装说明](#安装与升级)。

## 从存储体检开始

### 这周哪些目录增长最快？

从概览底部或侧栏打开「存储体检 → 增长趋势」。首次检查建立基准，应用运行时默认每天记录一次常用目录。选择 1 天、7 天或 30 天对比变化。只有一天数据时，页面用圆环显示当天构成。

![增长趋势展示选定范围的总量、采样曲线和每个目录的变化](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/11-growth.png)

在「设置 → 保护与操作记录 → 容量历史」中可以暂停记录、清除容量采样或选择保留 7、30、91 个自然日。暂停后仍可手动查看本次统计。清除历史不会移除原文件或会话。自选目录的项目名会用本机密钥生成代号后再保存。

<details>
<summary>查看容量历史与保护设置</summary>

![设置中的容量历史开关、保留天数、清除历史与保护目录](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/19-settings.png)

</details>

### AI 会话里，图片和音频占多少？

「AI 生态管家」按类别展示应用总占用、可清理缓存与受保护资产，支持按类型筛选或核对清理。打开「存储体检 → AI 深查」后，点「开始检查」才会分析近期会话与编辑器快照。

![AI 深查用圆环展示图片、音频和其他数据的占比，重复媒体单独显示](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/12-ai-depth.png)

左侧圆环以本次分析的日志文本为分母。右侧小环以其中的媒体为分母，计算同一文件内重复编码的比例。重复内容已经计入会话容量，**不能当作可释放空间**。

- 默认分析最近 7 天修改的 Codex 未压缩日志，每类最多 4,096 份、12 GiB，不解压历史文件。页面只显示汇总结果。
- Cursor 或 Grok Build 的快照来源由本机索引估算。快照包含某个目录，不能据此推断用户发送过消息或发生过上传。
- 点开列表行可查看路径和详细数据。右上角的信息按钮可查看统计范围与覆盖限制。

### 如何判断构建产物能否处理？

「构建产物」按 Rust、Node.js、Python、Swift 等类别展示分布。点「可清理」查看能加入清单的项目，点锁或信息按钮查看保留原因。近期活跃项目和 Git 工作树不默认勾选。包含已识别源码、数据库或交付文件的目录会整体保留。

![构建产物按技术栈分组，区分受保护与可清理容量，列出项目和目录](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/04-build-artifacts.png)

### 如何保留两份文件并共享存储？

在「重复文件」选择目录和大小下限。Orbit 先比对大小，再以 SHA-256 核对内容。左侧是保留来源，右侧是副本。展开一行可检查完整路径。所有副本默认不选中，下图展示手动选择后的状态。

![APFS 重复文件核对，展示来源、副本和可优化空间](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/13-duplicates.png)

确认后，符合条件的同卷文件通过 APFS 克隆共享数据块，保留两个独立路径。后续写入会重新占用空间。请先停止正在编辑或同步这些文件的任务，重要资料另做备份。如果回执提示部分完成，请先核对两个版本再继续。

### 哪些内容需要保留？

| 页面 | 核查范围 |
| --- | --- |
| 项目状态 | 查看本地工作树、未提交改动与合入状态。以本地主检出 HEAD 为基准，不刷新远端。要检查范围外的关联目录，请选择共同父目录。子模块需单独核验。 |
| 库与备份 | 常用位置只核对元数据。选择目录后可启用 SHA-256 验证支持的普通资源。未核验与缺失分开报告。文件校验不能代替恢复演练。 |
| 保护中心 | 内置保护覆盖会话、模型、凭据、数据库及常见源码和交付目录。可另加自定义路径。文件类型无法覆盖所有情况，重要资料应主动加入保护。 |

<details>
<summary>查看项目状态、库与备份、保护中心</summary>

![本地项目和工作树按需留意、待复核及保留分类](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/14-projects.png)

![库与备份核对清单及伴随文件，标记需要留意的项目](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/15-backups.png)

![保护中心展示内置类别和自定义保护范围](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/16-protection.png)

</details>

## 系统监测与日常管理

圆环中心显示磁盘可用空间。磁盘地图按文件身份去重硬链接，分别显示独占与共享容量。部分共享的 APFS 数据仍按克隆组估算。权限不足时统计可能不完整。

首次启动默认浅色，升级保留已有偏好。支持深色和跟随系统，右上角的黑洞由 Metal 绘制。打开「减弱动态效果」后显示静帧。

在「系统监测 → 网络」点按或拖动曲线，回看同一时刻的下载和上传速率。蓝色实线表示下载，青色虚线表示上传。最近 40 次采样保留在内存中，点列表按钮可查看数值。

![网络监测的下载和上传双曲线与环形时间刻度](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/17-network.png)

<details>
<summary>展开查看深色概览、更新中心、AI 生态管家、端口、监测和应用管理等页面</summary>

#### 深色概览

![深色概览与立体磁盘圆环](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/01-cockpit.png)

#### AI 生态管家

![AI 生态管家按类别展示应用占用、可清理缓存与受保护资产](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/10-ai-assets.png)

#### 端口管理

同一进程监听的多个地址和端口会合并显示。停止该进程会影响全部相关连接，请先保存工作。如果确认期间进程发生变化，刷新后再核对。

![端口管理按进程合并监听地址](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/18-ports.png)

#### CPU 与内存

![按时间刻度回看 CPU 峰值与高占用进程](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/07-monitor.png)

#### 磁盘地图

![磁盘地图显示独占和共享空间](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/03-disk-sunburst.png)

#### 缓存清理

点选卡片即可勾选或查看影响。选择「核对清理」并再次确认后，所选文件才会移入废纸篓。文件仍在废纸篓时，可用空间可能不会立即增加。

![缓存清理卡片标出重建方式与受保护项](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/08-clean-review.png)

![同一份缓存清单的气泡视图](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/02-clean-bubbles.png)

#### 更新中心、应用管理与开发工具

**统一更新中心**　从侧栏打开「更新中心」或运行 `orbit updates --json`。检查会调用系统软件更新服务，允许 Homebrew 重新验证签名目录，并从支持的厂商、App Store 公开目录和包索引查询版本。首次打开可能需要等待网络响应。检查不下载应用安装包，也不会执行升级。

![更新中心汇总可一键更新项、需单独确认项与运行中待退出应用](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/20-updates.png)

- 同一应用按安装身份合并，优先采用实际应用版本和对应的发行通道。Homebrew 公式使用活动安装版本。macOS 同分支补丁和跨版本升级只占一项。
- 「一键更新」先显示当前筛选范围内可处理的项目。如已勾选，则仅核对所选项目。再次确认后才会执行。系统授权、原厂安装器、需先退出的应用和无法核实安装来源的程序均不参与批量执行。
- 预检发现版本或来源变化时会跳过对应项目，不会擅自改用更新的目标。下载中断后同一次任务内最多尝试三次，服务端不支持续传时从头获取。只有预先限定的厂商备用地址可接手，换源后重新下载并核对同一摘要。安装前的独立失败不会中止其余任务，取消、写入后状态未明或未能确认进程退出时仍会停止。
- 厂商更改压缩包或应用外层名称时，按唯一的应用、Bundle ID、开发者团队、架构、版本和公证核实身份。安装位置继续沿用原路径。缺少应用管理写入权限时使用单项核对，验证通过后在访达显示候选应用。Docker 通过厂商介质逐步核验，不通过 Cask 卸载辅助服务。请在访达完成替换后刷新版本。
- 系统级 npm 先在私有临时前缀试装，按普通用户权限检查入口和版本，授权后重新核实包及依赖内容。暂存目录仅当前用户可访问，正式包按标准权限构建。普通用户复核未通过时不会报告安装成功。
- 文稿访问只影响本地工程核对。若系统提示尚未处理，Orbit 会先返回其他检查结果，可在处理提示后重新检查。
- 对 Homebrew 同时核对当前启用的版本和完整已安装版本集合。多版本并存无需先卸载旧版。独立桌面应用核对已安装副本、发行渠道、签名团队和目标版本，替换后再次检查签名和实际版本，旧包留在系统临时目录。命令行工具按原安装位置和发行来源处理，解释器按分支核对。依赖管理器排在其管理的项目之后。
- 需要单独确认的项目使用「单独核对」。系统与 Safari 只向 Apple 申请所列更新，不自动重启。系统级 npm 使用固定安装前缀，由 macOS 单独请求管理员授权，校验软件包摘要并禁用安装脚本。Node.js、Tailscale 和 Unreal Engine 可能需要在原安装器或客户端继续操作。「待原渠道确认」不计作成功。
- 独立的只读复核入口为 `updates-preflight --json`，从标准输入接收带 `planId` 的 JSON 对象，核实 `updates-plan` 签发的计划。可区分就绪、需单独确认、待退出或授权、来源未核实及计划过期。复核不会领取执行锁、消耗计划、下载程序包或启动安装器。
- 依赖库、跨分支可选版本、地区或系统限制、固定版本、安装器与核心版本差异单列。离线、无公开来源或无法核验时查看「未能验证」和告警。公开商店结果不代表登录账号一定能收到推送。
- 对由宿主维护的快捷方式和本地安装，优先核对宿主、安装收据和本地版本声明。工程版本相同不保证程序内容完全一致，网页应用的启动器版本也不代表网页版本。
- 网络请求使用固定厂商域名。按需查询公开包名、发行版本或公开构建号，不上传全机清单、个人文件、登录凭据和私有项目路径。检查覆盖应用目录、受支持的独立程序和全局工具环境，不遍历每个项目的虚拟环境。

![应用图标视图、运行和保护标识](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/05-apps-grid.png)

![开发工具的安装来源与更新状态](https://raw.githubusercontent.com/Hanhan758/talos-orbit/v2.6.0/docs/screenshots/06-dev-tools.png)

</details>

## 安装与升级

### 下载应用

1. 从 [GitHub Release](https://github.com/Hanhan758/talos-orbit/releases/tag/v2.6.2) 下载磁盘映像 `TALOS-Orbit-2.6.2-arm64.dmg` 或压缩包 `TALOS-Orbit-2.6.2-arm64.zip`（建议同时下载对应的 `.sha256` 校验文件）。
2. 在下载目录运行下方命令，将输出与[发行页](https://github.com/Hanhan758/talos-orbit/releases/tag/v2.6.2)上的 SHA-256 对照。若不一致，请勿打开。
3. 升级前先在菜单栏退出 Orbit。双击挂载 DMG（或解压 ZIP），将 `TALOS Orbit.app` 拖到“应用程序”文件夹。

```sh
# 核验 DMG 磁盘映像
shasum -a 256 TALOS-Orbit-2.6.2-arm64.dmg
shasum -a 256 -c TALOS-Orbit-2.6.2-arm64.dmg.sha256

# 核验 ZIP 压缩包
shasum -a 256 TALOS-Orbit-2.6.2-arm64.zip
shasum -a 256 -c TALOS-Orbit-2.6.2-arm64.zip.sha256
```

已发布的 `v2.6.2` 安装包 SHA-256 摘要：

- `TALOS-Orbit-2.6.2-arm64.dmg`：`ae51e90ca8c601a6f33e8ce060077a4c7e4edbf89662cf50ceb18e266fdec841`
- `TALOS-Orbit-2.6.2-arm64.zip`：`aea9650cbdfca3dd861d2ac9e8c87efcf3cd80fe8fc57547b01ca024e8884add`（与 Homebrew Cask 配方一致）

本版主程序与引擎使用本地 ad-hoc 签名，已启用 Hardened Runtime。未使用 Developer ID，未经过 Apple 公证。macOS 可能阻止首次启动。如果系统无法验证来源，请核对下载地址和摘要，或按下方说明从源码构建。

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
orbit projects-audit --path <目录> --json  # 核查本地工作树、分支合入与未提交状态
orbit tools              # 查看开发工具
orbit updates --json     # 联网核对所有更新来源，返回 findings、items 与 warnings，不创建执行计划
orbit status --json      # 供脚本读取
orbit ai-depth --json    # 在本机按需分析近期会话与快照索引
orbit mcp                # 启动零落盘只读 MCP stdio 服务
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

Rust 依赖的版本、来源和许可见[第三方组件声明](app/Resources/Rust-Licenses.txt)。这些许可也随安装包提供。
