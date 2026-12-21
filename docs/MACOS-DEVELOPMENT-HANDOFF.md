# Mutsumi macOS 开发交接与续作指南

> 更新时间：2026-09-07
>
> 工作分支：`feat/macos-adaptation`
>
> 主分支基线：`main` / `d3b52a9`
>
> 当前已推送实现锚点：`fcaac03 fix(macOS): notarize and staple outer release DMGs`

2026-09-03：外层 DMG 公证修复已 push；发布纯契约 99/99 本机通过。下方
`6adc5ed`、88 项契约及远程 CI 记录保留为历史证据。当前新增的跨平台本地 updater
工具切片已通过用户人工 review 并获准提交；操作说明见 `TESTING-UPDATES.md` 的
macOS local protocol runbook。本地 HTTP 测试 7/7 通过，真实客户端升级仍待验收。

2026-09-07：上述 runbook 已完成部分本机人工验收：arm64 原生与 x86_64 Rosetta
均验证了缺失平台、签名错误、下载中断时旧版不变，以及跨平台缺失条目检查。
成功升级的 `ok` 场景仅有 arm64 记录：9.9.8 → 9.9.9，重启后 About 显示 9.9.9；
x86_64 Rosetta 的成功升级尚未记录为通过。结果见 `TESTING-UPDATES.md` 的 macOS
local results。本地工具三处问题已修复，本地 HTTP 测试 10/10。仍是 ad-hoc 本地
证据；signed staging 与 Layer 4 真实升级仍待验收。

这份文档用于在另一台 Mac 上恢复开发上下文。产品与技术决策仍以
[`MACOS-ADAPTATION-PLAN.md`](MACOS-ADAPTATION-PLAN.md) 为准，发布边界以
[`RELEASING.md`](RELEASING.md) 为准；最新本机证据见
[`MACOS-DESKTOP-TEST-RECORD.md`](MACOS-DESKTOP-TEST-RECORD.md)，本文只负责
“如何接上当前进度”。

## 1. 十分钟恢复工作区

新克隆：

```bash
# 已配置 GitHub SSH key：
git clone git@github.com:yanhanruan/Mutsumi.git

# 或使用 HTTPS：
# git clone https://github.com/yanhanruan/Mutsumi.git

cd Mutsumi
git fetch origin
git switch --track origin/feat/macos-adaptation
```

已有本地仓库时，先确认自己的修改，不要用 reset 覆盖未提交内容：

```bash
git status
git fetch origin
git switch feat/macos-adaptation
git pull --ff-only
```

确认分支和功能锚点：

```bash
git status --short --branch
git log --oneline --decorate -5
git log --oneline main..HEAD
```

## 2. 开发环境

CI 使用 Node.js 22 和 Rust stable。个人 Mac 还需要 Xcode Command Line
Tools、npm、Tauri 的两个 macOS Rust target；Apple Silicon 上测试 Intel slice
时还需要 Rosetta 2。

```bash
xcode-select -p
node --version
npm --version
rustc --version
cargo --version

rustup toolchain install stable
rustup override set stable
rustup target add --toolchain stable aarch64-apple-darwin x86_64-apple-darwin
rustc --version
npm ci
```

`rustup override set stable` 只作用于当前仓库目录，用于确保这里的 Cargo/Tauri
命令与 CI 一样使用 stable；它不会改变其他 Rust 项目的目录 override。

快速验证环境：

```bash
cargo check --manifest-path src-tauri/Cargo.toml
npm run build
npm run tauri dev
```

注意：通过 Settings 保存的 Qwen API Key 位于每台机器自己的系统 Keychain，
个人电脑首次使用时需要重新填写。开发和 live tests 还可能使用被 `.gitignore`
排除的 `src-tauri/.env`，例如 `DASHSCOPE_API_KEY`、Fish Audio token 和
reCAPTCHA；它同样不会随 Git 同步。如确有需要，应通过安全渠道在新机器重建，
不要提交或粘贴私钥、API Key、Developer ID 证书和 notarization 凭据到仓库。

## 3. 当前已经完成的范围

当前已完成范围（实现锚点 `6adc5ed`）：

- Phase 1：macOS 编译/启动基线、capability 模型和不可用能力的显式降级。
- Phase 2：透明桌宠窗口、全局光标、点击穿透、原子窗口几何、Dock 常驻契约，
  以及 Finder 首启、LaunchServices 单实例激活/退出 smoke。
