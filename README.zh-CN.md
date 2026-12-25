# OpenKart

[English](README.md) | **简体中文**

OpenKart 是用 Rust 编写的开源跨平台卡丁车竞速引擎和命令行工具。它支持驾驶物理模拟、赛道与车辆资源读取、比赛运行和回放，也提供无头模拟和外部程序接口。

桌面运行器和命令行工具使用同一个可执行文件。macOS 使用 Metal 渲染，Windows 使用 Direct3D 12（DX12）或 Vulkan，Linux 使用 Vulkan。

仓库不附带比赛资源包。运行比赛时，请用 `--client` 指定你有权使用的本地 `Data` 目录。

从 v4.0 升级时，可先看 [v5.0 Alpha 迁移说明和平台验证情况](docs/v5-alpha.md#从-v40-升级到-v50-alpha)。

## 快速开始

用一条命令安装或升级命令行工具：

```sh
curl -fsSL https://raw.githubusercontent.com/suspace-lab/openkart/main/install.sh | sh
```

```powershell
irm https://raw.githubusercontent.com/suspace-lab/openkart/main/install.ps1 | iex
```

重跑同一条命令即可升级；可设置 `OPENKART_VERSION`、`OPENKART_INSTALL_DIR`，
也可在 `install.sh` 中使用 `--version <tag>`、`--install-dir <dir>`，或在
`install.ps1` 中使用 `-Version <tag>`、`-InstallDir <dir>` 来指定版本和目录。
运行比赛时仍需用 `--client` 指向已有的本地 `Data` 目录。

安装可执行文件后，先保存本地资源包路径，再列出可用资源并选择赛道、卡丁车和角色。

```sh
# 将资源包路径保存到 ~/.openkart/config.yaml
openkart config init --client /path/to/Data

# 列出资源包里的可用资源
openkart list tracks
openkart list karts
openkart list characters

# 使用列表中的 ID 或本地化显示名称
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER
```

用 `openkart list tracks --search 森林` 可以查找 ID 或名称里含“森林”的赛道。资源包有中文名称时，也可以直接运行 `openkart run --track 森林`，在终端确认匹配结果。精确 ID 无需确认。多项匹配和 `--bypass-param-confirm` 的用法见[用关键词选择资源](tutorial/getting-started.zh-CN.md#用关键词选择资源)。

直接运行 `openkart run` 会使用配置文件里的默认值。某一类资源未设置默认值时，会选用该类中第一个可用的资源。以下命令以固定的油门输入进行确定性的无窗口模拟，并输出 JSON 摘要。

```sh
openkart run --headless --ticks 300
```

桌面计时赛可加 `--local-player`，在原场景加入第二名本地车手。窗口左右两侧分别跟随一号车和二号车，各自显示驾驶仪表。第二名车手用数字小键盘 8/5/4/6 加速、刹车、左转和右转，7 漂移，9 加速器，1 瞬间加速，3 换位，0 复位。本地多人比赛无需联网，真人车手之间有碰撞，不更新单人个人纪录或最佳幽灵。只要还有车手在比赛，按 Esc 就会暂停双方，再按一次继续。可在暂停菜单选择重试或退出。两车完赛后，在结算画面按 Enter 重试或 Esc 退出。

联机驾驶和观战用同一个游戏窗口，加上 `--connect`、`--invite` 和 `--pin`。发行包不含 `direct-server` 和 `direct-client`。开房或使用自动驾驶客户端时，请按[直连比赛指南](crates/direct/README.zh-CN.md)从源码构建这两个程序。

桌面端默认开启垂直同步。可用 `openkart run --vsync off` 请求关闭，画面可能撕裂。
终端会显示实际选择的呈现模式和回退情况。省略参数或传入 `--vsync on` 即可恢复默认。

## 驾驶时代

平时只需选速度档。默认的 `auto` 让标准、无限和扩展档使用当前包原装参数，S1–S3 保留各车系的巅峰手感，经典档使用初始操控。详见[速度档映射、成绩与高级对照选项](docs/driving-eras.zh-CN.md)。

## 运行功能

- 用 `openkart run --client /path/to/Data --story play` 在终端选章、选关，进入故事比赛。要复查关卡和资源，请看[故事模式设计与实测范围](docs/story-architecture.zh-CN.md)。
- 桌面模式通过系统音频输出播放本地资源包中的赛道背景音乐（BGM）和比赛音效。
- 将 `video.antialiasing` 设为 `smaa` 可启用分三步渲染的 SMAA 抗锯齿，设为 `fxaa` 可启用 FXAA。
- 用 `--ghost PATH.ksv` 播放幽灵回放。桌面模式下，`--ghost best` 会加载对应的本地最佳记录，并把录制时限内更快的完赛回放保存到 `~/.openkart/ghosts/`。
- 引擎支持多代本地资源包，以只读方式打开 `aaa.pk` 及其归档文件，在运行时查找资源 ID，有本地化名称时就显示名称。

## 文档

| 指南 | English | 简体中文 |
| --- | --- | --- |
| 入门指南 | [tutorial/getting-started.md](tutorial/getting-started.md) | [tutorial/getting-started.zh-CN.md](tutorial/getting-started.zh-CN.md) |
| 配置与按键 | [tutorial/configuration.md](tutorial/configuration.md) | [tutorial/configuration.zh-CN.md](tutorial/configuration.zh-CN.md) |

开发者与技术参考：

- [项目范围与开发计划](docs/roadmap.zh-CN.md)
- [接入方式与兼容性](docs/public-api.zh-CN.md)
- [架构说明](docs/architecture.md)：工作区 crate 分层与原生 wgpu 渲染管线。
- [本机比赛事件、控制与输入接口](docs/session.zh-CN.md)和[共享纹理预览](docs/preview.zh-CN.md)供启动器和仪表盘订阅。
- [RL 环境](docs/rl-env.md)：`openkart-rl` API、观测列、批处理语义与本地性能复测。
- [CLI 参考](docs/cli-reference.md)：子命令、参数、退出码与无头 JSON 输出。
- [玩家配置](tutorial/player-profiles.zh-CN.md) 统一管理角色、车辆、装备和改装，完赛后按 **C** 复制启动命令。
- [比赛装备](docs/race-equipment.md)：装备配置、外观、性能改装与资源包扫描。
- [P872 原厂参数输入](docs/p872-stock.md)：可选的本地原厂参数 JSON 格式。
- [赛道扫描](docs/track-sweep.md)：资源包赛道覆盖范围与复跑方式。
- [车辆扫描复核](docs/vehicle-sweep-gaps.md)：P3563/P872 诊断数量及基线说明。
- [参数接线检查](docs/PARAMETER_WIRING_GUARDS.md)：检查单人运行时车辆参数是否接入的三层门槛。
- [比赛进入](docs/normal-race-entry.md)、[HUD 与结算](docs/normal-race-hud.md)
  和[经典骑手头像](docs/classic-rider-hud.md)：桌面比赛显示与呈现细节。
- [开发指南](docs/development.md)：构建、测试、清洁度门禁以及三平台 CI 与发布流程。

## 安装

每个 `v*` 标签都会在 [GitHub Releases](https://github.com/suspace-lab/openkart/releases) 上发布原生 `openkart` 构建：

| 平台 | Rust target | 归档格式 |
| --- | --- | --- |
| macOS（Apple Silicon） | `aarch64-apple-darwin` | `.tar.gz` |
| macOS（Intel） | `x86_64-apple-darwin` | `.tar.gz` |
| Windows（x86_64） | `x86_64-pc-windows-msvc` | `.zip` |
| Linux（x86_64） | `x86_64-unknown-linux-gnu` | `.tar.gz` |

下载对应平台的归档以及 `SHA256SUMS.txt`，校验校验和，解压出 `openkart`（Windows 上是 `openkart.exe`），然后放入 `PATH`。

在终端运行 `openkart skills install`，按编号选择一个或多个工具即可安装技能。仅在当前项目使用时，可在项目根目录加上 `--project`。WorkBuddy 用户请检查「已安装」列表，必要时上传并启用技能。

脚本中建议明确指定目标，例如 `openkart skills install --harness claude`。设置了 `CI` 或重定向标准流时，无参数命令仅写入 `~/.agents/skills`，默认配置的 Codex、Pi 和 DeepSeek Harness 可读取该目录。详见[安装目标与目录](docs/cli-reference.md#agent-skill)。

安装时会写入入口 `SKILL.md` 和 `references/` 下的分主题文档，复制或上传时请保留整个目录。无需安装也可以用 `openkart skills get --topic race` 只看比赛，或用 `openkart skills get` 查看完整指南。升级程序不会覆盖已安装的文件。旧版单文件技能可先移到技能目录外备份，再重新安装并合并个人修改。

5.2.0 发布版仍需指定目录，例如在项目根目录运行 `openkart skills install .agents/skills`。

从源码构建需要 Rust 1.95 或更高版本：

```sh
cargo build --release -p openkart-cli
```

发布二进制位于 `target/release/openkart`（Windows 上为
`target\release\openkart.exe`）。各平台的构建依赖和故障排查请参阅[入门指南](tutorial/getting-started.zh-CN.md)。

## 工作区

各个 crate 的依赖关系见[架构说明](docs/architecture.md)。

| Crate | 职责 |
| --- | --- |
| `openkart-archive` | 只读的 `aaa.pk` 资源包索引、挂载与压缩归档解码。 |
| `openkart-content` | [内容格式 v1](docs/content-v1/README.zh-CN.md) 加载与静态比赛输入。 |
| `openkart-content-tools` | 离线打包与校验。 |
| `openkart-resources` | 原始资源解码、XML 与二进制 XML 解析、资源图、赛道准入和载具参数表。 |
| `openkart-native-ui` | 原生 UI 树、布局、文本、控件和绘制计算。 |
| `openkart-race-hud` | 比赛 HUD 的布局和状态，包括仪表、道具栏和小地图。 |
| `openkart-simulation` | 固定步长卡丁车动力学、赛道几何、摄像机、碰撞和模拟状态。 |
| `openkart-rules` | 比赛模式、道具、能力、幽灵回放、教学关卡和规则权威。 |
| `openkart-replay` | KSV 回放编解码、幽灵轨迹、时间线和采样。 |
| `openkart-race-core` | 帧校验、交付与 CPU 场景编译。 |
| `openkart-race-engine` | 比赛生命周期、模拟、动画和可选的 Bevy 渲染。 |
| `openkart-race-host` | 资源加载、比赛会话、训练、窗口、输入与音频。 |
| `openkart-direct` | QUIC 房间、邀请、客户端同步、赛果与独立重演。 |
| `openkart-renderer` | 渲染接口和预览示例。 |
| `openkart-runtime` | 桌面和无头会话的兼容接口。 |
| `openkart-cli` | `openkart` 二进制入口：配置管理、资源枚举、选择器解析和比赛执行。 |
| `openkart-rl` | 用于训练的无头环境、批量推进与快照。 |
| `openkart-rl-ffi` | 训练环境的 C 接口及 Python 绑定。 |

更详细的分层与渲染管线说明见 [docs/architecture.md](docs/architecture.md)。

## 开发检查

工作区测试使用合成测试数据。

```sh
cargo test --workspace
python3 tools/audit-cleanliness.py --strict
```

CI 会在 Ubuntu、macOS 和 Windows 上运行 `cargo test --workspace`，并在 Ubuntu 上运行清洁度扫描。推送 `v*` 标签会构建并发布各平台原生归档和 SHA-256 校验和。完整流程见 [docs/development.md](docs/development.md)。

## 许可证

采用 `MIT OR Apache-2.0` 双许可证，任选其一：[MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)。Copyright (c) 2026 OpenKart contributors。
