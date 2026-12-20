# Mutsumi macOS 适配计划

> 状态：实施中；已锁定 Dock 与透明窗口 API 边界
> 工作分支：`feat/macos-adaptation`（本地续作分支 `claude/macos-update-manual-verify-36086d`，推送到前者）
> 基线：`main` / `d3b52a9`
> 更新时间：2026-11-17
> 跨设备续作：见 [`MACOS-DEVELOPMENT-HANDOFF.md`](MACOS-DEVELOPMENT-HANDOFF.md)
> 最新真机证据：见 [`MACOS-DESKTOP-TEST-RECORD.md`](MACOS-DESKTOP-TEST-RECORD.md)

## 1. 背景

Mutsumi 当前是以 Windows 为唯一发布平台设计的 Tauri 2 桌面应用。Vue 前端和大部分 Rust 业务逻辑可以跨平台复用，但音频、媒体控制、光标、空闲检测、窗口原子操作、WebView 脚本回读、安装包与发布流程中存在 Windows 专属实现。

本次适配不以“能在 macOS 上编译”为终点，而是分阶段交付一个行为清晰、可以安装和升级、不会静默丢失核心交互的 macOS 版本。

## 2. 目标与非目标

### 2.1 目标

1. 在 Apple Silicon 和 Intel Mac 上构建、安装并启动 Mutsumi。
2. 保留桌宠核心体验：透明置顶、拖拽、点击穿透、托盘入口、动画和多窗口交互。
3. 保证聊天、长期记忆、天气、番茄钟、塔罗、设置和三语界面正常工作。
4. 对系统能力建立统一的 capability 模型；不支持的功能应明确降级，不允许静默 no-op。
5. 建立签名、notarization、DMG、自动更新和 CI 发布链。
6. 保持 Windows 现有功能和发布流程不回退。

### 2.2 本阶段非目标

1. 不发布 Mac App Store 版本；首版按官网/GitHub Releases 分发设计。
2. 不为了媒体控制采用未公开的 Apple 私有框架。
3. 不在首个 MVP 中强求 Windows SMTC 的完整跨应用媒体控制对等。
4. 不同时扩展 Linux 支持，但新增的平台抽象不得继续把非 Windows 平台统一当成一个模糊 fallback。

## 3. 待确认的产品基线

以下是建议值，review 后再锁定：

| 决策 | 建议 | 说明 |
| --- | --- | --- |
| 最低系统版本 | macOS 13 Ventura | 降低系统 API 分支和测试矩阵复杂度 |
| CPU 架构 | 首发同时支持 `arm64` 与 `x86_64` | 优先产出 universal 包；若第三方依赖阻塞，再拆成双包 |
| 分发方式 | 签名并 notarize 的 DMG | 暂不进入 Mac App Store |
| Dock 行为 | 常驻 Dock，同时保留菜单栏/托盘入口 | 需在真机确认隐藏、聚焦和设置窗口行为 |
| 媒体能力 | 公开 API 优先，首版允许显式降级 | ~~不采用私有 `MediaRemote` 作为生产依赖~~（2026-11-17 起由“收尾计划”M1 取代：采用 `MediaRemote`，见 [`MACOS-MEDIA-SPIKE.md`](MACOS-MEDIA-SPIKE.md) 第 7 节） |
| 权限策略 | 默认最少权限，按功能请求 | 权限被拒绝时仍可使用桌宠核心功能 |

## 4. 当前代码审计

| 区域 | 当前状态 | macOS 影响 | 优先级 |
| --- | --- | --- | --- |
| 应用入口 | `audio`、`media` 仅在 `cfg(windows)` 下声明，但状态和命令被无条件使用 | 直接编译阻塞 | P0 |
| 音频感知 | `audio.rs` 使用 WASAPI session meter | macOS 无实现 | P1 |
| 媒体控制 | `media.rs` 使用 Windows SMTC 和 endpoint volume | macOS 无实现 | P1 |
| 全局光标 | `cursor.rs` 在非 Windows 上直接返回 | 点击穿透/悬停逻辑失效 | P0 |
| 空闲检测 | `idle.rs` 在非 Windows 上直接返回 | 自动飞行屏保失效 | P1 |
| 窗口原子定位 | `window_ops.rs` 非 Windows 返回成功但不执行 | 卡牌模式可能出现跳动或尺寸错误 | P0 |
| 联网搜索 | SERP 基础导航依赖 WebView；正文回读硬编码 WebView2 COM | macOS 编译或正文深挖能力受阻 | P1 |
| 文件导出 | 保存逻辑跨平台；`reveal_in_folder` 非 Windows 静默成功 | Finder 中显示功能失效 | P1 |
| 硬件/系统状态 | CPU、内存等有通用实现；GPU、物理盘等偏 Windows | 信息不完整，需要 capability 标记 | P2 |
| 凭据保存 | `keyring` 已启用 `apple-native` | 可复用 macOS Keychain，需实测 | P0 |
| 快捷键/自启动/托盘 | 使用 Tauri 官方插件 | 理论可跨平台，需验证快捷键习惯和 macOS 生命周期 | P0 |
| 安装包 | `tauri.conf.json` 仅配置 NSIS | 无 macOS bundle/DMG | P0 |
| CI/发布 | release 与 staging 均为 `windows-latest` | 无 macOS 构建、签名、更新产物 | P0 |

当前开发机为 Apple Silicon macOS，Rust stable 与 Tauri 构建工具链已安装；`cargo check`、`cargo test`、前端测试、前端构建和 `tauri dev` 已形成可复现基线。

当前实施进度（2026-08-31）：

- Phase 1 编译/启动基线已完成，未实现能力通过 capability 显式降级。
- Phase 2 已完成 Dock 生命周期、透明窗口启动契约、全局光标、点击穿透协调和原子窗口几何；universal app 的 Dock/LaunchServices 前台资格已形成可重放 smoke，Dock 常驻、菜单栏入口、隐藏恢复及设置/关于恢复优先级已通过人工验收。首实例现可由 Finder Apple Event 启动，并在 Apple Silicon 本机完整通过前台、单实例和 Quit 清理 smoke；同一 Finder 首启已接入原生 arm64 与原生 Intel CI。单实例延迟重聚焦会在公开 CoreGraphics 检测到用户焦点相关输入时取消，并以包含系统睡眠的公开 Mach 连续时钟丢弃超过两秒的陈旧任务；产品决定将修复后的物理切走端到端确认保留为正式发布前 pending。更新窗口已有最高优先级纯决策测试和中/日/英预取载荷组件测试，真实 macOS key-window 焦点、多显示器、缩放和负坐标仍待人工矩阵。
- Phase 3 已完成 Finder 显示、macOS 快捷键符号、公开 API 空闲检测、GPU/物理磁盘硬件详情，以及默认网络的 Wi‑Fi/Ethernet/其他/离线分类。空闲检测同时读取 CoreGraphics 全局输入时间与 IOKit `PreventUserIdleDisplaySleep` 聚合断言；采样失败时自动飞行保持关闭。硬件详情使用结构化 `system_profiler` JSON 与 `diskutil` plist；网络类型使用公开 SystemConfiguration 动态存储和接口 API，均已通过本机只读冒烟。自启动与系统凭据存储的失败状态已对用户可见；LaunchAgent 配置文件的启用状态往返、Keychain 的读写删除、单实例前台激活及标准 Quit 后 socket 清理均已通过真机测试。实际登录启动和休眠/锁屏/切换用户/显示器热插拔仍待真机矩阵验收。
- Phase 4A 音频/媒体公开 API spike 已完成，详细决策与兼容性证据见
  [`MACOS-MEDIA-SPIKE.md`](MACOS-MEDIA-SPIKE.md)。macOS 首版使用公开
  CoreAudio 输出设备 I/O 状态驱动音频活动动画，并明确标为 `degraded`；
  跨应用元数据/控制保持 `unavailable`，不采用私有 `MediaRemote` 或需要
  系统音频捕获权限的振幅采样。（2026-11-17 起由“收尾计划”M1 取代：采用 `MediaRemote`，见 [`MACOS-MEDIA-SPIKE.md`](MACOS-MEDIA-SPIKE.md) 第 7 节）。
- Phase 4B 已通过 WKWebView 原生 `evaluateJavaScript` completion callback
  补齐正文深挖；脚本结果由 Rust 主动拉取，任意正文域没有加入 Tauri
  capability。Apple Silicon 真机 14 组 DuckDuckGo 中/日/英质量用例全部
  完成，5 组成功从正文提取补强结果，未出现脚本超时、回调丢失或执行错误。
- Phase 5A 已将 About 功能清单接入运行时 capability：macOS 仅展示
  已实现的输出设备 I/O 音频活动，不再宣称或展示不可用的
  SMTC 媒体控制。平台差异文案已补齐 en/zh/ja，README 与下载说明
  明确标记 Windows 已发布、macOS 13+ 适配中且尚无公开签名 DMG。
