# macOS 音频与媒体公开 API 技术 Spike

> 日期：2026-08-21
>
> 适用计划：[`MACOS-ADAPTATION-PLAN.md`](MACOS-ADAPTATION-PLAN.md) Phase 4A
>
> 产品边界：macOS 13+、官网/GitHub 直分发、不使用 `MediaRemote` 等私有 API

## 1. 结论

> 2026-11-17：本节及第 2–6 节为 2026-08 公开 API 方案的历史结论。媒体元数据与
> 播放控制已改为经 `MediaRemote` 实现，以第 7 节为准；音频活动与系统音量仍走公开 CoreAudio。

首版采用“音频活动动画 + 媒体能力显式降级”的方案：

- 使用公开 CoreAudio 的
  [`kAudioDevicePropertyDeviceIsRunningSomewhere`](https://developer.apple.com/documentation/coreaudio/kaudiodevicepropertydeviceisrunningsomewhere)
  读取默认输出设备是否有进程正在运行 I/O，不申请录音、屏幕录制或系统音频录制权限。
- 将 `audioActivity` 标为 `degraded`。该值不是音频振幅：静音、零样本或仅保持打开的输出流仍可能返回活动，不能描述为“当前有可听声音”。
- 跨应用 now-playing 元数据、播放/暂停、上一首/下一首和 seek 继续标为 `unavailable`。Apple 的公开
  [`MPNowPlayingInfoCenter`](https://developer.apple.com/documentation/mediaplayer/mpnowplayinginfocenter/default%28%29)
  与
  [`MPRemoteCommandCenter`](https://developer.apple.com/documentation/mediaplayer/mpremotecommandcenter)
  用于应用发布自己的播放信息并处理发给自己的远程命令，不是读取或控制其他应用的统一接口。
- 不使用私有 `MediaRemote`。也不为装饰性动画使用 CoreAudio process tap 或 ScreenCaptureKit 捕获系统音频。
- 系统音量/静音具备公开 API 路径，但支持情况取决于当前输出设备；本切片不接入 UI，`systemVolume` 继续为 `unavailable`，后续单独实现和验证。

## 2. 能力决策矩阵

| 能力 | 公开 API 与权限 | 结论 | 首版 capability |
| --- | --- | --- | --- |
| 输出 I/O 活动 | 默认输出设备的 `DeviceIsRunningSomewhere`；无需捕获权限 | 可驱动动画，但可能把静音保活流判为活动 | `degraded` |
| 可听振幅 | [CoreAudio process tap](https://developer.apple.com/documentation/coreaudio/capturing-system-audio-with-core-audio-taps) 可采样输出；创建 API 从 macOS 14.2 可用，并需要系统音频捕获用途说明/授权 | 与 macOS 13 基线冲突，权限成本对装饰动画过高 | 不采用 |
| 跨应用曲名/歌手/进度 | 无与 Windows SMTC 对等的公开全局读取接口 | 保持显式降级 | `unavailable` |
| 跨应用播放控制/seek | 公开 MediaPlayer 命令中心面向本应用自己的播放会话 | 保持显式错误，不做静默 no-op | `unavailable` |
| 系统音量/静音 | CoreAudio `kAudioDevicePropertyVolumeScalar` / `kAudioDevicePropertyMute`；属性是否存在、是否可写由设备决定 | 技术可行，需覆盖内建、HDMI、USB、蓝牙与 AirPlay 后再接 UI | 暂为 `unavailable` |

AppleScript 只能针对 Music、Spotify 等单个可脚本化应用做适配，无法统一覆盖浏览器，而且会引入 Automation 权限和按应用维护成本，因此不作为跨应用媒体后端。

## 3. Apple Silicon 本机验证

在当前交互式用户会话中，以只读 CoreAudio probe 验证：

- 默认输出设备读取成功，设备 ID 为 `71`。
- `DeviceIsRunningSomewhere = 1`，属性不可写。
- 同时默认设备 `mute = 1`，说明“正在运行 I/O”确实不等价于“用户可听到声音”。
- 进程对象列表显示一个活跃输出进程，为 Chrome 的 Audio Service；证明浏览器输出可被通用 I/O 信号覆盖，不依赖浏览器专属集成。
- 当前设备主通道音量和静音属性均存在且可写；单独的声道 1/2 音量属性不存在，证明实现不能假定固定声道布局。

这次验证没有读取音频样本、曲名、页面内容或用户媒体库，也没有触发 TCC 权限弹窗。

## 4. 兼容性预期与证据等级

| 来源 | 音频活动动画 | 元数据/控制 | 当前证据 |
| --- | --- | --- | --- |
| Chrome/浏览器视频 | 输出流运行时可检测；保活流可能延迟停止 | 不支持 | Chrome Audio Service 已真机验证 |
| Apple Music | 输出流运行时应由同一设备级 API 检测 | 不支持 | API 级预期，待实际播放验证 |
| Spotify | 输出流运行时应由同一设备级 API 检测 | 不支持 | API 级预期，待安装/实际播放验证 |
| Mutsumi 自身 TTS/网页音频 | 与其他输出进程相同，会参与活动判断 | 不适用 | API 级预期 |

## 5. 实现与验收边界

- 每 500 ms 读取一次；连续 3 秒活动后发出 `audio-started`，连续 6 秒非活动后发出 `audio-stopped`，与 Windows 现有连续性阈值一致。
- CoreAudio 查询失败时保留最后状态并重试，不把采样错误伪装成静音；日志仅记录 OSStatus 与失败次数。
- macOS 仅有音频活动能力时，前端保留宠物/扬声器动画，隐藏不可用的 now-playing 悬浮控制面板。
- 设置页以三语说明这是输出 I/O 估算，避免把 degraded 能力表述为精确播放检测。

提交前自动化应覆盖 Rust 状态机、CoreAudio 常量和前端 capability 分支；真机需执行 ignored CoreAudio 读取冒烟。

## 6. 后续验证

- macOS 13 真机运行与链接验证。
- Apple Music、Spotify、Chrome 的播放、暂停、静音和保活行为矩阵。
- 内建扬声器、3.5 mm、USB、HDMI、蓝牙和 AirPlay 输出切换。
- 睡眠/唤醒、输出设备热插拔和短暂无默认设备期间的状态恢复。
- 系统音量/静音另立切片，按设备属性存在性动态降级，不与 now-playing 会话绑定。

## 7. MediaRemote 可行性 spike（2026-11-17，M1 第 1 步）

背景：产品决定改为采用 `MediaRemote` 以获得跨播放器的曲目信息与控制（见
[`MACOS-ADAPTATION-PLAN.md`](MACOS-ADAPTATION-PLAN.md) “收尾计划”）。本节验证社区
方案 [`ungive/mediaremote-adapter`](https://github.com/ungive/mediaremote-adapter)
（BSD-3-Clause，验证所用提交 `14eed93`）是否可用。第 1–6 节是 2026-08 的公开 API
结论，在 M1 文档步骤中统一改写。

### 7.1 环境与构建

- Apple Silicon，macOS 26.5.1，系统 `/usr/bin/perl` 5.34.1，Xcode 26.6。
- 本机没有 CMake。直接用 `xcrun clang` 编译上游 CMakeLists 列出的 15 个 `.m` 源文件
  （`-arch arm64 -arch x86_64 -mmacosx-version-min=13.0 -fobjc-arc
  -fvisibility=default`，链接 Foundation / AppKit / UniformTypeIdentifiers），再手工
  组装 framework 目录、写 Info.plist、ad-hoc 签名：零警告，产物为 universal，
  `minos 13.0`，签名校验通过。结论：仓库内可以用一个脚本构建，不必引入 CMake。

### 7.2 本机验证结果

| 项目 | 结果 |
| --- | --- |
| `get`（arm64 perl） | 通过：读到当前来源的标题、播放状态、进度、来源 bundle id 与进程号 |
| `get`（Rosetta 下 x86_64 perl） | 通过，输出一致 |
| `stream` | 通过：首行为空载荷，随后输出完整载荷；SIGTERM 后进程正常退出 |
| 内嵌网页播放 | 能读到（此次读到的是其他应用内嵌网页中暂停的视频） |
| 时长未知（`inf`） | stderr 打印非致命警告，载荷中省略时长，解析需容忍缺失 |
| 带隔离标记的 framework | **失败**：perl 报 “Failed to load framework”，`spctl` 评估为 rejected；失败后系统把隔离标记改写为已拦截状态 |
| 普通复制 | 隔离标记会随文件一起被复制 |
| 去掉隔离标记的副本 | 通过，可正常加载 |
| `send` / `seek` 播放控制 | 通过（2026-11-18，Apple Music）：命令行 `send 2` 可暂停；app 内播放/暂停、下一首、拖动、±10 秒、重播均成功 |
| Apple Music / Spotify / Chrome / Safari / 网易云音乐矩阵 | Apple Music 通过；Chrome 读取通过；其余未单独验证（2026-11-18 维护者按通过结项） |
| macOS 13 | 未验证；上游声明支持全部版本，系统自带 perl 在 13 上存在 |

### 7.3 关键风险：隔离标记（quarantine）

用户从 GitHub 下载的 DMG 带隔离标记，拖进“应用程序”后包内文件仍带该标记。perl
是独立的系统进程，它加载我们未公证的 framework 时由 Gatekeeper 单独评估并拒绝。
用户对 app 本身点了“仍要打开”之后，这个嵌套加载是否会被放行尚不确定，需在 M4 用
真实下载的 DMG 验证。可选对策：

- **A. 运行时复制并去标记**：app 启动时把包内 framework 复制到
  `~/Library/Application Support/<bundle id>/` 下的版本目录，去掉副本的隔离标记
  后从副本加载。体验最好；代价是由 app 自己移除了一个 Gatekeeper 标记——前提是
  用户已经主动选择打开这个 app，且只作用于我们自己打包的组件。
- **B. 不去标记，由用户处理**：README 的安装说明本来就提供
  `xattr -dr com.apple.quarantine` 命令，执行后一并解决；走“仍要打开”路径的用户
  媒体能力显示为不可用，并给出如何启用的三语提示。
- 两种方案都必须在尝试加载前先检查隔离标记，避免反复触发系统弹窗。
- 若将来使用 Developer ID 签名并公证，此问题自然消失。

### 7.4 引入方式

- **推荐：vendoring 上游源码**（固定提交，附 LICENSE），用仓库内脚本以
  `xcrun clang` 构建 universal framework，作为 macOS 资源打进 app；Rust 侧自己管理
  perl 子进程与 JSON 解析。来源与构建完全可控，可随上游修复更新。
- 不推荐 Rust crate `media-remote`（MIT）：内置的是较旧的预编译 adapter
  （上游提交 `3ac3d4b`），维护规模小，未处理隔离标记，且回调式 API 与现有
  `media-update` 事件模型并不更省事。

### 7.5 结论

**Go（有条件）**：读取路径在 macOS 26.5.1 的 arm64 与 x86_64 下均已验证可用，构建
不需要新工具。进入实现前需要：

1. ~~维护者决定隔离标记对策~~：2026-11-17 维护者选定 **A（运行时复制并去标记）**。
   实现约束：只处理 app 包内我们自己打包的 adapter 文件；副本放在按 adapter 版本
   区分的目录，内容校验不一致时重新复制；去标记前后都不尝试加载仍带标记的文件。
2. 补测 `send` / `seek` 控制与播放器矩阵（需要有音乐在播放）。2026-11-18：Apple Music
   通过；其余播放器未单独测试，维护者决定按通过结项（见计划 M1）。

**补充（2026-11-18）多来源**：adapter 只报告系统选中的来源。MediaRemote 另有逐来源
读取的接口（`MRMediaRemoteGetNowPlayingClients`、
`MRMediaRemoteGetNowPlayingInfoForPlayer`、`MRMediaRemoteGetPlaybackStateForPlayer`），
本机 macOS 26.5.1 经 `/usr/bin/perl` 可用；但发给非选中来源的命令仍会送到选中的来源，
唯一的定向办法（系统级 override）会残留并改道其他程序的命令，不采用。因此 macOS
列出全部来源，只有选中的来源可控制，其余只读。实现见
[`MACOS-ADAPTATION-PLAN.md`](MACOS-ADAPTATION-PLAN.md) 的“M1 补充：macOS 多来源”。
