# 入门指南

[English](getting-started.md) | **简体中文**

本指南帮助你从一台干净的机器开始，使用自己的本地资源目录运行 OpenKart。OpenKart 采用**自带资源（Bring Your Own Assets，BYOA）**模式：仓库只提供引擎代码和合成测试夹具，不包含任何游戏资源。你需要自己准备一个包含 `aaa.pk` 及其归档文件的本地 `Data` 目录，并且你应对其中的资源拥有合法使用权。

用[玩家配置](player-profiles.zh-CN.md)保存装备，运行 `openkart run --profile player.json` 即可使用。完赛结算后按 **C** 复制本场启动命令。

## 1. 准备工作

- **受支持的桌面平台**：
  - macOS（Apple Silicon 或 Intel），使用 Metal。
  - Windows，使用 Direct3D 12 或 Vulkan，并安装较新的显卡驱动。
  - Linux，具备 X11 或 XWayland 会话，以及支持 Vulkan 的显卡驱动。
- **Rust 1.95 或更高版本**（只有从源码构建时才需要）。
- **本地 `Data` 目录**：即直接包含 `aaa.pk` 和资源包归档文件的文件夹。OpenKart 只在该目录内就地只读读取，绝不会写入或修改你的资源包。

如果你已经下载了发布归档，可以直接跳到[第 3 步：发现本地资源包](#3-发现本地资源包)。

## 2. 安装或构建

### 预编译二进制

每个 `v*` 标签都会在 GitHub Releases 上发布原生归档。根据你的平台和 Rust target 选择对应归档：

| 平台 | Rust target | 归档格式 |
| --- | --- | --- |
| macOS（Apple Silicon） | `aarch64-apple-darwin` | `.tar.gz` |
| macOS（Intel） | `x86_64-apple-darwin` | `.tar.gz` |
| Windows（x86_64） | `x86_64-pc-windows-msvc` | `.zip` |
| Linux（x86_64） | `x86_64-unknown-linux-gnu` | `.tar.gz` |

下载对应归档和 `SHA256SUMS.txt`，校验校验和，解压出 `openkart`（Windows 上为 `openkart.exe`），然后加入 `PATH`：

```sh
# macOS / Linux 示例
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
tar -xzf openkart-<version>-<target>.tar.gz
export PATH="$PWD/openkart-<version>-<target>:$PATH"
openkart --version
```

### 从源码构建

安装 Rust 1.95 或更高版本（带 Cargo），然后准备各平台的构建依赖：

- **macOS**：Xcode 命令行工具。
- **Windows**：Rust MSVC 工具链和 Visual Studio C++ Build Tools。
- **Linux**：`pkg-config`、ALSA、X11 和 xkbcommon 开发包（Debian/Ubuntu 上执行 `sudo apt-get install -y pkg-config libasound2-dev libx11-dev libxkbcommon-dev libxkbcommon-x11-dev`）。

```sh
cargo test --workspace
cargo build --release -p openkart-cli
```

发布二进制位于 `target/release/openkart`（Windows 上为 `target\release\openkart.exe`）。可以把它加入 `PATH`，或者直接使用完整路径调用。

## 3. 发现本地资源包

### 先验证资源，再决定是否保存

把下面的路径换成直接包含 `aaa.pk` 的目录。先试一次，不需要写配置。

```sh
openkart list tracks --client "/path/to/Data" --region auto --json
openkart run --dry-run --one-shot --client "/path/to/Data"
```

第一条命令会列出赛道。第二条会选出一组能加载的资源，返回 `dryRun: true`。
在 `race` 中核对赛道、车辆和角色。此时还没打开窗口，也没有保存成绩。
如果只想玩这一局，去掉第二条的 `--dry-run` 即可启动。

### 以后都用这个目录

下面的步骤会保存路径，方便后续示例省略 `--client`。已有配置时先用
`openkart config show` 核对。第一次配置才运行下面的命令。

```sh
openkart config init --client "/path/to/Data"
openkart config show
```

确认 `client` 是资源目录的绝对路径。`config init` 会保护已有文件。
需要另一套配置时，见[配置与按键](configuration.zh-CN.md)。

接下来查看资源包里实际包含哪些内容。OpenKart 不会内置任何资源 ID，每次运行以下命令都会实时扫描本地资源包：

```sh
openkart list tracks
openkart list karts
openkart list characters
```

常用枚举参数：

```sh
# 不读取配置文件，直接从指定资源包列出赛道
openkart list tracks --client /path/to/Data --region auto

# 按资源 ID 或本地化显示名称过滤（不区分大小写）
openkart list karts --search YOUR_QUERY

# 输出机器可读的 JSON
openkart list characters --json
```

人类可读输出每行一个资源：先是资源 ID，如果你的资源包提供了本地化显示名称，后面再跟显示名称。如果资源包没有对应名称，则该行只显示 ID，JSON 里的 `name` 字段为 `null`。资源 ID 和本地化显示名称都可以作为 `openkart run` 的选择器。

## 4. 启动比赛

从列表中选择赛道、车和角色，把下面三个大写占位符换成各自的完整 ID。名字含空格时用引号包住。

```sh
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER
```

不写 `run` 子命令、直接运行 `openkart --track ... --kart ...` 等价于 `openkart run ...`。未启用玩家档案时，如果省略某个选择器，OpenKart 会使用 `~/.openkart/config.yaml` 中保存的值；如果配置里也没有，则使用资源包中该类型的第一个可用资源。

### 用关键词选择资源

`list --search` 和 `run` 按字符顺序查找 ID 和本地化名称，忽略大小写、空格、标点和英数字的全半角差异。例如，`城镇高速公路` 和 `城高路` 都能找到 `城镇 高速公路`。`run` 优先保留原有的连续匹配，找不到时再尝试去除分隔符和跳字匹配。

如果资源包为同一辆车提供了多个名称，搜任意一个都能找到它。每个车辆 ID 只显示一次，显示的名称可能和搜索词不同。

资源包有中文名称时，可以试试下面的命令。

```sh
openkart list tracks --search 森林
openkart list equipment --category partsCoating --search 蓝
openkart run --track 森林 --wrap 蓝
```

运行 `run` 时，把关键词直接写在 `--track`、`--kart`、`--character`、`--skid-mark`、`--exhaust`、`--tail-light` 或 `--wrap` 后面。精确 ID 无需确认，完整显示名称优先于部分匹配。终端会在 stderr 显示匹配到的 ID。关键词匹配成功并完成必要的确认后，还会打印保留其余参数、使用精确 ID 的命令，可直接复制到 Windows PowerShell 或其他平台的 POSIX shell 中复跑。

有多个候选时，输入序号选择，或输入 `q` 取消。接着输入 `y` 可以[记住这次选择](configuration.zh-CN.md#保存关键词)，直接回车则不保存。最后看到 `[Y/n]` 时，回车启动，输入 `n` 取消。`--bypass-param-confirm` 只跳过最后一次确认。有多个候选且没有可用记录时，仍需自己选择。

使用 `--headless`、`--screenshot`、设置了 `CI` 环境变量或重定向了任一标准流时，程序不会提问。唯一匹配和已保存的选择可以直接使用。仍有多个候选时，程序会列出候选并报错退出。脚本建议用精确 ID。

### 调整本次比赛

| 参数 | 取值 | 默认值 |
| --- | --- | --- |
| `--track <ID_OR_NAME>` | 资源包中的资源 ID（不区分大小写）或本地化显示名称 | 配置文件或本地第一条赛道 |
| `--kart <ID_OR_NAME>` | 资源 ID 或本地化显示名称 | 配置文件或本地第一辆卡丁车 |
| `--character <ID_OR_NAME>` | 资源 ID 或本地化显示名称 | 配置文件或本地第一个角色 |
| `--speed <GRADE>` | `standard`、`s0`–`s5`、`infinite`、`s8`（现代 `cn`），`rookie`、`beginner`、`l3`、`l2`、`l1`、`pro`（经典 `cn-retro`/`kr-retro`） | 配置文件或从资源包自动选择 |
| `--mode <MODE>` | `time-attack`、`infinite-boost`（团队/道具/单人竞速/RP/福不福模式当前会因未实现而被拒绝） | 配置文件或 `time-attack` |
| `--ghost <VALUE>` | `off`、`best`（本地最佳幽灵存档）或 `.ksv` 文件路径 | 配置文件或 `off` |
| `--controls <PROFILE>` | `controls.profiles` 中的命名配置 | 配置 `controls.active` 或 `default` |
| `--laps <N>` | 大于等于 1 的整数 | 从赛道资源自动读取（回退值 `3`） |
| `--client <PATH>` | 本地 `Data` 目录 | 配置项 `client` |

`--laps` 只是一次性的命令行覆盖。圈数故意不写入 YAML 配置，因为每个赛道资源本身已经声明了比赛圈数；除非你在命令行显式覆盖，否则 OpenKart 会直接从赛道文件读取该值。完整的速度等级、模式、幽灵和按键绑定说明见[配置指南](configuration.zh-CN.md)。

```sh
# 为单次比赛指定速度等级、模式、幽灵策略和圈数
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER \
  --speed s2 --mode time-attack --ghost off --laps 5
```

### 默认桌面按键

默认控制配置使用方向键、Shift、Ctrl 和 R：

| 动作 | 默认按键 |
| --- | --- |
| 油门 | `Up`（`ArrowUp`） |
| 刹车 / 倒车 | `Down`（`ArrowDown`） |
| 向左转向 | `Left`（`ArrowLeft`） |
| 向右转向 | `Right`（`ArrowRight`） |
| 漂移 | `Shift`（`ShiftLeft` 或 `ShiftRight`） |
| 加速（Boost） | `Ctrl`（`ControlLeft` 或 `ControlRight`） |
| 重新开始比赛 | `R`（`KeyR`） |
| 退出桌面窗口 | `Escape` |

除退出外，所有动作都可以在 `controls.profiles` 中自定义；配置指南提供了方向键、WASD 和多配置模板。

## 5. 无头确定性运行

用于自动化、回归检查或基准测试时，可以不开窗口、不启用 GPU：

```sh
openkart run --track YOUR_TRACK --kart YOUR_KART --character YOUR_CHARACTER \
  --headless --ticks 300
```

在无头模式下，OpenKart 会在倒计时结束后保持全油门，在不创建窗口或 GPU 设备的情况下推进固定步长模拟，并在完赛或达到 tick 上限时停止。`--ticks` 默认值为 `300`，统计包括倒计时在内的所有 tick，并且必须与 `--headless` 一起使用。每个驾驶 tick 会让模拟时钟前进 16 ms。最终结果以一行 JSON 摘要输出到 stdout，桌面运行器输出相同结构的摘要。

```json
{"outcome":"tick_limit","track":"YOUR_TRACK","kart":"YOUR_KART","character":"YOUR_CHARACTER","laps":3,"completed_laps":0,"section":0,"ticks":300,"elapsed_ms":1808,"position":[0.0,0.0,0.0],"velocity":[0.0,0.0,0.0],"distance":0.0}
```

所有输出字段和退出码见 [CLI 参考](../docs/cli/reference.md)。如果只想截取一帧桌面画面，可以使用 `--screenshot <PATH>`：它会把第一帧原生 GPU 画面保存为 PNG，在 stderr 输出渲染诊断信息，然后退出。

## 6. 资源缺失故障排查

OpenKart 会在 stderr 输出可操作的错误信息，并以非零状态码退出。

| 错误或现象 | 原因与解决方法 |
| --- | --- |
| `no client pack configured: pass --client <PATH> or run \`openkart config init --client <PATH>\`` | 配置文件里没有设置 `client`，命令行也没有传 `--client`。传入 `--client /path/to/Data`，或运行 `openkart config init --client /path/to/Data`。 |
| `cannot read local pack <PATH>: <PATH>/aaa.pk: No such file or directory` | 路径不是你的 `Data` 目录，或者缺少 `aaa.pk`。请让 `--client` 指向直接包含 `aaa.pk` 的目录，而不是它的父目录或子目录。 |
| `no track asset matched "<QUERY>"; examples from the local pack: ...` | 选择器没有匹配到任何本地 ID 或本地化显示名称。运行 `openkart list tracks --client /path/to/Data --search <QUERY>`，并复制列表中的 ID。 |
| `no track assets were found in <PATH>; run \`openkart list tracks --client <PATH>\` ...` | 资源包可以打开，但在预期目录结构下没有该类型的资源。确认资源包完整，并指向了正确的区域/数据目录。 |
| `--ticks requires --headless` | 使用 `--ticks` 时补上 `--headless`；桌面运行则去掉 `--ticks`。 |
| `config already exists at <PATH>` | `config init` 保护已有的配置文件。用 `--config <PATH>` 指定另一份文件。 |
| 配置解析或取值错误 | `config.yaml` 格式有误或包含非法值。运行 `openkart config show` 查看解析后的有效值，并检查 YAML 语法。 |
| GPU 或表面错误，例如 `No unorm surface format`、`Surface cannot present the production render attachment` | 窗口表面或显卡驱动不可用。请更新显卡驱动；Linux 上确认存在 X11/XWayland 会话和 Vulkan 驱动。可以先用 `--headless` 确认资源包和模拟部分正常。 |
| 显示名称只显示 ID | 你的资源包中没有对应资源的本地化字符串表/物品表，或者表中缺少该条目。ID 始终可以作为选择器使用；显示名称来自你的资源包，而不是 OpenKart。 |

如果 `openkart list` 正常但 `openkart run` 在某个资源上失败，请把选择器与 `openkart list` 打印出的精确 ID 对照，并确认该资源包含预期文件（`track/` 或 `track_/` 下的 `track.1s` 或本地化赛道资源，以及 `kart/`、`kart_/`、`character/`、`character_/` 下的 `model.1s`）。

## 下一步

- [配置与按键](configuration.zh-CN.md)：完整 YAML 参考、按键名称、速度等级、模式、幽灵以及可直接复制的模板。
- 查参数见[命令参考](../docs/cli/commands.md)，读结果见[比赛摘要](../docs/cli/reference.md#headless-json-output-schema)。
- [架构说明](../docs/architecture.md)：各个 crate 与原生渲染器如何协作。