- Phase 5B 已统一设置、关于和更新窗口的自绘标题栏：macOS 按窗口
  可用操作使用左侧交通灯（设置为红/黄，关于与更新仅红色关闭），
  其他平台保留右侧控件；固定尺寸窗口不再展示无效的最大化操作，
  图标按钮具有 en/zh/ja 标题和无障碍标签。
- Phase 6A 已配置桌面三宿主 CI 门禁：Windows 运行前后端回归，Apple Silicon
  macOS 生成未签名 universal app/DMG 并校验双架构、macOS 13.0 与 Dock 前台资格；
  `macos-15-intel` 另外执行原生 x86_64 Rust 测试、app build 和生命周期 smoke。
  两个 macOS job 都以 Finder Apple Event 启动首实例，再验证精确 bundle/架构、
  singleton 与正常退出。Draft PR #18 的最终功能锚点 run `33239271856` 已在
  Windows、Apple Silicon 与原生 Intel 三个 job 形成远程正例；签名/notarization
  staging 与 production workflow、updater 资产聚合和静态契约已经接入，但首个
  Developer ID/App Store Connect 凭据运行与 signed 正例仍待完成。

## 收尾计划（2026-11-17 起）

目标：把 macOS 版做完到可公开下载，按模块推进。每个模块开工前先在本节写好该模块的
计划并经 review，完成后在对应模块下记录结果与证据。

### 已确认的决定

- **媒体**：采用 `MediaRemote` 以获得接近 Windows SMTC 的跨播放器能力，推翻第 9 节
  “不采用私有 `MediaRemote`”的原决定；须先做可行性 spike，且必须保留探测失败时的
  `unavailable` 降级。第 9 节与 [`MACOS-MEDIA-SPIKE.md`](MACOS-MEDIA-SPIKE.md) 的
  相关结论在 M1 中改写。
- **分发**：维护者没有付费 Apple Developer Program 账号，首发改为 ad-hoc 签名的
  未签名 DMG，经 GitHub Releases 分发；Developer ID 签名/公证流程保留不删，不再作为
  发布前提，保留切换路径（实际可用性待凭据和真实 staging 验证）。
- **更新崩溃排查（M2）为可选项**，不阻塞发布。

### 模块路线

| 模块 | 内容 | 状态 |
| --- | --- | --- |
| M0 | PR #18 的 `desktop-ci` 恢复全绿 | 已完成（2026-11-17） |
| M1 | 媒体：MediaRemote spike → 实现（含降级）；系统音量/静音（CoreAudio）；About 能力清单与三语文案 | 已完成（2026-11-18，维护者按通过结项；Windows 待下次推送的 CI） |
| M2 | （可选）9.9.8 WebKit 崩溃排查；x86_64（Rosetta）成功升级补验 | 未开始 |
| M3 | 窗口与生命周期真机矩阵：多显示器/缩放/负坐标、睡眠/锁屏/切换用户/热插拔、登录自启、单实例重聚焦 | 未开始 |
| M4 | 未签名发布：ad-hoc 发布路径、发布契约调整、README 中英安装说明（首个正式版 release notes 三语）、下载安装与真实自动更新验收 | 计划已按 review 修订（2026-11-19） |
| M5 | 界面与 i18n：字体、滚动条、安全区的三语视觉矩阵 | 未开始 |
| M6 | 最终回归（含 Windows、macOS 13）、PR #18 转正并合并 | 未开始 |

顺序：M0 → M1 → M4 → M3 / M5 → M6；M2 视情况插入。

### M0：恢复 desktop-ci

**背景**：PR #18 最近一次 `desktop-ci`（2026-10-13，`fcaac03`）三个 job 全部失败。
根因已在本地复现：仓库未提交 `Cargo.lock`，每次 CI 重新解析依赖；tauri 2.11.x 对
`tauri-runtime` / `tauri-runtime-wry` 的要求是 `^2.11.x`，会解析到 2.12.x，而 tauri
2.11 无法用 2.12 的 runtime 编译（`app.rs` 中 monitor API 不匹配，cargo 退出码 101）。
`eab3511` 已提交锁文件（tauri 2.11.5 / runtime 2.11.3 / runtime-wry 2.11.4），本机
Apple Silicon `cargo test --locked` 348 通过，Intel 目标 `cargo check --locked` 通过；
Windows 编译与 universal 打包未在本地验证。

**步骤**：

1. 提交本计划文档（须维护者同意）。
2. 推送：`claude/macos-update-manual-verify-36086d` 快进推送到
   `origin/feat/macos-adaptation`（须维护者同意）。除锁文件与本文档外，会一并公开
   6 个此前未推送的提交：本地 updater 测试场景、假更新服务器加固及相关文档，其中
   包括“9.9.8 WebKit 崩溃原因未定”的记录。
3. 读取 PR #18 checks 页面上三个 job 的结果（公开仓库，无需登录即可看到通过/失败；
   失败日志需维护者登录后提供）。
4. 若失败：先在本地复现可复现的部分（macOS 测试、打包），定位后在本分支修复，回到
   第 2 步；Windows 专属问题以 CI 日志为准。已知风险点：Windows 编译（`clipboard-win`
   5.4.3 仅在 Windows 编译）、`tauri build` universal 打包与生命周期 smoke。
5. 收尾（可选）：`git worktree prune` 清理已失效的 `/private/tmp/mutsumi-macos-review.*`
   记录，再把本地 `feat/macos-adaptation` 快进到推送后的提交。

**完成标准**：推送后的提交上 Windows regression、unsigned universal bundle、native
Intel macOS regression 三个 job 全部通过；run ID 与结论记录在本节。

**不在 M0 范围**：除修 CI 所需外不改功能代码；不发布任何版本。