- Phase 3：Finder 显示、macOS 快捷键、自启动和 Keychain 后端、公开 API
  空闲检测、GPU/磁盘详情与默认网络类型。
- Phase 4：CoreAudio 音频活动降级方案和 WKWebView 正文深挖；不引入
  `MediaRemote` 等私有媒体 API。
- Phase 5：About capability 展示、三语平台差异文案，以及设置/关于/更新窗口
  的 macOS 自绘标题栏。
- Phase 6A–6D：Windows、Apple Silicon 与原生 Intel 桌面 CI、universal
  unsigned/signed bundle contract、updater/release asset contract、无远端变更的
  credential readiness，以及已接线但尚无真实凭据正例的 signed/notarized
  staging 与 production workflow。

最近一次完整 app/DMG 本机基线（`4ed1d0d`）：

- Rust：347 passed / 36 ignored。
- 前端：25 files / 387 passed。
- 发布、bundle 与生命周期纯契约：57/57 passed。
- universal app 同时包含 `arm64` 和 `x86_64`，最低系统版本为 macOS 13.0。
- unsigned DMG 已在正常交互式用户会话中生成并通过 `hdiutil verify`；受控文件
  沙箱仍不能代表完整的 `hdiutil`/Finder DMG 环境。
- Dock 生命周期 smoke 在 Apple Silicon 原生 arm64 和 Rosetta x86_64 下通过。
- Dock 常驻、透明窗口、菜单栏入口、隐藏恢复、设置/关于恢复优先级和标准第二实例
  激活已通过人工验收；延迟重聚焦会在检测到用户焦点相关输入或陈旧任务时取消。
  当前执行进程没有发布合成输入的辅助功能权限；产品已将修复后的物理切走端到端
  确认保留为正式发布前 pending，不阻塞当前适配开发。

2026-08-25 已在 `4ed1d0d` 重新执行本机可复现的 CI 主体与 unsigned bundle
contract，以上 Vue、纯契约、前端构建、Rust 和 universal app/DMG 结果保持通过。
当前 identifier 切片又通过前端 387/387、Rust 348 passed / 36 ignored 与纯契约
59/59，并用 app-only universal 构建确认新 identifier、macOS 13.0 和双架构；
随后 Draft PR `desktop-ci` 已在 clean runner 重建 app/DMG 并通过完整 unsigned
bundle contract。

