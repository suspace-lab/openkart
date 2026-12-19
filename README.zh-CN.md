# OpenKart

[English](README.md) | **简体中文**

OpenKart 是纯 Rust 实现的跨平台卡丁车竞速引擎和命令行工具。桌面运行器和命令行工具构建在同一个原生可执行文件中（macOS 使用 Metal，Windows 使用 Direct3D 12 或 Vulkan，Linux 使用 Vulkan）。

本仓库只包含引擎源代码、合成测试数据和文档。OpenKart 采用**自带资源（BYOA）**模式：不分发任何游戏资源，运行比赛时以只读方式读取你有权使用的本地 `Data` 目录。

## 玩家快速开始

> **提示：** OpenKart 当前通过命令行启动桌面窗口，尚无内置图形选单。直接双击 `openkart.exe` 或 `openkart` 只会打印帮助信息并立即退出，请按下面 5 步完成首次配置与启动。

### 1. 下载

- **当前发布状态：** GitHub Releases 尚未发布首个预编译包（首个 `v*` 版本待发布）。
- **目前可用方式：** 使用 Rust 1.89 或更高版本[从源码构建](#从源码构建)，生成 `target\release\openkart.exe`（Windows）或 `target/release/openkart`（macOS / Linux）。
- **首包发布后：** 前往本仓库的 **GitHub Releases** 页面（构建规则见 [`.github/workflows/release.yml`](.github/workflows/release.yml)），下载对应平台的压缩包及 `SHA256SUMS.txt`：

| 平台 | 实际包名格式 | 解压后的可执行文件 |
| --- | --- | --- |
| Windows（`x86_64`） | `openkart-<version>-x86_64-pc-windows-msvc.zip` | `openkart.exe`（位于压缩包根目录） |
| macOS（Apple Silicon） | `openkart-<version>-aarch64-apple-darwin.tar.gz` | `openkart-<version>-aarch64-apple-darwin/openkart` |
| macOS（Intel） | `openkart-<version>-x86_64-apple-darwin.tar.gz` | `openkart-<version>-x86_64-apple-darwin/openkart` |
| Linux（`x86_64`） | `openkart-<version>-x86_64-unknown-linux-gnu.tar.gz` | `openkart-<version>-x86_64-unknown-linux-gnu/openkart` |

### 2. 解压

- **Windows：** 右键 `.zip` 选择“全部解压缩”，或在 PowerShell 中解压（含空格路径需加双引号）：

  ```powershell
  Expand-Archive "openkart-<version>-x86_64-pc-windows-msvc.zip" -DestinationPath "C:\Games\My OpenKart"
  cd "C:\Games\My OpenKart"
  ```

- **macOS：** 在访达（Finder）中双击 `.tar.gz`，或在“终端”中解压（Intel 芯片请将包名替换为 `x86_64-apple-darwin`）：

  ```zsh
  tar -xzf openkart-<version>-aarch64-apple-darwin.tar.gz
  cd "openkart-<version>-aarch64-apple-darwin"
  ```

  *（预编译的 macOS 二进制未签名；首次运行若被系统拦截，请在**系统设置 → 隐私与安全性**中允许打开 `openkart`。）*

- **Linux：**

  ```sh
  tar -xzf openkart-<version>-x86_64-unknown-linux-gnu.tar.gz
  cd "openkart-<version>-x86_64-unknown-linux-gnu"
  ```

*（如果当前是从源码构建，下文命令中的可执行文件路径请替换为 Windows 下的 `.\target\release\openkart.exe` 或 macOS / Linux 下的 `./target/release/openkart`，也可以把二进制复制到你习惯的目录。）*

### 3. 选择自己的 `Data` 目录

找到**直接包含 `aaa.pk`** 及其归档文件的本地 `Data` 文件夹（注意不是它的上级目录，也不是下级子目录）。OpenKart 以只读方式打开该目录，绝不会修改你的任何文件。

如果路径中包含空格，**必须用英文双引号 `"..."` 包裹**：

- **Windows 示例：** `"C:\Program Files (x86)\My Kart Client\Data"`
- **macOS 示例：** `"/Users/Shared/My Kart Client/Data"`
- **Linux 示例：** `"$HOME/Games/My Kart Client/Data"`

### 4. 首次配置

先将本地 `Data` 目录保存到默认配置文件（Windows 为 `%USERPROFILE%\.openkart\config.yaml`，macOS / Linux 为 `~/.openkart/config.yaml`），再查看资源包里可用的赛道、卡丁车和角色：

**Windows（PowerShell）：**

```powershell
# 1) 保存本地 Data 目录
.\openkart.exe config init --client "C:\Program Files (x86)\My Kart Client\Data"

# 2) 查看资源包中可用的赛道、卡丁车和角色
.\openkart.exe list tracks
.\openkart.exe list karts
.\openkart.exe list characters

# 3)（可选）保存默认赛道/车辆/角色（名称含空格时同样用双引号包裹）
.\openkart.exe config init --force --client "C:\Program Files (x86)\My Kart Client\Data" --track "YOUR_TRACK" --kart "YOUR_KART" --character "YOUR_CHARACTER"
```

**macOS（终端 / zsh）：**

```zsh
# 1) 保存本地 Data 目录
./openkart config init --client "/Users/Shared/My Kart Client/Data"

# 2) 查看资源包中可用的赛道、卡丁车和角色
./openkart list tracks
./openkart list karts
./openkart list characters

# 3)（可选）保存默认赛道/车辆/角色（名称含空格时同样用双引号包裹）
./openkart config init --force --client "/Users/Shared/My Kart Client/Data" --track "YOUR_TRACK" --kart "YOUR_KART" --character "YOUR_CHARACTER"
```

**Linux：** 使用与 macOS 相同的命令，把 `--client` 路径替换为你的本地目录（例如 `"$HOME/Games/My Kart Client/Data"`）。

`list` 输出中的资源 ID 和本地化显示名称都可以作为选择器使用。如果跳过第 3 步，`openkart run` 会自动选用资源包中第一个可用的赛道、卡丁车和角色。

### 5. 以后启动（最短命令或一键快捷方式）

完成首次配置后，以后只需一条最短命令即可开始比赛：

- **Windows：** `.\openkart.exe run`（若已加入 `PATH`，直接运行 `openkart run`）
- **macOS / Linux：** `./openkart run`（若已加入 `PATH`，直接运行 `openkart run`）

想临时换赛道、车辆或角色而不改配置文件，可以这样运行：

```sh
openkart run --track "YOUR_TRACK" --kart "YOUR_KART" --character "YOUR_CHARACTER"
```

**可选的一键启动脚本（因直接双击可执行文件只会打印帮助并退出）：**

- **Windows：** 在 `openkart.exe` 同目录新建 `Play OpenKart.bat`，保存以下内容后即可双击启动：

  ```bat
  @echo off
  "%~dp0openkart.exe" run
  if errorlevel 1 pause
  ```

- **macOS：** 在 `openkart` 同目录新建 `Play OpenKart.command`，保存以下内容并在终端执行一次 `chmod +x "Play OpenKart.command"`，之后即可在访达中双击启动：

  ```sh
  #!/bin/zsh
  "$(dirname "$0")/openkart" run
  ```

**默认局内按键：** 方向键行驶，`Shift` 漂移，`Ctrl` 加速（Boost），`R` 重开本局，`Esc` 退出窗口。WASD 与自定义键位见[配置与按键](tutorial/configuration.zh-CN.md)。

## 运行功能

- 桌面模式通过系统音频输出播放本地资源包中的赛道背景音乐（BGM）和比赛音效。
- 将 `video.antialiasing` 设为 `smaa` 可启用分三步渲染的 SMAA 抗锯齿，设为 `fxaa` 可启用 FXAA（也可在 `config init` 时传入 `--antialiasing smaa`）。
- 用 `--ghost PATH.ksv` 播放幽灵回放。桌面模式下，`--ghost best` 会加载对应的本地最佳记录，并把录制时限内更快的完赛回放保存到 `~/.openkart/ghosts/`。
- 引擎支持多代本地资源包，以只读方式打开 `aaa.pk` 及其归档文件，在运行时查找资源 ID，有本地化名称时就显示名称。
- 无窗口确定性模拟（固定油门输入并输出 JSON 摘要）：

  ```sh
  openkart run --headless --ticks 300
  ```

- P872 的部分经典档位可读取你有权使用的本地 stock JSON。缺少匹配记录时，使用客户端基础参数，且不读取或保存最佳纪录。见 [P872 输入指南](docs/p872-stock.md)。

## 文档

| 指南 | English | 简体中文 |
| --- | --- | --- |
| 入门指南 | [tutorial/getting-started.md](tutorial/getting-started.md) | [tutorial/getting-started.zh-CN.md](tutorial/getting-started.zh-CN.md) |
| 配置与按键 | [tutorial/configuration.md](tutorial/configuration.md) | [tutorial/configuration.zh-CN.md](tutorial/configuration.zh-CN.md) |

开发者与技术参考：

- [架构说明](docs/architecture.md)：工作区 crate 分层与原生 wgpu 渲染管线。
- [CLI 参考](docs/cli-reference.md)：子命令、参数、退出码与无头 JSON 输出。
- [开发指南](docs/development.md)：构建、测试、清洁度门禁以及三平台 CI 与发布流程。

## 从源码构建

从源码构建需要 Rust 1.89 或更高版本（各平台构建依赖与故障排查见[入门指南](tutorial/getting-started.zh-CN.md)和[开发指南](docs/development.md)）：

```sh
cargo build --release -p openkart-cli
```

发布二进制位于 `target/release/openkart`（Windows 上为 `target\release\openkart.exe`）。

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
