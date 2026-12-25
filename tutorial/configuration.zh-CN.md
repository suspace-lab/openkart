# 配置与按键

[English](configuration.md) | **简体中文**

## 这次用，还是以后都用？

用 WASD 试跑一局，先预览 `openkart run --dry-run --controls wasd`。
核对输出里的 `execution.desktop.controls`，确认后去掉 `--dry-run` 开局。
这次选择不会改默认按键。

要把 WASD 存为默认值，先确认已有 YAML 配置，再预览改动。

```sh
openkart config path
openkart config set --set 'controls.active="wasd"' --dry-run --json
```

检查目标路径和 `changes`。保存时把 `--dry-run` 换成 `--if-revision REV`，
REV 替换成预览中的 `revision`。再用 `openkart config show` 核对。
想改具体按键见 [controls](#controls)，想换车或角色见[玩家档案](player-profiles.zh-CN.md)。

## 配置文件位置

配置文件路径按以下顺序确定：

1. 命令行上的 `--config <PATH>`（全局参数，放在子命令前后都可以）。
2. 环境变量 `OPENKART_CONFIG`（值非空时生效）。
3. `~/.openkart/config.yaml`（macOS 和 Linux 上是 `$HOME/.openkart/config.yaml`，Windows 上是 `%USERPROFILE%\.openkart\config.yaml`）。

```sh
# 查看 OpenKart 将使用哪个配置文件
openkart config path

# 读写另一份配置文件
openkart --config /path/to/my-config.yaml config show
OPENKART_CONFIG=/path/to/my-config.yaml openkart list tracks
```

使用 `openkart config init --client /path/to/Data` 创建默认配置文件。该命令会自动创建父目录，并保护已有文件。另建配置请指定新路径。写入的 `client` 路径是绝对路径；如果你之后在 YAML 中手动写入相对 `client` 路径，该路径会相对于配置文件所在目录解析。

默认由 `auto` 从资源包检测地区。可在 `run` 和 `list` 中用 `--region` 临时覆盖，或通过 `config init --region kr` 写入配置。

## 保存关键词

用 `openkart list karts --search 关键词` 查到 ID 后，可以把 ID 写进 YAML 默认值。只有命令行显式传入的比赛参数会自动搜索。选择记住匹配结果后，程序会在确认启动时把记录另存到当前配置路径加上 `.params.json` 的文件里，默认是 `~/.openkart/config.yaml.params.json`。记录按资源包路径、区域、参数和关键词区分，保存的 ID 仍在候选中才会复用。删除这个 JSON 文件即可清除该配置的全部选择。

## 取值优先级

所有配置始终按 **命令行参数 > 配置文件 > 内置默认值** 的顺序解析。

| 设置 | 命令行参数 | YAML 键 | 内置默认值 |
| --- | --- | --- | --- |
| 资源包 | `--client` 或 `--content` | `client` 或 `content` | 无 |
| 地区 | `--region <REGION>` | `region` | `auto` | 支持 `auto`、`cn`、`kr`、`tw`、`en`、`zz`，不区分大小写。选择 HUD、倒计时和显示名称的资源语言；显式地区缺少对应文件时，回退到共享（`@zz`）和无地区后缀的文件。经典速度档在韩区使用 `kr-retro`，其他地区使用 `cn-retro`；现代速度档使用 `cn`。 |
| 赛道 | `--track <ID_OR_NAME>` | `defaults.track` | 本地第一条赛道 |
| 卡丁车 | `--kart <ID_OR_NAME>` | `defaults.kart` | 本地第一辆卡丁车 |
| 角色 | `--character <ID_OR_NAME>` | `defaults.character` | 本地第一个角色 |
| 速度等级 | `--speed <GRADE>` | `defaults.speed` | 现代包 `standard`；经典包 `l1` |
| 模式 | `--mode <MODE>` | `defaults.mode` | `time-attack` |
| 幽灵 | `--ghost <VALUE>` | `defaults.ghost` | `off` |
| 按键配置 | `--controls <PROFILE>` | `controls.active` | `default` |
| 圈数 | `--laps <N>` | 不保存在 YAML 中 | 从赛道资源读取，回退值 `3` |
| 窗口尺寸 | `--width <N>`、`--height <N>` | `video.width`、`video.height` | `1280` × `720` |
| 显示模式 | `--fullscreen`、`--windowed` | `video.fullscreen` | 窗口模式 |

如果省略某个命令行参数，则使用 YAML 中的值；如果 YAML 中没有该键，或者配置文件尚不存在，则使用内置默认值。

## 完整配置结构

比赛需要一个资源目录。下例使用 Data。Unix 静态包把顶层 `client` 换成 `content`，不要同时设置两者。
普通启动可以用命令行指定目录。使用 `--one-shot` 时跳过 YAML，必须显式传入目录。
其余缺省项沿用内置值。用 `api config create` 创建文件时还需传 `region`，不确定时填 `auto`。

```yaml
client: /path/to/Data
region: auto

defaults:
  track: your_track_id          # 资源 ID 或本地化显示名称
  kart: your_kart_id            # 资源 ID 或本地化显示名称
  character: your_character_id  # 资源 ID 或本地化显示名称
  speed: standard               # 现代包默认值；经典包默认 l1
  mode: time-attack             # 默认：time-attack
  ghost: off                    # 默认：off

loadout:
  default:                      # 所选卡丁车共用的基础装备
    skidMarkId: MARK
  byKart:                       # 按车型覆盖基础装备中的槽位
    your_kart_id:
      partsTailLamp12Id: LAMP

video:
  width: 1280
  height: 720
  fullscreen: false
  antialiasing: off             # off | fxaa | smaa
  boost_blur: false
  adaptive_fov: false
  z7_head_effect: true
  stress_mirror: true
  display_filter: off           # off | crt | crt-heavy

audio:
  bgm_enabled: true             # 循环播放赛道自带的背景音乐
  bgm_volume: 1.0               # 背景音乐音量，0.0–1.0
  fx_enabled: true              # 倒计时、引擎、漂移、加速、碰撞、圈数/完赛音效
  fx_volume: 1.0                # 音效音量，0.0–1.0
  road_sound: false             # 赛道自带路面音（需要 fx_enabled）

controls:
  active: default
  profiles:
    default:
      accelerate: [Up]
      brake: [Down]
      left: [Left]
      right: [Right]
      drift: [Shift]
      boost: [Ctrl]
      reset: [R]
```

### `client`

| 键 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `client` | 路径字符串 | 无 | 包含 `aaa.pk` 及其归档文件的本地 `Data` 目录。相对路径相对于配置文件所在目录解析，可被 `--client <PATH>` 覆盖。 |
| `content` | 路径字符串 | 无 | Unix 静态包目录，使用 `--content <PATH>` 临时指定。 |

### `profile`

在 YAML 顶层设置 `profile: player.json`，路径相对于本文件。详见[玩家配置](player-profiles.zh-CN.md)。启用后，车辆和角色必须在合并配置与运行参数后确定。

### `defaults`

| 键 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `defaults.track` | 字符串 | 无（本地第一条赛道） | 资源包中的赛道资源 ID（不区分大小写）或本地化显示名称。 |
| `defaults.kart` | 字符串 | 无（本地第一辆卡丁车） | 卡丁车资源 ID 或本地化显示名称。 |
| `defaults.character` | 字符串 | 无（本地第一个角色） | 角色资源 ID 或本地化显示名称。 |
| `defaults.speed` | 枚举 | 省略（现代包 `standard`，经典包 `l1`） | `standard`、`s0`、`s1`、`s2`、`s3`、`s4`、`s5`、`infinite`、`s8`、`rookie`、`beginner`、`l3`、`l2`、`l1`、`pro` 之一；`auto` 也会按资源包选择。见[速度等级](#速度等级)。 |
| `defaults.mode` | 枚举 | `time-attack` | 当前支持 `time-attack`、`infinite-boost`（`speed-solo`、`speed-team`、`item-solo`、`item-team` 及 RP、道具/福不福模式当前会在启动时因未实现而被拒绝）。见[比赛模式](#比赛模式)。 |
| `defaults.ghost` | 枚举或路径 | `off` | 支持 `off`、`best`（本地最佳幽灵存档）或以 `.ksv` 结尾的显式幽灵回放路径。见[幽灵](#幽灵)。 |

`loadout.default` 和 `loadout.byKart` 使用与
[`--race-equipment`](../docs/gameplay/race-equipment.md) 相同的字段。本次比赛的优先级是：CLI 外观参数、`--race-equipment` JSON、所选 profile、匹配的 `byKart` 项、`loadout.default`。`byKart` 的键按车型 ID 不区分大小写匹配。若省略 `--kart`，loadout 中的 `kartItemId` 可以选择车型；传入 `--kart` 时，该装备 ID 必须对应所选车型。

### `loadout`

| 键 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `loadout.default` | 装备对象 | 空 | 应用于所选车型的基础配置。字段和类型见[装备参考](../docs/gameplay/race-equipment.md)。 |
| `loadout.byKart` | 车型 ID 到装备对象的映射 | 空 | 按车型覆盖。写出的字段会替换 `loadout.default` 中同名字段；省略的字段保留基础值。车型键不区分大小写；仅大小写不同的重复键会报错。 |

### `video`

| 键 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `video.width` | 大于 0 的整数 | `1280` | 桌面窗口宽度（像素）。 |
| `video.height` | 大于 0 的整数 | `720` | 桌面窗口高度（像素）。 |
| `video.fullscreen` | 布尔值 | `false` | 为 `true` 时以全屏模式启动桌面窗口。 |
| `video.antialiasing` | 枚举 | `off` | `off`、`fxaa` 或 `smaa`（原生三通道 SMAA 后处理）。 |
| `video.boost_blur` | 布尔值 | `false` | 设为 `true` 可在桌面模式下为支持此特效的卡丁车启用加速模糊。此开关仅控制模糊效果。 |
| `video.adaptive_fov` | 布尔值 | `false` | 是否启用自适应视野（FOV）调整。 |
| `video.z7_head_effect` | 布尔值 | `true` | 是否在桌面渲染中显示资源包定义的 Z7 卡丁车头部特效。 |
| `video.stress_mirror` | 布尔值 | `true` | 后车靠近时显示后视镜。关闭后也会跳过镜面的离屏渲染。 |
| `video.display_filter` | 枚举 | `off` | `off`、`crt` 或 `crt-heavy`。CRT 会在合成后的桌面画面上叠加暗角、四像素扫描线和三像素 RGB 条纹。配置解析器不接受 `pixel`。 |

较旧的配置文件可能使用 `window.width` 和 `window.height`。没有 `video` 段时会读取这两个尺寸；若有 `video` 段则优先使用它。未设置的尺寸仍采用 `1280` × `720` 默认值。

### `audio`

原生桌面音频会播放本地资源包中赛道自带的背景音乐和比赛音效。赛道背景音乐按 `bgmTheme`、`theme`、目录前缀、`texTheme` 的优先级解析主题，并合并 `sound_/bgm/<theme>` 与 `<theme>2` 下的曲目；开局和重试时随机选择一首。比赛音效从 `sound_/fx/kart`、`sound_/fx/etc` 和 `sound_/fx/road` 解析。音频通过系统默认输出设备播放。`--headless` 运行和 `--screenshot` 截图不会打开音频设备；桌面运行若没有可用输出设备也会静默降级而不会失败。

| 键 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `audio.bgm_enabled` | 布尔值 | `true` | 循环播放赛道自带的背景音乐。 |
| `audio.bgm_volume` | 数值，`0.0`–`1.0` | `1.0` | 背景音乐音量。 |
| `audio.fx_enabled` | 布尔值 | `true` | 播放倒计时、引擎、漂移、加速、碰撞、重置以及圈数/完赛音效。 |
| `audio.fx_volume` | 数值，`0.0`–`1.0` | `1.0` | 音效音量。 |
| `audio.road_sound` | 布尔值 | `false` | 播放赛道自带的路面音；同时需要 `audio.fx_enabled` 开启且 `audio.fx_volume` 非零。 |

超出 `0.0`–`1.0` 范围或非有限数值会被视为非法。将通道开关设为 `false` 或将音量设为 `0.0` 即可静音该通道。

### `controls`

| 键 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `controls.active` | 字符串 | `default` | 当前使用的配置名称，必须对应 `controls.profiles` 下的一个键。单次运行可用 `--controls <PROFILE>` 覆盖。 |
| `controls.profiles` | 配置名到动作绑定的映射 | `default` 配置 | 一个或多个命名按键配置。 |

每个配置都要绑定以下九个动作：

| 动作 | 含义 |
| --- | --- |
| `accelerate` | 油门 / 加速 |
| `brake` | 刹车 / 倒车 |
| `left` | 向左转向 |
| `right` | 向右转向 |
| `drift` | 漂移 / 蓄力小喷 |
| `boost` | 请求加速（Boost） |
| `reorder` | 调整可用加速槽位的顺序 |
| `instant` | 触发可用的瞬间加速或 Exceed 充能 |
| `reset` | 重新开始当前比赛 |

每个动作既可以接受单个按键字符串，也可以接受按键字符串列表：

```yaml
controls:
  active: default
  profiles:
    default:
      accelerate: Up                    # 单个按键字符串
      brake: [Down]                     # 只含一个按键的列表
      left: Left
      right: Right
      drift: [ShiftLeft, ShiftRight]    # 左 Shift 或右 Shift 都可以
      boost: Ctrl                       # 侧别无关别名：同时绑定左右 Ctrl
      reorder: [AltRight]
      instant: [Space]
      reset: R
```

旧配置可以省略 `reorder` 和 `instant`；解析时会从对应内置配置补上缺失动作，同时保留用户显式设置的按键。如果新默认备用键与旧配置已有按键重复，会移除冲突的备用键；最终配置仍有重复绑定时会报错。

内置 `default` 配置包含经典布局及备用键。`wasd` 配置仍可使用：它用 `X` 触发瞬间加速，因为空格键用于加速；槽位排序使用 `AltRight`，因为 `S` 用于刹车。`Escape` 留给暂停菜单和提示窗口，不能绑定到驾驶动作。

## 按键名称参考

按键名称遵循 W3C UI Events `KeyboardEvent.code` 命名，同时提供不区分大小写的简短别名。匹配时不区分大小写，所以 `w`、`W`、`keyw` 和 `KeyW` 都指向同一个物理按键。

| 直观别名 | `KeyboardEvent.code` | 说明 |
| --- | --- | --- |
| `A`–`Z`（例如 `W`、`R`） | `KeyA`–`KeyZ`（例如 `KeyW`、`KeyR`） | 按物理位置识别字母键；`W` 是 `KeyW` 的别名，`R` 是 `KeyR` 的别名。 |
| `0`–`9` | `Digit0`–`Digit9` | 主键盘数字行按键。 |
| `Up` | `ArrowUp` | 上方向键。 |
| `Down` | `ArrowDown` | 下方向键。 |
| `Left` | `ArrowLeft` | 左方向键。 |
| `Right` | `ArrowRight` | 右方向键。 |
| `Space` | `Space` | 空格键。 |
| `Enter` | `Enter` | 回车键。 |
| `Esc` | `Escape` | Esc 键，用于比赛暂停菜单和提示窗口；不能绑定给驾驶动作。 |
| `Tab` | `Tab` | Tab 键。 |
| `LShift` | `ShiftLeft` | 左 Shift。 |
| `RShift` | `ShiftRight` | 右 Shift。 |
| `Shift` | 同时绑定 `ShiftLeft` 和 `ShiftRight` | 侧别无关别名。 |
| `LCtrl` | `ControlLeft` | 左 Ctrl。 |
| `RCtrl` | `ControlRight` | 右 Ctrl。 |
| `Ctrl` | 同时绑定 `ControlLeft` 和 `ControlRight` | 侧别无关别名。 |
| `LAlt` | `AltLeft` | 左 Alt / Option。 |
| `RAlt` | `AltRight` | 右 Alt / Option。 |
| `Alt` | 同时绑定 `AltLeft` 和 `AltRight` | 侧别无关别名。 |

如果同一个配置中把同一个按键绑定给了两个动作，请避免依赖解析顺序，而是为每个动作分配不同的按键。需要区分左右修饰键（例如 `ShiftLeft` 与 `ShiftRight`）时，请直接使用规范的 `KeyboardEvent.code` 拼写。

## 速度等级

现代包日常玩无限氮气，推荐使用 `--speed standard --mode infinite-boost`，保留标准档的单次氮气时长。只有需要超长氮气时才选 `--speed infinite` 特殊速度档。

所有速度等级都按不区分大小写匹配，既可以通过 `defaults.speed` 持久设置，也可以通过 `--speed` 为单次运行设置。

| 等级 | 类别 / 资源包 | 使用建议 |
| --- | --- | --- |
| `standard` | 现代包（`cn`） | 均衡的日常预设（`speedType=7`），现代资源包的推荐默认档位。 |
| `s0`、`s1`、`s2`、`s3`、`s4`、`s5`、`infinite`、`s8` | 现代包（`cn`） | 完整的现代速度频道集合：`s0`–`s3` 为核心递增档位（`speedType=3,0,1,2`），`s4`（`4`）与 `s5`（`5`）对应快照专用基准，`infinite`（`6`）是超长氮气特殊档，`s8`（`8`）对应 S8 频道。 |
| `rookie`、`beginner`、`l3`、`l2`、`l1`、`pro` | 经典包（`cn-retro` / `kr-retro`） | 六档经典怀旧驾照系列（`speedType=0..5`，按 `rookie`、`beginner`、`l3`、`l2`、`l1`、`pro` 递增）。经典包会按地区自动解析：韩服资源包使用 `kr-retro`，其余使用 `cn-retro`。 |
| 省略 | 自动 | OpenKart 从本地资源包中自动选择合适的等级。 |

具体的最高速度、加速度和操控数值由速度频道基准与本地资源包的车辆调校数据共同决定。经典 P872 资源包还会为经典驾照档位 `1`–`4`（`beginner`、`l3`、`l2`、`l1`）叠加内置的 P872 怀旧计时赛原厂数值表；更晚期的怀旧表（如 P1141/P1616/P2626）未内置，被请求时会显式报错。如果你请求的等级在当前资源包中不可用，OpenKart 会列出支持的取值并以非零状态码退出。由于 `--speed` 会覆盖 `defaults.speed`，你可以在 YAML 中保留常用等级，只在单次比赛中切换：

```sh
openkart run --speed s2
openkart run --speed rookie --mode time-attack
```

## 比赛模式

通过 `defaults.mode` 或 `--mode <MODE>` 设置模式（不区分大小写）。默认值为 `time-attack`。

| 模式 | 状态 | 说明 |
| --- | --- | --- |
| `time-attack` | 支持 | 单人计时赛，关注单圈和分段用时，不使用道具。 |
| `infinite-boost` | 支持 | 单人无限加速玩法（仅将 `driftMaxGauge` 设为 `1`，保留原版加速时长与其他调校）。 |
| `speed-solo` | 拒绝（未实现） | 配置/CLI 可解析，但在单人竞速对手与规则（及 RP 模式）接入前会在启动时拒绝。 |
| `speed-team` | 拒绝（未实现） | 配置/CLI 可解析，但在团队竞速规则接入前会在启动时拒绝。 |
| `item-solo` | 拒绝（未实现） | 配置/CLI 可解析，但在道具/福不福规则接入前会在启动时拒绝。 |
| `item-team` | 拒绝（未实现） | 配置/CLI 可解析，但在团队道具/福不福规则接入前会在启动时拒绝。 |

## 幽灵

幽灵回放已接入原生运行时：

| 取值 | 状态 | 含义 |
| --- | --- | --- |
| `off` | 支持 | 不使用幽灵（内置默认值）。 |
| `best` | 支持 | 按资源包布局、赛道、速度等级、圈数和比赛模式读取本地最佳记录。在 600 秒录像上限内完赛并刷新最好成绩时，保存到 `~/.openkart/ghosts/<pack-layout>/<track>/<speed>/<laps>/<mode>/best.ksv`。可用 `OPENKART_GHOST_DIR` 覆盖存档根目录。 |
| `<PATH.ksv>` | 支持 | 回放半透明幽灵卡丁车和小地图标记。文件缺失、格式无效或比赛信息不匹配时，错误会包含文件路径。 |

旧版 KSV 仍可通过显式文件路径回放。录像中包含赛道或速度等级时，OpenKart 会核对相应字段。旧目录中的存档可继续用显式路径打开。当前最佳记录库要求完整的比赛标识。

`--ghost off` 只关闭回放。桌面比赛默认 `--records local`，符合规则时仍会读写最佳成绩。用 `--records off` 禁止读写本地纪录，此时不能用 `--ghost best`。无头脚本和截图默认关闭纪录，显式选择 `local` 时只读。`--records-dir DIR` 优先于 `OPENKART_GHOST_DIR`。

幽灵回放每帧按当前比赛 `elapsed_ms` 采样录像中的位置、朝向、车轮转向/转速与动画状态。`--ghost off` 可以在本次运行中覆盖配置文件中的幽灵设置。

## 为什么圈数不写入 `config.yaml`

圈数故意**不**属于 YAML 配置结构。每个赛道资源本身已经包含作者设定的比赛长度，因此 OpenKart 在加载赛道时会直接从赛道文件读取圈数，只有在赛道没有提供时才回退到 `3`。把圈数放在 `config.yaml` 之外可以让配置保持可移植：切换赛道时不需要修改配置，并且默认尊重赛道自身的圈数设置。

如果需要一次性指定自定义圈数，可以使用仅限命令行的覆盖参数：

```sh
openkart run --laps 5
```

`--laps` 接受大于等于 `1` 的整数。由于它不是 YAML 键，请勿在新配置文件中添加 `defaults.laps` 或顶层 `laps`；请改用 `--laps`。

## 可直接复制的模板

可以把下面任意一份保存为 `~/.openkart/config.yaml`（或者通过 `--config` 传入）。请把 `/path/to/Data` 和资源选择器替换为通过 `openkart list` 得到的值。

### 方向键配置

```yaml
# ~/.openkart/config.yaml — 方向键驾驶，Shift 漂移，Ctrl 加速，R 重开
client: /path/to/Data

defaults:
  track: your_track_id
  kart: your_kart_id
  character: your_character_id
  speed: standard
  mode: time-attack
  ghost: off

video:
  width: 1280
  height: 720
  fullscreen: false
  antialiasing: off
  boost_blur: false
  adaptive_fov: false

audio:
  bgm_enabled: true
  bgm_volume: 1.0
  fx_enabled: true
  fx_volume: 1.0
  road_sound: false

controls:
  active: arrows
  profiles:
    arrows:
      accelerate: Up
      brake: Down
      left: Left
      right: Right
      drift: [ShiftLeft, ShiftRight]
      boost: [ControlLeft, ControlRight]
      reset: R
```

### WASD 配置

```yaml
# ~/.openkart/config.yaml — W/A/S/D 驾驶，空格加速，Shift 漂移
client: /path/to/Data

defaults:
  track: your_track_id
  kart: your_kart_id
  character: your_character_id
  speed: standard
  mode: time-attack
  ghost: off

video:
  width: 1280
  height: 720
  fullscreen: false
  antialiasing: off
  boost_blur: false
  adaptive_fov: false

audio:
  bgm_enabled: true
  bgm_volume: 1.0
  fx_enabled: true
  fx_volume: 1.0
  road_sound: false

controls:
  active: wasd
  profiles:
    wasd:
      accelerate: W
      brake: S
      left: A
      right: D
      drift: Shift
      boost: Space
      reset: R
```

### 多配置模板

可以在 `controls.profiles` 下保留任意多个命名配置，用 `controls.active` 切换持久设置，或者用 `--controls <PROFILE>` 为单次运行切换：

```yaml
# ~/.openkart/config.yaml — 三套配置，默认启用 WASD
client: /path/to/Data

defaults:
  track: your_track_id
  kart: your_kart_id
  character: your_character_id
  speed: standard
  mode: time-attack
  ghost: off

video:
  width: 1280
  height: 720
  fullscreen: false
  antialiasing: off
  boost_blur: false
  adaptive_fov: false

audio:
  bgm_enabled: true
  bgm_volume: 1.0
  fx_enabled: true
  fx_volume: 1.0
  road_sound: false

controls:
  active: wasd
  profiles:
    arrows:
      accelerate: Up
      brake: Down
      left: Left
      right: Right
      drift: Shift
      boost: Ctrl
      reset: R
    wasd:
      accelerate: W
      brake: S
      left: A
      right: D
      drift: Shift
      boost: Space
      reset: R
    left_handed:
      accelerate: I
      brake: K
      left: J
      right: L
      drift: [LShift, RShift]
      boost: Space
      reset: O
```

```sh
# 不修改配置文件，临时用方向键配置跑一场
openkart run --controls arrows

# 用左手配置跑一场；如需持久生效，请修改 YAML 中的 controls.active
openkart run --controls left_handed
```

## 校验与故障排查

- 配置错误会带上配置文件路径，方便定位出错的行。运行 `openkart config show` 可以查看生效的配置路径和解析后的取值。
- `video.width` 和 `video.height` 必须大于 0。
- `audio.bgm_volume` 和 `audio.fx_volume` 必须是 `0.0` 到 `1.0` 之间的有限数值；开关为 `false` 或音量为 `0.0` 都是合法的静音设置。
- `video.antialiasing` 可以是 `off`、`fxaa` 或 `smaa`。
- `defaults.speed`、`defaults.mode` 和 `--controls` 必须指向受支持的值或配置；非法取值会以非零状态码退出并给出说明。
- `--ticks` 必须配合 `--headless` 使用；`--screenshot` 与 `--headless` 不能同时使用。
- 格式错误的 YAML（缩进错误、列表未闭合、使用 Tab 等）会被拒绝，并附带文件路径和解析器位置。
- 如果选择器匹配不到任何本地资源，请参阅[资源缺失故障排查](getting-started.zh-CN.md#6-资源缺失故障排查)。

所有命令行参数和退出码见 [CLI 参考](../docs/cli/reference.md)。