Draft PR [#18](https://github.com/yanhanruan/Mutsumi/pull/18) 已创建。signed
workflow 接线基线 `b027006` 的
[`desktop-ci` run 32828050890](https://github.com/yanhanruan/Mutsumi/actions/runs/32828050890)
在 GitHub-hosted runner 上完整通过：Windows regression 2 分 28 秒，macOS
unsigned universal bundle 8 分 32 秒。后者明确验证新 identifier、macOS 13.0、
双架构和 DMG 完整性，上传七天 artifact `9555918530`；两个 job annotations 均为空。

当前功能锚点 `6adc5ed` 的
[`desktop-ci` run 33239271856](https://github.com/yanhanruan/Mutsumi/actions/runs/33239271856)
随后以三个 job 全部通过：Windows regression 4 分 25 秒、Apple Silicon
unsigned universal bundle 10 分 07 秒、原生 Intel 14 分 03 秒。两个 macOS job
分别在原生 arm64 与 x86_64 host 上完成 Rust/build，并实际通过 Finder Apple
Event 首启、精确 bundle/架构、singleton、前台激活和 Quit 清理；Apple Silicon
job 还在上传七天 unsigned artifact 前通过 app/DMG contract。该自动化验证 Finder
“打开应用”的系统语义，不宣称执行了人的鼠标双击或完成全部肉眼 UI 矩阵。

当前分支已在本机通过 workflow YAML、release/readiness shell 语法、前端
390/390、production build 与纯契约 88/88；两个 signed workflow 会先做
缺失/基础格式 secret preflight，再进入 Windows → macOS → final release jobs。
final job 会先验证 release ID/tag/channel，再把 `tauri-action@v1` API asset ID
绑定到同一 release 后重写为受控 tag 的公开下载 URL；staging reset 失败不再
被吞掉，最终 tag 还必须指向 workflow source SHA，且两个平台在 signed workflow
内均运行 Rust tests。远程 `desktop-ci` 只执行这些静态契约和 unsigned 构建，
没有读取 Apple/release secrets 或触发 signed workflow。这些结果只证明接线和
fail-closed 结构，不代表证书密码、Developer ID 身份或真实 notarization 服务通过。
`release-credential-readiness` 只读工作流会在 secrets 配齐后自动证明 updater
私钥匹配、Developer ID 临时签名和 notary 认证；当前仓库仍只有
`TAURI_SIGNING_PRIVATE_KEY` 这一项名称可见（2026-08-31 只读复核），因此没有
触发它，也没有伪造正例。

Rosetta 结果仍只代表转译；独立 `macos-15-intel` job 已补上原生 x86_64 host、
Rust、app build 与生命周期证据。外部 Intel 设备上的肉眼 UI 观察可作为发布前
补充，但不再是证明核心 x86_64 代码能够构建和启动的唯一门禁。

## 4. 日常验证命令

普通提交至少运行与改动相关的测试；跨模块或准备 PR 时运行完整集合：

```bash
npm test
npm run test:release-contract
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
cargo check --manifest-path src-tauri/Cargo.toml
```

构建与 CI 一致的 ad-hoc 签名 universal app/DMG（2026-11-19 起 CI 不再用
`--no-sign`，因为它会连 ad-hoc 签名一起跳过；改用 `tauri.ci.conf.json` 关掉更新
产物。本机打 DMG 要设 `CI=true`，否则 Finder 排版脚本可能超时）：

```bash
CI=true npx tauri build \
  --target universal-apple-darwin \
  --bundles app,dmg \
  --ci \
  --config src-tauri/tauri.ci.conf.json

node scripts/verify-macos-bundle.mjs \
  --bundle-dir src-tauri/target/universal-apple-darwin/release/bundle \
  --mode adhoc \
  --expected-identifier io.github.yanhanruan.mutsumi \
  --expected-minimum-system-version 13.0
```

若本机 DMG 工具链失败，可先用 `--bundles app` 验证应用本体，但这不能代替
CI 中的 DMG 生成和 `hdiutil verify`。

生命周期 smoke 会主动切换前台应用。运行前先正常退出所有 Mutsumi 实例，执行
期间不要点击其他窗口或切换 Space；脚本检测到同 bundle identifier 或相同
executable 的已有实例时会拒绝继续：

```bash
npm run test:macos-lifecycle-smoke -- \
  --app src-tauri/target/universal-apple-darwin/release/bundle/macos/mutsumi.app \
  --arch arm64 \
  --initial-launch finder

# 仅限已安装 Rosetta 的 Apple Silicon，或对应 Intel 环境；脚本会在启动前
# 直接探测并拒绝当前系统不能执行的目标 slice：
npm run test:macos-lifecycle-smoke -- \
  --app src-tauri/target/universal-apple-darwin/release/bundle/macos/mutsumi.app \
  --arch x86_64
```

Keychain 与 LaunchAgent live tests 会短暂写入隔离的测试条目，默认 ignored，
需要明确选择后才运行：

```bash
cargo test --manifest-path src-tauri/Cargo.toml \
  macos_system_integration_tests::keychain_backend_round_trip \
  -- --ignored --nocapture

cargo test --manifest-path src-tauri/Cargo.toml \
  macos_system_integration_tests::launch_agent_backend_round_trip \
  -- --ignored --nocapture
```

## 5. 接下来最值得继续的工作

Draft PR 与三宿主远程 CI 已完成。后续优先级建议如下；人工/硬件项统一保留到
自动化开发结束后执行，pending 不代表发布通过：

1. 继续记录可用设备上的真实桌面矩阵；缺少显示器、权限状态或外设时保留 pending，
   不让非阻塞人工项中断可自动完成的开发，但仍不得据此宣称发布门禁通过。
2. signed/notarized staging 与 production workflow 已接线；2026-08-31 的仓库
   secret 名称审计只看到 `TAURI_SIGNING_PRIVATE_KEY`。配置缺失的 Developer ID /
   App Store Connect secrets 后，先运行只读 `release-credential-readiness`；它会
   自动核实 updater 私钥匹配、Developer ID 和 notary 认证。就绪检查绿色后再运行
   rolling staging，并用刚签出的产物完成 Gatekeeper、安装和跨版本更新人工验收。
   没有凭据时不得伪造 signed 正例，也不得触发 production tag。

单纯 push `feat/macos-adaptation` 不会通过 workflow 的 `push` 入口触发
`desktop-ci`，因为该入口只监听 `main`；当前 Draft PR #18 会让后续相关路径变更
通过 `pull_request` 事件继续运行 Windows、Apple Silicon macOS 和 Intel macOS
三个 job。

## 6. 尚未完成的真机矩阵

- [ ] 使用真实可用更新载荷观察更新窗口是否成为 macOS key window；最高优先级
      决策、三语言载荷渲染、版本/说明和不重复联网已由自动化覆盖。
- [ ] 正式发布前启动第二实例，在约 1 秒重试窗口内用物理鼠标或键盘切到其他应用，
      确认 Mutsumi 不会抢回焦点并记录结果。
- [ ] 单屏、双屏、负坐标、不同缩放比例及主副屏切换。
- [ ] 外接显示器插拔后的窗口位置、点击穿透和动画恢复。
- [ ] 睡眠/唤醒、锁屏/解锁、网络断开/恢复。
- [ ] 实际登录启动，而不只是 LaunchAgent plist 往返测试。
- [ ] Keychain 首次允许、拒绝、锁定以及重新授权时的可见错误状态。
- [ ] CoreAudio 在扬声器、耳机、蓝牙设备切换和暂时无输出设备时的行为。
- [ ] staging DMG 安装及真实跨版本自动更新；必须等签名发布链就绪。

## 7. 已知边界，不要误判为已完成

- macOS 产物目前是未签名 CI baseline，不可对用户分发。
- `release.yml` 和 `staging-release.yml` 已包含 secret preflight 以及
  Windows → macOS → final gate，但尚未使用真实 Apple 凭据执行；preflight 和
  静态契约通过都不等于签名/notarization 通过。
- `release-credential-readiness` 不修改 Release/tag/notarization 状态，但仍未用
  真实凭据运行；即使将来绿色，也只证明凭据可用，不代替 staging 产物门禁。
- 长期 macOS identifier 已冻结为 `io.github.yanhanruan.mutsumi`，仅写在
  macOS overlay；根配置的 `com.mutsumi.app` 保留给 Windows，避免迁移现有
  app-data 与凭据命名空间。后续不得再把二者误当成同一个跨平台 identifier。
- signed bundle contract 已接到两个 workflow，但没有真实 Developer ID/notarized
  正例；首次 credentialed staging 必须用刚签出的 Mutsumi 产物跑完整 gate。
- `macos-private-api` 例外只允许 Tauri/Wry 的透明 WKWebView，且只面向
  官网/GitHub 直分发；不得扩大到 `MediaRemote` 等私有系统能力。
- 当前 singleton refocus 在回调后约 1 秒有界重试。原生与 Rosetta smoke 已通过；
  公开 CoreGraphics 输入采样和 Mach 连续时钟已覆盖主动切走与睡眠后陈旧任务，
  纯决策测试已通过，最终 OS 级物理输入端到端确认保留到正式发布前。
- 仓库现有 Rust 格式并非全量 `cargo fmt --check` clean；不要为了一个功能提交
  机械格式化无关历史文件。只保持本次 diff 聚焦并运行 `git diff --check`。

## 8. Codex 协作与提交规则

项目 canonical 规则的唯一来源是 [`rules/AGENTS.md`](rules/AGENTS.md)。它要求：

- 每次 commit 前必须新建 5.6-sol/high reviewer，对完整 staged diff 按 PRD 做只读审查。
- 主 agent 要独立核实报告，修复确定问题；任何审查后改动都必须重新 review。
- 用户已在 2026-08-25 授权持续开发期间自主提交：reviewer 通过后可直接 commit，
  不再逐次请求确认；用户随后明确授权维护当前分支 push 与 Draft PR #18。该授权
  不包含 merge、转为 Ready for review、发布、签名或其他远程状态变更。

本次 macOS 分支另有一项明确的交接约定：按模块暂存和提交，不能夹带无关
文件；达到一次 commit 的标准时进入上述 review/commit 流程并自主继续。

当前工作电脑根目录的 `AGENTS.md` 是未跟踪的本地导入文件，不会随 Git 分支同步。
若个人电脑上的 Codex 没有自动加载项目规则，可在仓库根目录创建本地
`AGENTS.md`，内容保持为：

```md
# Codex rules for this project

@docs/rules/AGENTS.md
```

该本地导入文件不要顺手混入功能 commit；是否长期跟踪它应单独决定。

## 9. 结束一次开发前

```bash
git status --short
git diff --check
git log --oneline --decorate -5
git push origin feat/macos-adaptation
```

确认远程包含最新 commit 后，另一台电脑只需 `git fetch`、切换同一分支并
`git pull --ff-only`。如果有未提交工作，应先提交到独立 WIP 分支或生成 patch，
不要依赖构建目录、Keychain、环境变量或未跟踪文件自动同步。