**结果（2026-11-17）**：`feat/macos-adaptation` 当前提交 `ff60644` 上的 `desktop-ci`
run [`44093822727`](https://github.com/yanhanruan/Mutsumi/actions/runs/44093822727)
三个 job 全部通过：Windows regression、unsigned universal bundle（含 bundle 契约与
Apple Silicon Finder 生命周期 smoke）、native Intel macOS regression（含 Intel 生命周期
smoke）。无需额外修复，锁文件即为完整修复。首次全绿是 run
[`44087331979`](https://github.com/yanhanruan/Mutsumi/actions/runs/44087331979)（`7fa555e`）；
随后因本机未配置 git 身份，改写了最近 3 个提交的作者信息（内容不变）并强制推送，
上面的 run 即改写后的复验。第 5 步收尾未执行，留待维护者决定。

### M1：媒体与系统音量

**现状**：Windows 端由 `media.rs` 通过 SMTC 提供曲目信息、播放控制、进度/拖动、多来源
切换，并通过音频端点提供系统音量/静音；前端 `MusicBadge.vue` 已完整支持这些能力。
macOS 端 `media_macos.rs` 全部返回 `unavailable`，`audio_macos.rs` 只提供 `degraded`
的音频活动信号；`platform_capabilities.rs` 的能力状态在编译期写死。

**技术路线**：采用开源的 `mediaremote-adapter`（ungive，BSD-3）：由系统自带、苹果签名的
`/usr/bin/perl` 加载随 app 打包的 `MediaRemoteAdapter.framework`，以 JSON 行输出正在
播放的信息（`stream`），并支持 `send`（播放/暂停/切歌等）与 `seek`。macOS 15.4 起
MediaRemote 只对苹果签名进程开放，这是目前社区普遍使用的绕行方式，报告在 macOS 26
上可用，也能看到浏览器内的播放。系统音量/静音不依赖它，走公开 CoreAudio
（`kAudioDevicePropertyVolumeScalar` / `kAudioDevicePropertyMute`）。

**与 Windows 的已知差异**（不追求对等，UI 按实际能力降级）：

- MediaRemote 的播放命令只会送到系统当前选中的“正在播放”来源。来源切换器列出全部
  来源（见下文“M1 补充”），但只有选中的来源可以控制，其余只读。
- 没有逐来源的“能否切歌/能否拖动”标志，先按可用处理，命令被拒时回报错误。
- 音量/静音是当前默认输出设备的系统级设置；设备不提供该属性（部分 HDMI/AirPlay）
  时对应控件不可用。

**步骤**：

1. **Spike（可行性，结论须 review 后才进入实现）**：在本机（Apple Silicon，macOS
   26.5.1，perl 5.34.1）验证：
   - 构建 universal（arm64 + x86_64）的 adapter；本机没有 CMake，优先评估用
     `xcrun clang` 的仓库内构建脚本，必要时再引入 CMake。
   - `get` / `stream` / `send` / `seek` 对 Apple Music、Spotify、Chrome、Safari、
     网易云音乐的读取与控制。
   - 打进 app 后，从带隔离标记（quarantine）的 DMG 安装并“仍要打开”后，perl 能否
     加载包内 ad-hoc 签名的 framework（Gatekeeper 可能拦截未公证的库）；若被拦，
     评估启动时复制到应用数据目录等对策。
   - x86_64（Rosetta 与 CI Intel）下的行为；以 macOS 13 为最低版本的可用性
     （系统自带 perl 是否存在）。
   - 引入方式：固定版本的源码 vendoring（附 LICENSE）对比 Rust crate `media-remote`。
   - 产出写入 [`MACOS-MEDIA-SPIKE.md`](MACOS-MEDIA-SPIKE.md)，给出 go / no-go。
2. **系统音量/静音**（与 spike 无关，可并行）：在 `audio_macos.rs` 现有 CoreAudio
   绑定基础上实现读写与设备变化监听，`system_volume` 按设备属性动态报告
   `available` / `unavailable`；接入现有 `media_set_volume` / `media_toggle_mute`。
3. **媒体后端**（spike 通过后）：
   - 新的 macOS 实现管理一个常驻的 adapter `stream` 子进程，解析 JSON 行并合成
     `MediaSnapshot`（位置由 elapsed time + 时间戳 + 播放速率推算），沿用
     `media-update` 事件。
   - 播放控制、`media_seek`、±10 秒跳转、重播映射到 `send` / `seek`。
   - 子进程异常退出时有限次重启；持续失败则回到 `unavailable`，不崩溃、不假装成功。
   - 能力状态改为运行时：`media_metadata` / `media_transport` 按 adapter 实际状态
     报告，变化时通知前端（前端目前只在启动时请求一次能力）。
   - 打包：framework 与脚本作为 macOS 资源进入 app bundle，universal 构建与 CI 校验
     同步更新。
4. **前端与文案**：`MusicBadge.vue` 适配单来源；`usePlatformCapabilities` 支持能力
   变化；About 能力清单更新；新增/变更文案提供 en / zh / ja。
5. **文档**：改写第 9 节“不采用私有 `MediaRemote`”的勾选项与 `MACOS-MEDIA-SPIKE.md`
   的结论，写明改变原因、风险、降级策略，以及每次 macOS 大版本需复测。

**测试与验收**：

- 自动化：adapter 输出解析与快照合成的 Rust 单测（固定样例）、命令映射单测、
  音量能力判定单测；前端单来源与能力变化的 Vitest；现有 Windows 测试不回退。
- 本机手动矩阵：上述 5 个播放器的曲目信息、进度、播放/暂停/切歌/拖动；内建扬声器、
  耳机/蓝牙、外接显示器（HDMI）、AirPlay 的音量/静音；从 DMG 安装后的完整链路。
- CI：三个 job 保持通过（推送集中进行，避免频繁触发）。

**完成标准**：macOS 上能显示并控制主流播放器（含浏览器）的当前曲目，系统音量/静音在
支持的设备上可用；adapter 不可用时界面干净降级；文档与三语文案同步；CI 全绿。

**不在 M1 范围**：多来源切换的对等实现；专辑封面、歌词等 Windows 端也没有的新 UI；未签名发布流程
（M4）。

**进度（2026-11-17）**：

- 第 1 步 spike 结论见 [`MACOS-MEDIA-SPIKE.md`](MACOS-MEDIA-SPIKE.md) 第 7 节；隔离标记对策选 A。
- 第 2–5 步已实现：`system_volume_macos.rs`（CoreAudio 音量/静音，按设备动态降级）；
  `media_macos.rs`（adapter 复制去标记、`stream` 子进程监管与重启上限、快照合成、
  `send`/`seek` 命令、退出时结束子进程并在下次启动清理残留）；`build.rs` 以
  `xcrun clang` 构建 universal framework 到 `gen/mediaremote/`，经
  `tauri.macos.conf.json` 打进 `Contents/Frameworks`（脚本与 LICENSE 在
  `Resources/mediaremote`）；能力状态改为运行时并通过
  `platform-capabilities-changed` 通知前端；音乐面板按 `systemVolume` 隐藏音量控件；
  About 的完整控制器文案改为不含 “Windows SMTC” 的平台中性表述（en/zh/ja）。
- 验证：Rust 360 通过（新增 12）、前端 393 通过、类型检查、发布契约 99 通过、Intel 目标
  编译检查通过；debug app bundle 中 framework 签名有效、符号链接完整；端到端：包内
  framework 带隔离标记时，启动后副本无标记、`stream` 正常运行，正常退出后子进程与
  pid 文件均被清理；音量只读冒烟读到本机默认输出设备。
- 2026-11-18 维护者用开发版实测（Apple Music）：曲目信息与进度正常；播放/暂停、
  下一首、拖动进度、±10 秒、重播全部生效，日志显示每条 `send`/`seek` 都成功返回。
  第一轮测试中按钮“完全没用”，第二轮未复现，原因待查；维护者怀疑与来源有关
  （Windows 支持多来源，macOS 目前只跟随系统当前的一个来源）。
- 同日修复宠物“一直跳舞”（M1 之前就存在）：`audio_macos.rs` 原来只看默认输出设备
  是否有进程在跑 I/O，而浏览器、Electron 应用和后台工具常常长时间空占输出流（本机
  是一个自 11-11 起常驻的 Python 进程）。现在 adapter 可用时还要求当前来源确实在
  播放，adapter 不可用时退回只看设备。代价：不接入“正在播放”的声音（游戏、通话）
  不再触发。本机验证：空占输出时不跳，播放约 3 秒后开始、暂停约 5 秒后停止。
- 收尾（2026-11-18）：多来源以只读方式完成（见下文“M1 补充”），维护者决定 M1 按通过
  结项。以下项目没有单独验证：Spotify 与网易云音乐（本机未安装）、Safari、Chrome 的
  控制（读取已由多来源进程验证）、音量写入与多种输出设备；第一轮按钮无响应未再复现，
  原因未查明。Windows 端待下次推送后由 CI 验证，结果记在这里。

#### M1 补充：macOS 多来源（只读，方案 A）

**背景**：维护者 2026-11-18 选定方案 A。MediaRemote 可以逐个来源读取曲目与播放状态
（本机 macOS 26.5.1 已用探针验证），但播放命令只会送到系统当前选中的来源
（[上游 issue #41](https://github.com/ungive/mediaremote-adapter/issues/41)）。唯一能
定向的办法是系统级的 now-playing override：它在进程退出后仍然生效，还会把其他程序
（包括键盘媒体键）的命令一起改道，上游已撤回，这里不采用。

**做法**：

1. **原生**：新增我们自己的 `src-tauri/macos/media_sources.m` 与
   `src-tauri/macos/media-sources.pl`，vendored 文件不改。`build.rs` 把前者一起编进
   `MediaRemoteAdapter.framework`，导出 `mutsumi_media_sources`；后者和 adapter 一样
   由 `/usr/bin/perl` 加载它。它每秒列出全部来源（应用、显示名、播放状态、标题、艺人、
   时长、进度与时间戳），只在内容变化时输出一行 JSON；父进程退出后自行结束。
2. **后端**（`media_macos.rs`）：常驻第二个子进程，复用 `stream` 的复制去标记、pid
   文件、残留清理与退出处理。它失败只会退回现在的单来源，不影响 `stream` 与控制。
   - `sessions` 列出全部有标题的来源，同一应用合并为一项。
   - `media_select` 与 Windows 语义一致：空字符串为自动；固定的来源暂时不在时按自动
     显示，固定保留。
   - 自动：显示系统选中的来源，可以控制；选中的来源没有标题时（例如 DisplayLink
     占位），显示正在播放的其他来源，只读。
   - 固定到非选中的来源：显示曲目与进度，`can_*` 全部为 false，并新增 `read_only`
     字段；后端也拒绝这时的播放命令，防止误发给别的应用。
   - 宠物的音频活动：任一来源在播放即算，不再只看选中的来源。
3. **前端**（`MusicBadge.vue`）：`read_only` 时不显示播放、切歌、重播与 ±10 秒按钮，
   原位置换成一行提示（en / zh / ja），静音与音量仍可用；进度条只读、不可拖动。来源名
   优先用后端给的应用名。Windows 不发这两个字段，行为不变。（最初是把按钮置灰、在曲目
   下方另加提示，实测在小尺寸宠物窗口里面板变高，顶部的来源切换器被裁掉，因此改为
   替换按钮行；只读面板在三种尺寸、三种语言下都比正常面板矮。）
4. **文档**：结果记在本节；`MACOS-MEDIA-SPIKE.md` 更新差异说明；`VENDORED.md` 注明
   framework 中含有我们自己的源文件。

**测试**：Rust 单测覆盖来源行解析、合并、选择规则和只读时拒绝命令；Vitest 覆盖只读
禁用、提示和来源名；本机在 Apple Music 与 Chrome 并存时验证切换、只读显示、回到自动后
控制正常，以及退出后两个子进程都被清理。

**不在范围**：控制非选中的来源（方案 B，AppleScript）；专辑封面。

**结果（2026-11-18）**：已实现。Rust 369 通过（新增 8）、前端 397 通过（新增 4）、
类型检查通过。本机开发版：两个子进程都正常启动并写入 pid 文件；Ctrl-C 退出后新的
来源进程自行结束，上游 `stream` 的残留在下次启动时被清理。维护者实测固定到非当前
来源（Chrome）时只读显示正常。未验证：Windows（等 CI）、打包后的 app。

### M4：未签名发布（计划，2026-11-19；已按 review 修订）

**现状**：

- `release.yml` 与 `staging-release.yml` 的 macOS 部分按 Developer ID 签名 + 公证设计。
  preflight（`verify-release-secrets.sh`）在创建 Release 之前就要求 6 个 Apple secret，
  所以本分支现在连 Windows 版也发不出去；合并进 main 后，Windows 的发布同样会被卡住
  （review 已确认）。
- 本机现有构建（没有配置签名身份）只有链接器自动加的签名：可执行文件的
  `Identifier=Mutsumi-62a2d92f85e03398`、`flags=adhoc,linker-signed`，整个 bundle 的
  资源没有被签名封存。从网上下载的这种 app 预计会被 Gatekeeper 当作“已损坏”拒绝，
  不能直接发布。desktop-ci 用 `--no-sign` 构建，`verify-macos-bundle.mjs --mode unsigned`
  也不检查签名。
- Tauri CLI 2.11.2（源码 `tauri-cli-v2.11.2` 已核对）：
  - `--no-sign` 同时跳过 macOS 代码签名（`tauri-bundler` 的 `macos/app.rs`）和更新包
    签名（`tauri-cli` 的 `bundle.rs`）。不加它时，只要生成更新产物
    （`createUpdaterArtifacts: true`）就要求 `TAURI_SIGNING_PRIVATE_KEY`。
  - 环境变量 `APPLE_SIGNING_IDENTITY` 优先于配置里的 `signingIdentity`
    （`interface/rust.rs`）。签名身份为 `-` 时执行
    `codesign --force -s - --options runtime`（开启 hardened runtime 时）。
- 自动更新：2026-09-05 本机本地协议测试中，链接器签名的 universal 构建从 9.9.8 成功
  自更新到 9.9.9（arm64，macOS 26.5.1），更新后的 bundle 没有隔离标记（见
  `TESTING-UPDATES.md`）。从 GitHub 下载、装进“应用程序”、经 Gatekeeper 放行之后再
  更新，这条真实路径还没走过。
- Qwen API Key 通过 `keyring` 存在登录钥匙串里，启动时读取。钥匙串按指定要求（DR）
  识别应用（Apple TN2206）；ad-hoc 签名的 DR 就是代码哈希，每次构建都会变。所以预计
  每次更新后第一次启动，保存过 Key 的用户会看到一次钥匙串授权弹窗（需输入登录
  密码）。待第 1 步验证。

**目标**：macOS 的 universal DMG 与更新包随同一个 GitHub Release 发布，使用 ad-hoc
签名、不经公证。用户按 README 的说明安装，之后能自动更新。Developer ID 流程保留切换
路径；它的实际可用性要等有凭据并跑通真实 staging 后才算验证。

**已确认的决定（2026-11-19 review）**：

1. **签名：本模块只实施 (a) ad-hoc。** 自签名证书 (b) 只作为实验后的备选：如果第 1 步
   证明 ad-hoc 每次更新都会弹钥匙串授权，并且维护者决定改用 (b)，必须先在本节补充
   计划并经 review 才能实施，不能只替换证书名。补充计划要写清：证书的生成与保管、CI
   如何导入、独立的 `self-signed` 校验模式（不能沿用 `adhoc` 模式“签名必须为 ad-hoc”
   的检查），以及 desktop-ci 与 staging 的策略。
2. **staging 构建指向 staging 渠道，并支持单独指定版本号。** 版本号要贯穿整个
   workflow（见第 3 步）。
3. **README 的中英两部分写安装说明；第一个 macOS 正式版的 release notes 用三语**
   （en/zh/ja）附安装步骤。路线表里的表述已同步调整。

**步骤**：

1. **本机实验（不推送）**：
   - **构建**：`tauri.macos.conf.json` 设 `signingIdentity: "-"`；构建时不加
     `--no-sign`，改用 CI 专用配置 `src-tauri/tauri.ci.conf.json`
     （`bundle.createUpdaterArtifacts: false`）关掉更新产物，本地和 CI 都不需要更新
     私钥。确认 `codesign --verify --deep --strict` 通过、`Identifier` 为
     `io.github.yanhanruan.mutsumi`、`flags` 含 `adhoc` 与 `runtime`，内嵌的
     `MediaRemoteAdapter.framework` 也已签名。
   - **签名身份的优先级**：源码已确认 `APPLE_SIGNING_IDENTITY` 优先；再实测一次
     （设一个不存在的身份，构建应在签名这一步失败）。
   - **Gatekeeper（需要维护者在机器旁）**：给 DMG 加上隔离标记模拟下载，安装到测试
     位置后打开，由维护者完成放行。记录 macOS 26.5.1 上的提示文字、“仍要打开”的位置，
     以及媒体 adapter 去标记后是否正常。
   - **钥匙串（需要维护者在机器旁）**：
     - 用真正的 Mutsumi 构建两个版本 A、B（只改版本号），装在同一路径，bundle
       identifier 相同。读写走 app 自己的 `keyring` 调用：在设置里保存 Key，启动时读取。
     - 实验组：A、B 都用 ad-hoc 签名。在 A 里保存一个测试 Key，用 B 覆盖 A 后启动，
       看是否弹出钥匙串授权。
     - 对照组：A、B 用同一张临时自签名证书签名，重复上面的步骤，预期不弹窗。证书放在
       临时钥匙串里，用完删除。
     - 前提：本机钥匙串里没有真实的 Qwen Key（只查条目是否存在，不读取内容）。如果
       有，改在一个单独的 macOS 测试用户里做。测试 Key 用完在设置里清空。
   - 结论写进本节，据此决定是否启动 (b) 的补充计划。
2. **配置与校验脚本**：
   - `tauri.macos.conf.json` 写入 `signingIdentity: "-"`；新增 `tauri.ci.conf.json`。
   - `verify-macos-bundle.mjs` / `macos-bundle-contract.mjs` 新增 `adhoc` 模式：整体签名
     有效、为 ad-hoc 且没有 Team ID、启用 hardened runtime、权限里没有
     `get-task-allow`，再加 DMG 完整性，并补单元测试。
   - desktop-ci 的 universal 任务去掉 `--no-sign`，加
     `--config src-tauri/tauri.ci.conf.json`，用 `--mode adhoc` 校验，不注入任何
     secret。更新包的签名由 staging 验收。Intel 任务保持 `--no-sign` 不变。
3. **发布流程**：
   - **签名模式**：新增 Actions 变量 `MACOS_SIGNING`，未设置时为 `adhoc`；设成
     `developer-id` 时走现有的签名、公证、DMG 公证与替换步骤。
   - **preflight**：始终检查更新签名私钥；Apple secret 只在 `developer-id` 模式下要求。
   - **macOS 任务**：按模式分支。`adhoc` 只构建、上传，并用 `--mode adhoc` 校验。最后的
     `verify-release-assets.mjs --require-macos-universal` 不变。
   - **staging 版本号**：
     - 新增 `scripts/resolve-release-version.mjs`（纯函数 + 命令行），在 staging 的第一个
       任务里解析一次“生效版本”。
     - 没填 `version` 输入时用提交里的版本。填了就必须是 `X.Y.Z`：纯数字、不带前导零、
       每段不超过 65535，以兼顾 NSIS 与 macOS 的版本号格式；否则在创建 Release 之前
       失败。
     - 输入通过环境变量传给脚本，不直接拼进 shell 命令。
     - 这一个输出同时用于：Windows 与 macOS 的构建（`--config` 覆盖版本）、Release
       名称与正文、以及最终的 `--expect-version`。
     - 单元测试覆盖未填写、合法覆盖和非法输入（带 `v` 前缀、预发布后缀、空格、超出
       范围、含 shell 特殊字符）。
   - **staging 渠道**：staging 的两个平台构建都加上 `tauri.github-staging.conf.json`。
   - **契约测试**：同步更新 `release-workflow-contract.test.mjs`，覆盖两种签名模式；
     `adhoc` 模式的任务里不出现 Apple secret；staging 全程只有一个版本来源。
4. **文档**：
   - `RELEASING.md`、`TESTING-UPDATES.md`：默认的 ad-hoc 模式；Developer ID 保留切换
     路径，实际可用性待凭据和真实 staging 验证；macOS 第 3、4 层的测试步骤，以及哪些
     仍未证明。
   - README 中英安装说明：从 Releases 下载 DMG，拖进“应用程序”（不要直接在 DMG 里
     运行，否则无法更新）。首次打开会被拦：macOS 15 及以上到“系统设置 → 隐私与
     安全性”点“仍要打开”，macOS 13–14 可以按住 Control 点按后选“打开”。也给出
     `xattr` 命令作为备选，并说明为什么没有签名。
   - README 顶部的平台状态等第一个 macOS 正式版发布时（M6）再改，避免提前宣称已发布。
5. **推送与 CI（每次推送前先问维护者）**：M1 与 M4 的提交一起推送，一次 desktop-ci
   同时验证 M1 的 Windows 部分和新的 ad-hoc 校验。
6. **真实验收（两次 staging 运行，每次 dispatch 前先问维护者）**：
   - 两次都用 `version` 输入，A 低于 B。
   - 版本 A：CI 全绿。在本机用浏览器从 staging 页面下载 DMG，装进“应用程序”，经
     Gatekeeper 放行后打开。检查宠物、音乐面板（真实下载后的 adapter 去标记）、
     开机自启开关和钥匙串。
   - 版本 B：在已安装的 A 里“关于 → 检查更新”，下载、安装、重启后显示 B。更新后没有
     Gatekeeper 提示、没有隔离标记，按第 1 步的结论检查钥匙串。
   - 可选：在 Rosetta 下重复一次更新（即 M2 中的 x86_64 补验）。
   - 证据（版本、架构、系统版本、截图或日志）记在本节。

**完成标准**：

- 本分支在 `adhoc` 模式下的 staging 运行全绿，Release 中有完整的 Windows 与 universal
  macOS 资源，`latest.json` 通过校验。
- 本机完成“下载 → 安装 → 放行 → 运行 → 自动更新”的全链路并留下记录。
- README 与发布文档已更新，desktop-ci 三个任务通过。
- `developer-id` 模式的静态契约测试仍然通过。这只说明切换路径还在；它能否真正签名和
  公证，要等有凭据并跑通真实 staging 后才算验证。

**不在 M4 范围**：

- 发布第一个 macOS 正式版、改 README 顶部状态（M6）；公证。
- 自签名证书 (b) 的实施：需要时另补计划并经 review。
- 把 hotfix/v1.5.4 合进本分支：M6 之前单独处理，因为正式版版本号要高于已发布的
  Windows 版本。
- Windows 第 4 层真机升级测试（维护者需要时再做）。

**风险**：

- **钥匙串弹窗**：ad-hoc 签名下每次更新都可能弹一次，见第 1 项决定。
- **Gatekeeper 门槛**：macOS 15 起只能去系统设置里放行，README 要写清楚；能做的只有
  文档，没有技术绕过。
- **App Translocation**：用户直接在 DMG 或“下载”文件夹里运行时，app 被系统挪到只读
  位置，更新会失败。README 必须强调先拖进“应用程序”；以后可以考虑在 app 里检测并
  提示。
- **没有管理员权限的用户**写不了“应用程序”文件夹，自动更新会失败，在 README 里说明。
- **发布耦合**：合并后每次发布都要求 macOS 任务通过，macOS 构建出问题时 Windows 的
  紧急修复也会被卡住。暂时接受；需要时再加只发 Windows 的出口。
- **以后切换到 Developer ID**：签名身份会变一次（钥匙串可能再弹一次）；切换前要先用
  真实凭据跑通 staging。

**第 1 步进度（2026-11-19，本机 Apple Silicon，macOS 26.5.1）**：

- **ad-hoc 构建**：`signingIdentity: "-"` 加 `tauri.ci.conf.json` 构建 universal app 与
  DMG。Tauri 由内向外签名：`MediaRemoteAdapter.framework` → 可执行文件 → 整个 app。
  新的 `--mode adhoc` 校验全部通过：`Identifier=io.github.yanhanruan.mutsumi`、
  `flags=0x10002(adhoc,runtime)`、没有 Team ID、资源已封存
  （`Sealed Resources version=2`）、没有 entitlements，framework 也是 ad-hoc 签名。
  `spctl` 拒绝，符合未公证的预期。
- **本地打 DMG 要设 `CI`**：Tauri 只在环境变量 `CI` 存在时跳过 Finder 排版脚本
  （`--skip-jenkins`）。本地没设时 Finder 的 AppleEvent 超时（-1712），DMG 失败。
  GitHub Actions 自带 `CI=true`，不受影响；本地复现 CI 要加 `CI=true`。
- **签名身份的优先级**：实测设置一个不存在的 `APPLE_SIGNING_IDENTITY` 时，Tauri 用它
  签名，并在签名这一步失败（`no identity found`），不会退回 ad-hoc。
- **钥匙串（不需要人参与的部分）**：app 的指定要求是 `cdhash H"…" or cdhash H"…"`
  （每个架构一个哈希）。在一个独立的临时钥匙串里，ad-hoc 签名的探针创建的条目把
  它记为 `requirement: cdhash H"…"`。所以 ad-hoc 下每次更新后都过不了这项检查，与
  预期一致。转储里没有看到分区（partition）条目，自签名证书能否避免弹窗仍要靠对照组
  观察。
- **自签名证书**：`codesign` 拒绝使用本机未信任的自签名身份（`no identity found`；
  `security find-identity` 显示 `CSSMERR_TP_NOT_TRUSTED`）。所以对照组需要维护者先把
  临时证书设为代码签名信任（这是修改信任设置，须维护者本人操作），测完再移除。
- **前提**：本机钥匙串里没有真实的 Qwen Key 条目（只查了条目是否存在）。
- **待维护者在机器旁完成**：Gatekeeper 放行流程；钥匙串实验组（A → B 是否弹窗）；
  对照组（可选）。

**第 3 步进度（2026-11-19）**：

- **签名模式**：
  - Actions 变量 `MACOS_SIGNING` 由 preflight 解析一次：未设置时为 `adhoc`，其他未知值
    直接失败；结果作为 `macos_signing` 输出。
  - macOS 任务按模式只运行对应的步骤，条件全部是精确匹配，不用 `!=` 兜底，避免拼写
    错误时悄悄构建成 ad-hoc。
  - ad-hoc 的构建与校验步骤里没有任何 Apple secret。Developer ID 的步骤保持原样，只是
    加了条件。
- **preflight**：更新签名私钥始终必需；Apple secret 只在 `developer-id` 下必需。
  `release-credential-readiness.yml` 固定为 `developer-id`，仍要求全部 Apple secret。
- **staging 版本号**：
  - `version` 输入只在 preflight 读取一次（经环境变量），解析校验后作为 `version` 输出。
  - Windows 与 macOS 各自把同一个版本写进 overlay
    `src-tauri/tauri.staging-version.conf.json`（已加入 `.gitignore`）。
  - Release 名称、正文与最终的 `--expect-version` 都用这一个值。
  - 已核对 tauri-action v1 源码：`args` 里的 `--config` 会参与版本解析，资源命名与
    `latest.json` 用的是覆盖后的版本。
- **staging 渠道**：staging 的三个构建都合并 `tauri.github-staging.conf.json`；
  production 流程里不出现。
- **测试**：
  - 工作流契约测试从 17 条增加到 24 条，包括实际运行 preflight 脚本的测试（Windows 上
    跳过）。
  - 注入 5 种典型错误，全部被测试发现：Apple 步骤没加条件、ad-hoc 步骤混入 Apple
    secret、Windows 构建漏掉版本 overlay、版本输入被拼进 shell、用 `!=` 兜底。
  - release-contract 121 条、前端 397 条全部通过。
- **未验证**：还没有在 GitHub 上实际运行（等第 5、6 步）。`RELEASING.md` 与
  `TESTING-UPDATES.md` 对发布流程的整体描述仍按 Developer ID 写，第 4 步更新。
- **已知取舍**：ad-hoc 模式下 tauri-action 在同一步里构建并上传，签名校验在上传之后。
  校验失败时工作流失败、最终校验不会运行，草稿也不会被发布；staging 期间测试者仍要
  等全部任务变绿再检查更新，与现有规则相同。

**第 4 步进度（2026-11-19）**：

- **`RELEASING.md`**：
  - 开头改为按两种签名模式描述，并新增 “macOS signing modes” 一节：对照表、ad-hoc
    的代价，以及以后切换到 Developer ID 的步骤；写明 Developer ID 尚未用真实凭据验证。
  - 一次性设置写明 ad-hoc 只需要第 1–3 步的更新签名私钥，Apple 的第 4–6 步只用于
    `developer-id`。
  - 发布闸门图按模式写。
- **`TESTING-UPDATES.md`**：
  - 第 3 层：默认只需要更新签名私钥；说明 `version` 输入与 staging 渠道。
  - 新增 macOS 第 4 层真实升级步骤：两次 staging 运行、用浏览器下载、Gatekeeper
    放行、在 app 内更新，以及更新后的检查项。
  - Windows 第 4 层第 2 步改用 `version` 输入，不必提交版本号。
  - 就绪清单新增第 13 项（ad-hoc 客户端的真实升级）。
- **README（中英）**：新增 macOS 安装步骤：下载 DMG、拖进“应用程序”、按系统版本
  放行首次启动、`xattr` 备选命令、自动更新的前提；另附“为什么没有签名”的说明，
  包括更新后钥匙串可能询问一次。说明可用性的那句仍写“还没有随正式版发布”。
- **`docs/release-notes/README.md`**：要求第一个包含 macOS 的正式版 release notes 用
  en/zh/ja 三语写安装步骤。
- **`MACOS-DEVELOPMENT-HANDOFF.md`**：与 CI 一致的本地构建命令改为 ad-hoc 版本。
- **待定**：
  - README 中 macOS 15 及以上放行步骤的按钮文字（“完成”“仍要打开”），以维护者在
    macOS 26.5.1 上手动检查看到的为准。
  - 钥匙串那一句要按第 1 步实验的实际结果调整。
- **M6 时要做**：README 顶部的平台状态，以及中英两处“还没有随正式版发布”，改为
  已发布；写第一个 macOS 正式版的三语 release notes。
- **验证**：
  - release-contract 121 条全部通过。
  - 前端测试第一次运行有 1 条失败，当时机器负载约 60，没有记下是哪一条；之后连续 4 次
    397 条全部通过。没有任何前端测试读取这些文档。

## 5. 总体技术方案

### 2026-09-05～09-07 本地 updater 人工协议测试与工具修复

- 按 `TESTING-UPDATES.md` 的 macOS local runbook，在 Apple M5 / macOS 26.5.1 上用
  `ebf12c0` 的 universal 测试版验证：arm64 原生与 x86_64（Rosetta）的缺失平台、
  签名错误、下载中断均报错且旧版不变；跨平台缺失条目检查仍能向另一架构提供更新。
  成功升级的 `ok` 场景仅有 arm64 记录：最后执行 9.9.8 → 9.9.9，重启后 About
  显示 9.9.9。x86_64（Rosetta）成功升级仍待验收，不能由 arm64 结果推定通过。
  结果与证据见 `TESTING-UPDATES.md`。
- 这是 ad-hoc 签名的本地证据，不代表 Developer ID、公证或 Layer 4 真实升级。
- 顺带修复本地工具三处问题：奇数字节安装包下中断日志缺失、Mac 上误用
  `missing-windows` 等于正常更新、缺失/签名错误场景未覆盖 `darwin-aarch64-app`
  这类安装器键。本地 HTTP 测试 10/10，发布契约 99/99。
- 测试中 9.9.8 在更新检查显示“已是最新版本”后发生一次 WebKit 崩溃；安装文件
  未改变，但原因未定，尚不能排除更新窗口关联，需继续排查。

### 2026-09-03 进度核对与本地 updater 切片（人工 review 已通过）

- Phase 1、4 的实现与已记录测试已完成；Phase 2、3、5 的实现已完成，但完整
  桌面、外设、权限和三语视觉矩阵仍 pending，不能按“实现完成”认定验收完成。
- Phase 6 的 CI、签名接线与外层 DMG 公证修复已完成；真实凭据 readiness、
  signed staging、Gatekeeper、安装和跨版本更新仍 pending。此前三宿主 CI 证据
  属于文中记录的历史提交，不代表 `fcaac03` 已完成新的远程 CI。
- Phase 7 正在补齐可执行验收工具。本切片扩展本地 updater 工具到 Windows、
  Apple Silicon 和 Intel：universal manifest、按平台注入签名错误/缺失条目、
  真正截断下载，以及 macOS 双版本人工 runbook。7 项本地工具 HTTP 测试通过；
  不冒充真实客户端升级结果；用户已完成人工 review 并批准提交。
- 下一验收动作：用隔离测试 app 执行本地协议负例；正式
  发布前仍需完整 signed staging 和第 7 阶段真机矩阵。

### 5.1 平台模块边界

保持前端调用的命令名和事件名稳定，把平台差异收敛到 Rust 内部：

```text
src-tauri/src/platform/
├── mod.rs
├── capabilities.rs
├── audio/
│   ├── mod.rs
│   ├── windows.rs
│   └── macos.rs
├── media/
│   ├── mod.rs
│   ├── windows.rs
│   └── macos.rs
├── cursor/
├── idle/
├── window/
└── webview/
```

实施时不要求一次性移动全部文件。优先建立接口和 macOS 编译路径，再按模块逐步迁移，以降低 Windows 回归风险。

### 5.2 Capability 模型

新增一个统一命令，例如 `get_platform_capabilities`，至少返回：

- `audioActivity`
- `mediaMetadata`
- `mediaTransport`
- `systemVolume`
- `idleDetection`
- `globalCursor`
- `deepWebSearch`
- `hardwareDetails`
- `revealInFolder`

每项应区分：

- `available`：当前平台和系统版本可用；
- `permissionRequired`：需要用户授权；
- `unavailable`：当前实现不支持；
- `degraded`：功能可用但能力不完整。

前端根据 capability 隐藏、禁用或解释相关入口。所有用户可见说明必须进入现有 `en` / `zh` / `ja` i18n 系统。

### 5.3 安全和隐私原则

1. 透明桌宠允许一个严格限定的例外：仅启用 Tauri/Wry 为透明
   `WKWebView` 使用的 `macos-private-api`，仅用于官网/GitHub 直分发版本；
   不扩大到其他系统集成，也不以此版本申请 Mac App Store 上架。
2. ~~不为了音乐控制引入 `MediaRemote` 等私有 Apple API。~~2026-11-17 起改为：音乐控制经随包的
   `mediaremote-adapter` 使用 `MediaRemote`，只用于 now-playing 读取与播放控制，失败时降级为
   `unavailable`；其他系统集成仍只用公开 API。
3. 不扩大任意远程网页的 Tauri IPC 权限。
4. 麦克风、辅助功能、屏幕与系统音频等权限按需申请；拒绝授权不能阻止应用启动。
5. API Key 继续只写入系统凭据存储，macOS 使用 Keychain。
6. 所有原生调用都提供错误和降级状态，不使用“返回成功但什么也没做”的 fallback。

## 6. 分阶段实施计划

### Phase 0：构建基线与决策锁定

工作项：

1. 安装 Rust stable、Xcode Command Line Tools 和 Tauri macOS 构建依赖。
2. 记录 `npm test`、`npm run build`、`cargo test`、`cargo check` 的基线结果。
3. 锁定最低 macOS 版本、架构、分发方式和媒体功能边界。
4. 为 Windows 和 macOS 建立功能矩阵，确认 MVP 范围。

验收：

- 能稳定复现当前 macOS 编译错误并形成清单。
- review 本文第 3 节中的所有产品决策。
- Windows 现有测试基线有记录。

### Phase 1：打通 macOS 编译和启动

工作项：

1. 拆分 `audio`、`media` 的公共接口与平台实现。
2. 修复 `lib.rs` 中无条件创建 Windows-only 状态和注册命令的问题。
3. 引入 capability 命令；macOS 尚未实现的能力返回明确状态。
4. 处理 `search/webview.rs` 中的 WebView2 专属类型，使 macOS 可以编译。
5. 补齐最小 macOS bundle 配置与 `.icns` 图标。

验收：

- `cargo check`、`cargo test`、`npm test`、`npm run build` 在 macOS 通过。
- `npm run tauri dev` 可启动主窗口、设置窗口和关于窗口。
- 未实现的功能不会导致 panic，也不会伪装成成功。

### Phase 2：桌宠核心窗口体验

工作项：

1. 验证透明背景、无边框、置顶、阴影和窗口层级。
2. 实现 macOS 全局光标位置采集，恢复逐像素点击穿透。
3. 为窗口尺寸与位置更新实现 macOS 原子路径，修复卡牌模式切换。
4. 验证拖拽、屏幕边缘、多显示器、不同缩放比例和负坐标。
5. 验证菜单栏图标、显示/隐藏、退出和多窗口聚焦。
6. 保持 Dock 图标常驻，并验证 Dock 点击、应用激活和设置窗口聚焦策略。

验收：

- 透明区域不拦截下层应用点击，角色可交互区域保持可点击。
- 主窗口在单屏、双屏和不同缩放比例下不会跳动、越界或丢失。
- 托盘、隐藏、再次显示和完全退出均符合 macOS 习惯。
- Dock 图标始终可见，点击后能正确激活应用并恢复可用窗口。
- 卡牌、聊天、设置和关于窗口开关无闪烁或尺寸错位。

### Phase 3：系统集成

工作项：

1. 实现系统空闲时间采集和睡眠/唤醒恢复，接回飞行屏保状态机。
2. 验证并调整全局快捷键；macOS 显示形式改为 `⌃` / `⌥` / `⌘` 语义。
3. 验证 LaunchAgent 自启动、单实例和 Keychain。
4. 完善系统状态和硬件信息的 macOS 实现或降级展示。
5. 使用 Finder 实现 `reveal_in_folder`。
6. 检查休眠、锁屏、切换用户、外接显示器插拔后的状态恢复。

验收：

- 自动飞行只在满足空闲条件时触发，睡眠唤醒后不会误触发。
- 权限拒绝、快捷键冲突和自启动失败均有明确状态。
- API Key 不会以明文出现在应用数据或日志中。

Apple Silicon 真机单实例记录（2026-08-21）：

- 首实例启动后创建 `/tmp/com_mutsumi_app_si.sock`；第二实例在约 0.8 秒内以状态 0 退出，首实例持续运行。
- 在同一系统脚本中先将 Finder 置前，再启动第二实例，最终前台进程为 `Mutsumi`，证明通知回调会激活已有窗口。
- 强制终止留下的陈旧 socket 能在下一次启动时被插件识别并接管；本次测试产生的 socket 已清理。
- 可重放脚本改用标准 macOS Quit Apple Event，不需要辅助功能“发送按键”权限；正常退出后进程、LaunchServices 注册与 `/tmp/com_mutsumi_app_si.sock` 均已消失。

Apple Silicon Dock/LaunchServices 记录（2026-08-21）：

- 可重放命令为 `npm run test:macos-lifecycle-smoke -- --app <Mutsumi.app> --arch arm64`；同一 universal app 也以 `--arch x86_64` 在 Rosetta 下启动验证。
- 两种 slice 均被 LaunchServices 报告为 `ApplicationType=Foreground`、`CanBecomeFrontmost=true`、已注册并完成 ready signal；`Info.plist` 为 `CFBundlePackageType=APPL`，且没有启用 `LSUIElement` / `LSBackgroundOnly`。
- Rosetta 首次重放暴露了第二进程退出与主实例聚焦的时序竞态；现保留即时恢复，并在约 1 秒后做一次有界聚焦重试。修复后第二次启动在两种 slice 下均只保留原 ASN 和 PID，并将已有实例重新置前。
- 标准 Quit Apple Event 随后完成进程、LaunchServices 注册和单实例 socket 清理；失败清理只操作预检后出现且与精确 bundle 路径/PID 匹配的测试实例，确认进程消失前不会删除 socket。
- 该 smoke 证明 Dock 前台资格与激活链路，不替代真实点击 Dock 图标、隐藏后恢复、多显示器和睡眠/唤醒人工矩阵。

### Phase 4：音频、媒体和联网搜索专项

#### 4A. 音频与媒体

先做技术 spike，再决定首发能力：

1. 评估公开 API 是否能可靠获得系统音频活动状态。
2. 评估公开 API 对跨应用 now-playing 元数据和播放控制的覆盖率。
3. 评估系统音量、静音和 seek 的可用性及权限成本。
4. 输出 Spotify、Apple Music、浏览器视频等实际兼容性报告。

决策顺序：

- 首选：公开 API，可靠且无需过度权限。
- 次选：保留音频活动动画，媒体元数据和控制显式降级。
- MVP fallback：隐藏音乐控制器相关入口，但不影响其他功能。
- ~~排除：依赖私有 `MediaRemote` 框架发布生产版本。~~（2026-11-17 起由“收尾计划”M1 取代：采用 `MediaRemote`，见 [`MACOS-MEDIA-SPIKE.md`](MACOS-MEDIA-SPIKE.md) 第 7 节）

#### 4B. 联网搜索

1. 保留现有隐藏单例 WebView、cookie warm-up、串行导航和人工验证流程。
2. 为 WKWebView 实现正文页面脚本执行与结果回读。
3. 不把任意正文域加入可调用 Tauri IPC 的 capability 范围。
4. 保持超时、取消、休眠恢复和无网络情况下的安全降级。

Apple Silicon WKWebView 真机记录（2026-08-21）：

- 可重放命令为 `MUTSUMI_SERP_QUALITY=duckduckgo npm run tauri dev`；质量
  harness 使用 `src-tauri/src/search/bench.rs` 中固定的 14 组用例，
  macOS 报告写入 `~/Library/Logs/com.mutsumi.app/serp-quality-report.md`。
- DuckDuckGo 14 组中/日/英质量用例全部完成 SERP 渲染、解析和最多两条结果输出。
- 天气、股价和汇率等 5 组触发正文深挖并成功回读渲染后 HTML；其中一组首条正文无相关信息后继续使用第二条结果成功补强，验证了既有 fallback 顺序。
- 全程未出现 `evaluateJavaScript` 错误、回调 channel 丢失或脚本执行超时。
- 正文回读由 Rust 通过 WKWebView completion callback 拉取；`webview-serp` capability 仍只授权搜索引擎域，未加入任何正文结果域。
- macOS 13、Intel、断网/恢复、休眠/唤醒和真实 challenge 人工解锁仍进入发布前矩阵。

验收：

- 媒体 capability 与真实可用能力一致。
- 没有音乐权限或没有媒体会话时，桌宠仍正常运行。
- 支持的搜索引擎可返回渲染后 SERP；正文深挖成功或安全降级。
- 任意结果页不能调用应用命令或获得额外本地权限。

### Phase 5：跨平台 UI 与 i18n

工作项：

1. 前端按 capability 控制设置项、徽章、提示和控制按钮。
2. 为所有新增文案补齐 `Translations` 类型及 `en` / `zh` / `ja` 翻译。
3. 适配 macOS 字体、快捷键符号、滚动条和安全区域。
4. 更新 About、README、下载说明和功能差异说明。

当前记录（2026-08-21）：

- Settings 已根据 capability 隐藏不可用媒体面板、禁用不可用的
  闲置飞行，并对 macOS 降级音频活动给出三语说明。
- About 功能清单现在使用同一 capability contract；capability 未解析
  或 IPC 失败时保守地只展示平台无关功能，不会伪造媒体能力。
- README 已记录 Windows/macOS 功能差异、开发状态与当前下载边界。
- 设置、关于和更新窗口共用同一标题栏组件；macOS 按可用操作使用
  左侧交通灯（设置为红/黄，关于与更新仅红色关闭），Windows 等平台
  维持右侧按钮。固定尺寸窗口不再提供无效的最大化按钮，标题栏操作
  已补齐三语 tooltip 与 aria-label，DOM/键盘焦点顺序与视觉顺序一致。
- macOS 字体、滚动条、安全区和三种语言的完整视觉矩阵仍待真机验收。

验收：

- 不存在硬编码用户可见字符串。
- 三种语言下均无溢出、截断和错误占位。
- 不支持能力不会显示可点击但无反应的控件。

### Phase 6：构建、签名、更新与发布

工作项：

1. 配置 macOS app bundle、DMG、图标、标识符和最低系统版本。
2. 建立 arm64、x86_64 或 universal 构建流程。
3. 配置 Developer ID 签名、hardened runtime、entitlements 和 notarization。
4. 扩展 staging 与 release workflow，保留 Windows 构建并新增 macOS job。
5. 更新发布资产校验脚本，使 updater manifest 同时校验 Windows 和 macOS。
6. 完成从旧 macOS 版本到 staging 版本的真实升级测试。

当前记录（2026-08-31）：

- 新增 `desktop-ci` workflow，在每个 PR 与相关 main 推送时保留 Windows
  前后端回归，同时构建未签名 universal app/DMG。可复用的 bundle contract
  会校验可执行文件恰好包含 `arm64` + `x86_64`、`Info.plist` 最低 macOS
  13.0、`APPL`/非 Agent/非后台 Dock 资格、唯一 DMG 及 `hdiutil` 完整性；
  CI 产物仅保留七天，不进入 Releases。
- Apple M5 真机已实际构建 universal app 与 unsigned DMG；`lipo` 返回
  `x86_64 arm64`，bundle 最低系统版本为 13.0，`hdiutil verify` 通过。Rust
  347 项、前端 387 项、发布/bundle/生命周期纯契约 57 项通过；原生 arm64 与
  Rosetta x86_64 生命周期 smoke 均确认前台启动、单实例激活及正常退出清理。
  Draft PR #18 中验证官方 Action v7 升级的 `desktop-ci` run 32815861642 已在 GitHub-hosted
  `windows-latest` / `macos-latest` 完整通过；checkout、setup-node 与
  upload-artifact 均升级到官方 v7，首轮 run 暴露的 Node.js 20 Action 弃用
  提示已消失。详细环境、命令、受控沙箱失败说明和仍待人工矩阵见
  [`MACOS-DESKTOP-TEST-RECORD.md`](MACOS-DESKTOP-TEST-RECORD.md)。随后
  `macos-15-intel` 已在原生 `x86_64-apple-darwin` host 上完成 Rust 测试、
  unsigned app build 与 LaunchServices 生命周期；它关闭了“只有 Rosetta 证据”的
  核心架构缺口。当前功能锚点 `6adc5ed` 的 Draft PR run 33239271856 又在 Windows
  4 分 25 秒、Apple Silicon 10 分 07 秒、原生 Intel 14 分 03 秒内全部通过；两个
  macOS job 都实际完成 Finder Apple Event 首启、对应原生架构、singleton 与 Quit
  清理。它是 Finder 打开语义的自动化正例，不冒充人的鼠标双击或外部设备 UI 观察。
  Developer ID 签名、notarization/stapling、Gatekeeper 和外部设备上的可见 UI
  观察仍待完成。
- 本机原生 bundle 验证发现原 identifier `com.mutsumi.app` 以 `.app` 结尾，
  Tauri 明确提示可能与 macOS bundle 扩展冲突。产品已在正式签名前冻结
  `io.github.yanhanruan.mutsumi`，并仅通过 `tauri.macos.conf.json` 覆盖 macOS；
  根配置继续使用原值，避免迁移 Windows app-data 与凭据命名空间。signed bundle
  contract 会要求新 identifier 精确匹配，并继续拒绝以 `.app` 结尾的值。本机
  `--target universal-apple-darwin --bundles app --no-sign` 构建已确认 overlay
  生效，产物仍为 `arm64` + `x86_64`、最低 macOS 13.0；该切片的前端
  387/387、Rust 348 passed / 36 ignored 与纯契约 59/59 均通过。随后 Draft PR
  run 32822830132 已重新构建 app/DMG，contract 明确输出新 identifier、双架构、
  macOS 13.0 与 DMG 完整性，且 annotations 为 0。
- Phase 6B 已把 release/updater 资产检查拆成可单测的纯契约：现有 Windows
  release 继续要求 NSIS，且 manifest 的每个 platform entry 都必须指向本
  release 中的非空资产，内嵌 signature 必须与上传的 `.sig` 原文完全一致。
  `--require-macos-universal` 门禁额外要求唯一 DMG，以及同时供
  `darwin-aarch64` / `darwin-x86_64` 使用的同一个签名 `.app.tar.gz`；该开关
  已在 staging/production 最终 job 启用，任何单平台或部分上传都不能被
  伪装成双平台完成。post-publish gate 已改为验证所有唯一 updater URL，
  并明确跳过 draft/prerelease，避免把 rolling `staging` 错绑到生产版本 tag。
- Phase 6C 已把 app/DMG 本体检查拆成可单测的纯契约与 macOS CLI。当前
  `desktop-ci` 启用 unsigned 模式；staging/production 已接入 signed 模式，定义
  Developer ID Application 签名、hardened runtime、安全时间戳、禁止
  `get-task-allow`、app/DMG Gatekeeper 接受以及 DMG stapling 门禁，但在
  Developer ID 与 App Store Connect secrets 配好、首个 credentialed staging
  运行通过前不能标记正例。macOS 配置显式固定 `hardenedRuntime: true`，当前
  无需特殊 entitlement。
- Phase 6D 已将 production 与 rolling staging 拆成 secret preflight，再执行
  Windows → macOS → final gate 三段顺序 release job。preflight 只在创建 release
  前拒绝缺失或基础格式错误的凭据，证书身份与 notarization 仍由 macOS job 实证；
  Windows 先创建 release 并生成 NSIS manifest；macOS 通过同一
  release ID 上传签名/notarized universal 资产，`tauri-action@v1` 合并平台项并
  保留 canonical notes；final job 将 v1 的 GitHub API asset ID 严格映射为同一
  release ID/tag/channel、受控 tag 的公开下载 URL，再要求完整 Windows + universal macOS
  contract。staging reset 不再吞掉删除失败，最终还会校验 rolling tag 指向本次
  workflow SHA。Windows/macOS 两边均在 signed workflow 内运行 Rust tests。
  证书和 `.p8` 只写入 `RUNNER_TEMP`，构建后以 `if: always()` best-effort 清理；
  runner 被强制终止时不能宣称 cleanup step 必然执行。另有手动触发、仅
  `contents: read` 的 `release-credential-readiness`：它用临时文件实签并验证
  updater 私钥与已提交公钥匹配，临时 codesign 验证 Developer ID 私钥，再用
  `notarytool history` 做只读 Apple 认证；不会创建 Release/tag/artifact 或提交
  notarization。静态 workflow 契约可自动验证结构，当前
  发布/bundle/生命周期/workflow 纯契约为 88/88；真实 Apple
  凭据、签名身份和 notarization 服务结果不能伪造。接线提交 `b027006` 的 Draft
  PR run 32828050890 已在 Windows/macOS 分别用时 2 分 28 秒与 8 分 32 秒通过，
  annotations 均为空；该 run 只执行双平台回归、静态契约与 unsigned universal
  bundle，不读取 release secrets，也不构成 signed/notarized 正例。2026-08-31
  只读 secret 名称审计仍只看到 `TAURI_SIGNING_PRIVATE_KEY`；其余 Apple secrets
  未配置，因此没有触发 readiness 或 signed workflow。

2026-09-01 发布接线复核与修复：

- 锁定的 Tauri CLI 2.11.2 自动公证/附加票据的是 `.app`，外层 DMG 只被签名。
  production/staging 现显式提交外层 DMG，等待 `Accepted` 后执行 staple 和票据
  验证，再运行完整 signed bundle gate。通过后才按受控 Release ID/tag/channel
  替换同名 DMG，确保远程下载的是附有票据的最终字节；updater archive/signature
  与 Windows 资产不参与替换。
- 发布契约新增公证拒绝/未完成、票据失败、错误 Release 与上传失败的负例，以及
  workflow 缺少 DMG 公证或过早上传时的回归门禁。纯契约 99/99 通过；这仍是本机
  自动化验证，真实 Apple 凭据、公证服务和 signed staging 正例继续保持 pending。

验收：

- 新机器可从 DMG 安装，Gatekeeper 不显示未签名或损坏警告。
- `spctl`、签名校验和 notarization 检查通过。
- Apple Silicon 与 Intel 目标均可启动。
- 自动更新下载正确的平台产物，失败时不会破坏现有安装。
- Windows NSIS、签名和 updater 流程保持通过。

### Phase 7：回归与发布门禁

自动化门禁：

- Vue/TypeScript 构建与 Vitest。
- Rust 单元测试和 macOS/Windows `cargo check`。
- 平台抽象的 contract tests。
- release asset 与 updater manifest 校验。
- release contract 的纯单测（平台缺失、资产错链、签名不一致、staging tag
  与 universal macOS 组合）。

真机冒烟矩阵：

- Apple Silicon：最低支持系统 + 当前系统。
- Intel：至少一台真机或可信的 CI/测试机。
- 单屏、外接屏、不同缩放比例。
- 启动、隐藏、显示、退出、登录自启和单实例。
- 睡眠/唤醒、锁屏/解锁、网络断开/恢复。
- 权限首次允许、拒绝以及在系统设置中撤销。
- 从 staging DMG 安装并完成一次真实自动更新。

## 7. 建议的提交/PR 拆分

1. `build(macOS): establish compile baseline and capabilities`
2. `feat(macOS): implement pet window and cursor interactions`
3. `feat(macOS): add idle, lifecycle, Finder and system integrations`
4. `feat(macOS): add media capability strategy and WKWebView search bridge`
5. `build(macOS): add signed universal bundle and release workflows`
6. `docs(macOS): publish support matrix and testing runbook`

每个 PR 都必须同时跑 Windows 回归；不得把全部平台改造积压到一个无法独立验证的大提交中。

## 8. 主要风险与缓解措施

| 风险 | 影响 | 缓解措施 |
| --- | --- | --- |
| macOS 缺少与 SMTC 对等的公开跨应用媒体 API | 音乐控制器无法功能对等 | 先 spike，按 capability 降级，不使用私有 API |
| 系统音频采集需要高权限或受系统版本限制 | 首次授权体验差，兼容范围缩小 | 音频功能与核心应用解耦，默认最少权限 |
| WKWebView 与 WebView2 行为差异 | 搜索正文回读、challenge 流程不稳定 | 建立平台 bridge 和真实引擎基准，保持超时降级 |
| 透明窗口和点击穿透存在系统差异 | 核心桌宠体验受损 | Phase 2 独立验收，多显示器真机测试 |
| macOS bundle identity 在签名后发生变化 | 改变应用身份，影响升级与系统授权连续性 | 已冻结 `io.github.yanhanruan.mutsumi`，仅由 macOS overlay 覆盖；signed contract 要求精确匹配 |
| 签名、notarization、updater 资产组合复杂 | 用户无法安装或升级 | staging 发布先行，发布脚本增加平台资产契约校验 |
| 平台抽象改动影响 Windows | 现有用户回归 | 保持命令/事件契约稳定，CI 双平台门禁 |

## 9. Review 清单

请重点确认：

- [x] 最低系统版本采用 macOS 13。
- [x] 首发同时支持 Apple Silicon 与 Intel，产出 universal 包。
- [x] ~~首个 macOS MVP 的媒体元数据、播放控制与系统音量明确不可用；音频活动仅为
      degraded，且不采用私有 `MediaRemote`。~~ 2026-11-17 维护者改为：媒体元数据与播放控制
      经 `MediaRemote`（随包 adapter）提供，失败时降级；系统音量/静音经公开 CoreAudio 提供。
- [x] 除 Tauri/Wry 透明窗口所需的限定例外，以及上一条的 `MediaRemote` 外，系统集成只使用
      公开 Apple API。
- [x] Dock 图标常驻，同时保留菜单栏图标。
- [ ] 是否按 Phase 1 → 2 → 3 → 4 → 5 → 6 的顺序实施。
- [x] 首版通过 GitHub Releases 分发签名/notarized DMG，不进入 Mac App Store。
- [x] 长期 macOS bundle identifier 已冻结为 `io.github.yanhanruan.mutsumi`，
      signed bundle contract 必须校验精确值。

## 10. 建议的首个实施切片

review 通过后，第一批只做以下内容：

1. 安装并记录 macOS 构建工具链。
2. 建立 capability 数据结构。
3. 将 `audio` / `media` 拆为公共接口、Windows 实现和 macOS unavailable stub。
4. 修复 WebView2 类型导致的 macOS 编译问题，但暂不实现完整 WKWebView 深挖。
5. 让应用在 macOS 上完成 `cargo check`、启动和基础窗口冒烟。

该切片不触碰媒体原生实现和正式发布配置，目标是尽快获得一个可持续迭代、不会破坏 Windows 的 macOS 基线。
