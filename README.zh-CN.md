# OpenKart

[English](README.md) | **简体中文**

OpenKart 是用 Rust 编写的开源跨平台卡丁车竞速引擎和命令行工具。它支持驾驶物理模拟、赛道与车辆资源读取、比赛运行和回放，也提供无头模拟和外部程序接口。

桌面运行器和命令行工具使用同一个可执行文件。macOS 使用 Metal 渲染，Windows 使用 Direct3D 12（DX12）或 Vulkan，Linux 使用 Vulkan。

仓库不附带比赛资源包。运行比赛时，请用 `--client` 指定你有权使用的本地 `Data` 目录。

**联机时请房主、车手和观战者一起升级。** [物理规则版本 7](docs/engine/multiplayer.zh-CN.md) 将个人纪录和带规则标识的影子分目录保存，旧成绩仍保留。回放旧版直连录像或恢复旧版结算日志时，请使用与文件匹配的旧版本。

从 v4.0 升级时，可先看 [v5.0 Alpha 迁移说明和平台验证情况](docs/archive/v5-alpha.md#从-v40-升级到-v50-alpha)。

## 快速开始

用一条命令安装或升级命令行工具：

```sh
curl -fsSL https://raw.githubusercontent.com/suspace-lab/openkart/main/install.sh | sh
```

```powershell
irm https://raw.githubusercontent.com/suspace-lab/openkart/main/install.ps1 | iex
```

安装后运行 `openkart play`。第一次按提示输入 `Data` 目录，预检成功后可选择是否保存。已配置时直接选自由比赛、课程、剧情、局域网或进度。菜单会显示正在执行的查询命令。详见[终端操作说明](docs/player-journeys.zh-CN.md)。

安装后用 `openkart update` 更新到 GitHub 最新稳定版，同时刷新已安装的 OpenKart 技能。用 `openkart update --check` 只查版本。旧版若没有这个命令，重跑上面的安装命令即可升级。

可设置 `OPENKART_VERSION`、`OPENKART_INSTALL_DIR`，
也可在 `install.sh` 中使用 `--version <tag>`、`--install-dir <dir>`，或在
`install.ps1` 中使用 `-Version <tag>`、`-InstallDir <dir>` 来指定版本和目录。
保存资源目录后，后续命令可省略 `--client`。

装好 Git 和 Cargo 后，可用 `curl -fsSL https://raw.githubusercontent.com/suspace-lab/openkart/main/install.sh | sh -s -- --from-source` 或 `.\install.ps1 -FromSource` 编译安装最新的 `main`。

先把路径换成直接含有 `aaa.pk` 的 Data 目录。第一条命令只检查能否准备比赛，不写配置。成功后再保存路径。

```sh
openkart run --dry-run --one-shot --client "/path/to/Data"

# 第一次设置时，将资源包路径保存到 ~/.openkart/config.yaml
openkart config init --client "/path/to/Data"

# 列出资源包里的可用资源
openkart list tracks
openkart list karts
openkart list characters

# 使用列表中的 ID 或本地化显示名称
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER
```

已有配置选错了目录，可以用 `openkart config set --client "/path/to/Data"` 修正，无需删除原来的配置。可先加 `--dry-run` 查看变化。

用 `openkart list tracks --search 森林` 可以查找 ID 或名称里含“森林”的赛道。资源包有中文名称时，也可以直接运行 `openkart run --track 森林`，在终端确认匹配结果。精确 ID 无需确认。多项匹配和 `--bypass-param-confirm` 的用法见[用关键词选择资源](tutorial/getting-started.zh-CN.md#用关键词选择资源)。

直接运行 `openkart run` 会使用配置文件里的默认值。某一类资源未设置默认值时，会选用该类中第一个可用的资源。以下命令以固定的油门输入进行确定性的无窗口模拟，并输出 JSON 摘要。

```sh
openkart run --headless --ticks 300
```

桌面计时赛可加 `--local-player`，在原场景加入第二名本地车手。窗口左右两侧分别跟随一号车和二号车，各自显示驾驶仪表。第二名车手用数字小键盘 8/5/4/6 加速、刹车、左转和右转，7 漂移，9 加速器，1 瞬间加速，3 换位，0 复位。本地多人比赛无需联网，真人车手之间有碰撞，不更新单人个人纪录或最佳幽灵。只要还有车手在比赛，按 Esc 就会暂停双方，再按一次继续。可在暂停菜单选择重试或退出。两车完赛后，在结算画面按 Enter 重试或 Esc 退出。

直连比赛限可信局域网。房主运行 `openkart play`，按 `4` → `1`，确认局域网地址并选赛道，把 `OK1-` 开头的房间码私发给朋友。朋友按 `4` → `3`，粘贴房间码回车。赛道、规则和证书校验自动处理。房主需允许同一端口的 TCP 和 UDP 通信。`127.0.0.1` 仅限同机。使用文件邀请时请核对指纹，道具房各端还需传入相同的 `--rules 文件路径`。

联机驾驶和观战用同一个游戏窗口，加上 `--connect`、`--invite` 和 `--pin`。新版打包流程会把开房程序 `direct-server` 放在 `openkart` 旁边。旧版缺少该程序或需要自动驾驶工具 `direct-client` 时，按[直连比赛指南](crates/direct/README.zh-CN.md)从同一版本源码构建。

桌面端默认开启垂直同步。可用 `openkart run --vsync off` 请求关闭，画面可能撕裂。
终端会显示实际选择的呈现模式和回退情况。省略参数或传入 `--vsync on` 即可恢复默认。

用 `openkart run --fps-limit 120` 将原生窗口限制在 120 FPS 以内。省略上限或传入 `--fps-limit unlimited` 即可取消软件限帧。开启垂直同步时，只有指定的帧率上限高于检测到的屏幕刷新率（四舍五入到整数 Hz），终端才会在启动时提示。

**想在 60 Hz 屏幕上降低操作延迟**，可以试试 `openkart run --vsync off --fps-limit 120`。如果设备能稳定渲染 120 FPS，屏幕每次刷新时就有机会显示更新的画面，转向、漂移等操作可能更快得到反馈。屏幕刷新率仍是 60 Hz。相比不限帧，锁到 120 FPS 可以减少多余的 GPU 工作。如果画面撕裂影响体验，可切回 `--vsync on`。

## 驾驶时代

平时只需选速度档。默认的 `auto` 让标准、无限和扩展档使用当前包原装参数，S1–S3 保留各车系的巅峰手感，经典档使用初始操控。详见[速度档映射、成绩与高级对照选项](docs/gameplay/driving-eras.zh-CN.md)。

## 驾照、驾校和故事

运行 `openkart lesson` 查看当前资源包的课程和通过记录。用 `openkart lesson play` 在终端输入左侧序号或完整课程 ID，输入 `q` 退出。也可直接用命令启动。P872 的 L3 计时考试用 `openkart lesson exam-25`，P3563 的第一课用 `openkart lesson school-1`。加 `--check` 只做准备检查。速度档 `--speed l3` 只影响行驶参数。

`openkart run --story play` 在选关时标明多人条件。输入 `b` 返回选章，`q` 退出。下次用 `openkart run --story resume` 从上次关卡起点重玩。详见[剧情存档与续玩](docs/player-journeys.zh-CN.md#剧情选关与续玩)。

## 运行功能

- 查看[剧情关卡与启动条件](docs/gameplay/story.md)。
- 桌面模式通过系统音频输出播放本地资源包中的赛道背景音乐（BGM）和比赛音效。
- 将 `video.antialiasing` 设为 `smaa` 可启用分三步渲染的 SMAA 抗锯齿，设为 `fxaa` 可启用 FXAA。
- 用 `--ghost PATH.ksv` 播放幽灵回放。桌面模式下，`--ghost best` 会加载对应的本地最佳记录，并把录制时限内更快的完赛回放保存到 `~/.openkart/ghosts/`。
- 引擎支持多代本地资源包，以只读方式打开 `aaa.pk` 及其归档文件，在运行时查找资源 ID，有本地化名称时就显示名称。

## 启动器接入

填充速度档位、比赛模式和时代选项时，先查询实际资源包。将路径和区服换成本机值。

```sh
openkart api catalog pack --client "/path/to/Data" --region cn --json
```

从 `speeds` 读取可选档位，`defaultSpeed` 是资源包默认值。查找车辆、渲染 PNG、
接入实时展厅和检查比赛配置，见[启动器接入指南](docs/integration/public-api.zh-CN.md#启动器接入)。

## 文档

| 要做什么 | 从这里开始 |
| --- | --- |
| 跑第一场比赛 | [入门指南](tutorial/getting-started.zh-CN.md) |
| 调画面、按键或默认设置 | [配置与按键](tutorial/configuration.zh-CN.md) |
| 保存车手和改装 | [玩家配置](tutorial/player-profiles.zh-CN.md) |
| 查某条命令的参数 | [自动生成的命令参考](docs/cli/commands.md)，或运行 `openkart run --help` |
| 理解比赛结果和存档规则 | [CLI 行为说明](docs/cli/reference.md) |
| 让 Agent 操作 | [安装 Skill](docs/cli/reference.md#agent-skill)，用 `openkart skills get --topic index` 查主题 |

[浏览完整文档](docs/README.zh-CN.md) · [公开接口](docs/integration/public-api.zh-CN.md) · [架构](docs/architecture.md) · [开发指南](docs/development.md) · [路线图](docs/roadmap.zh-CN.md)

## 安装

每个 `v*` 标签都会在 [GitHub Releases](https://github.com/suspace-lab/openkart/releases) 上发布原生 `openkart` 构建：

| 平台 | Rust target | 归档格式 |
| --- | --- | --- |
| macOS（Apple Silicon） | `aarch64-apple-darwin` | `.tar.gz` |
| macOS（Intel） | `x86_64-apple-darwin` | `.tar.gz` |
| Windows（x86_64） | `x86_64-pc-windows-msvc` | `.zip` |
| Linux（x86_64） | `x86_64-unknown-linux-gnu` | `.tar.gz` |

下载对应平台的归档以及 `SHA256SUMS.txt`，核对校验和后解压，将程序所在目录加入 `PATH`。要[开局域网房间](crates/direct/README.zh-CN.md)，请把同版本的 `direct-server` 和 `openkart` 放在一起（Windows 下均带 `.exe`）。

在终端运行 `openkart skills install`，按编号选择一个或多个工具即可安装技能。仅在当前项目使用时，可在项目根目录加上 `--project`。WorkBuddy 用户请检查「已安装」列表，必要时上传并启用技能。

脚本中建议明确指定目标，例如 `openkart skills install --harness claude`。设置了 `CI` 或重定向标准流时，无参数命令仅写入 `~/.agents/skills`，默认配置的 Codex、Pi 和 DeepSeek Harness 可读取该目录。详见[安装目标与目录](docs/cli/reference.md#agent-skill)。

安装时会写入入口 `SKILL.md` 和 `references/` 下的分主题文档，复制或上传时请保留整个目录。无需安装也可以用 `openkart skills get --topic race` 只看比赛，或用 `openkart skills get` 查看完整指南。`openkart update` 检查用户目录和当前目录的技能，保留手工改动。自定义目录可追加 `--skills-dir DIR`。只想离线刷新技能时用 `openkart update --skills-only`。旧版单文件技能可先移到技能目录外备份，再重新安装并合并个人修改。

5.2.0 发布版仍需指定目录，例如在项目根目录运行 `openkart skills install .agents/skills`。

从源码构建需要 Rust 1.95 或更高版本：

```sh
cargo build --release --locked -p openkart-cli -p openkart-direct --bin openkart --bin direct-server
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
