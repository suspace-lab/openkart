# OpenKart

[English](README.md) | **简体中文**

OpenKart 是纯 Rust 实现的跨平台卡丁车竞速引擎和命令行工具。桌面运行器和命令行工具构建在同一个原生可执行文件中。macOS 使用 Metal 渲染，Windows 使用 Direct3D 12（DX12）或 Vulkan，Linux 使用 Vulkan。

本仓库只包含引擎源代码、合成测试数据和文档。运行比赛时，用 `--client` 指定一个你有权使用的现有本地 `Data` 目录。

## 快速开始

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

## 驾驶时代

`openkart run --era modern` 使用当前包的原装车身参数和速度基准，搭配现代操控与扩展镜头。默认的 `peak` 沿用按车系选择巅峰时代的规则和已有个人纪录。显式指定的每个时代单独保存纪录和幽灵，分享码也会保留时代。可用 `openkart profile check --era classic` 预检。

| 时代 | 操控与镜头 | 原装参数来源 |
| --- | --- | --- |
| `origin` | 初始按键规则、标准镜头 | 经典包中匹配的新手及 L3–L1 历史参数 |
| `classic` | 松开反向键后恢复按住的方向、标准镜头 | 匹配的 S1–S3 历史参数 |
| `evolution` | 变形施力跟随动画、宽视角镜头 | 当前包 |
| `evolution-plus` | 沿用 evolution 的操控和镜头 | 匹配的 S1–S3 历史参数 |
| `adaptive` | 后期操作规则、自适应镜头 | 匹配的 S1–S3 历史参数 |
| `modern` | 后期操作规则、扩展镜头 | 当前包 |

车型或速度档未命中历史参数时，沿用当前包的车身参数和速度基准。可用资源和速度档仍由当前包决定，双喷等功能仍需车辆支持。选择时代不会更换装备。

## 运行功能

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

- [架构说明](docs/architecture.md)：工作区 crate 分层与原生 wgpu 渲染管线。
- [本机比赛事件接口](docs/session.zh-CN.md)和[共享纹理预览](docs/preview.zh-CN.md)供启动器和仪表盘订阅。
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

从源码构建需要 Rust 1.89 或更高版本：

```sh
cargo build --release -p openkart-cli
```

发布二进制位于 `target/release/openkart`（Windows 上为
`target\release\openkart.exe`）。各平台的构建依赖和故障排查请参阅[入门指南](tutorial/getting-started.zh-CN.md)。

## 工作区

Rust 工作区包含 10 个 crate。

| Crate | 职责 |
| --- | --- |
| `openkart-archive` | 只读的 `aaa.pk` 资源包索引、挂载与压缩归档解码。 |
| `openkart-resources` | 原始资源解码、XML 与二进制 XML 解析、资源图、赛道准入和载具参数表。 |
| `openkart-native-ui` | 原生 UI 树、布局、文本、控件和绘制计算。 |
| `openkart-race-hud` | 比赛 HUD 的布局和状态，包括仪表、道具栏和小地图。 |
| `openkart-simulation` | 固定步长卡丁车动力学、赛道几何、摄像机、碰撞和模拟状态。 |
| `openkart-rules` | 比赛模式、道具、能力、幽灵回放、教学关卡和规则权威。 |
| `openkart-replay` | KSV 回放编解码、幽灵轨迹、时间线和采样。 |
| `openkart-renderer` | Bevy 与 wgpu 渲染图、赛道与角色烘焙、纹理常驻、蒙皮和原生帧捕获。 |
| `openkart-runtime` | 固定步长比赛会话、原生窗口与输入、确定性无头运行器和本地资源包发现。 |
| `openkart-cli` | `openkart` 二进制入口：配置管理、资源枚举、选择器解析和比赛执行。 |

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
