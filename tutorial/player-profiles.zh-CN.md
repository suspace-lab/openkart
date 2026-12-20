# 玩家配置

[English](player-profiles.md) | **简体中文**

一份 JSON 就能保存车辆、角色、喷漆、装备和改装。先[配置本地客户端](configuration.zh-CN.md)，再用查询结果替换下面的大写占位符。

```sh
openkart list karts
openkart list characters
openkart list equipment color
openkart list skid-marks
openkart profile init player.json --kart KART --character DRIVER
openkart profile set player.json --color PAINT --skid-mark MARK
openkart profile check player.json
openkart run --profile player.json
```

在已有配置中切档，先运行 `openkart profile use --profile player.json --dry-run` 预览，去掉 `--dry-run` 后生效。命令会验证档案并写入绝对路径。`openkart profile use --clear` 只解除默认引用。其他键和注释保持原样。无法安全编辑时请手动修改下面的顶层键。YAML 中的相对路径以配置文件所在目录为准。首次创建配置也可以用 `openkart config init --client DATA --profile player.json`。

```yaml
profile: player.json
```

## 文件和优先级

```json
{
  "format": "openkart.profile/1",
  "kart": "KART",
  "character": "DRIVER",
  "equipment": {
    "colorId": "PAINT",
    "skidMarkId": "MARK"
  }
}
```

保存时只要求 `format`。启用 profile 后，合并完仍缺车辆或角色会阻止开跑。可以用 `--kart`、`--character`、YAML 默认值或对应装备行补齐。赛道沿用原有默认逻辑。未启用 profile 的旧命令仍可自动选车和角色。

- `kart` 和 `character` 接受准确的资源键或显示名。车型对应多行时用 `equipment.kartItemId` 指定。性能改装和宠物可自动匹配唯一车行。
- 可选整数 `riderColor` 只改变角色颜色，`equipment.colorId` 同时影响车和角色。命令行 `--rider-color` 优先。
- `equipment` 支持[完整装备字段](../docs/race-equipment.md#loadout-fields)，包括各代改装、宠物、服饰、贴花、车牌、尾灯和特效。名字喷漆 `ridColorId`、必杀技 `specialKitId` 和奖励卡 `rpLucciBonusId` 可保存。单人竞速缺少名字显示、道具赛或奖励结算逻辑，带这些字段会明确报错。
- `stockExceed: true` 清除下层配置继承来的换型，省略则继承。同一文件中不能同时设置 `equipment.exceed`。

从高到低依次为本次运行的快捷参数、`--race-equipment`、所选 profile、YAML 的 `loadout.byKart` 和 `loadout.default`。每个装备字段整体替换，尾灯与涂装各自的不同代际互斥。换车时保留其他槽位并重新校验兼容性。`--profile FILE` 替换默认文件，`--no-profile` 跳过默认文件，`--no-loadout-defaults` 跳过 YAML 的两层装备。

## 编辑和预检

```sh
openkart profile init converted.json --race-equipment legacy.json
openkart profile show player.json
openkart profile set player.json character=DRIVER equipment.plateId=PLATE
openkart profile unset player.json plateId
openkart profile check player.json --ghost off --track TRACK
```

`init` 只有加 `--force` 才会覆盖文件。`set` 接受字符串或 JSON 值，复杂对象请按所用终端的规则加引号。`unset` 恢复继承。编辑通过格式校验后原子写入。`show` 和 `check` 省略路径会读取默认配置。`check` 启动相同的模拟逻辑，不驾驶也不保存成绩，输出合并结果、幽灵限制、官方个人最佳成绩资格和启动命令。显式构建要求 `--ghost off`。改变物理的装备禁写官方纪录，纯外观保留资格。

用 `openkart profile check player.json --era modern` 预检[驾驶时代](../README.zh-CN.md#驾驶时代)。分享码会保留时代。单局指定时代可用 `openkart run --era modern` 或简写 `openkart --era modern`，默认值为 `peak`。

## 车辆外观

`run`、`profile set` 和 `tune set` 共用 `--skid-mark`、`--exhaust`、`--tail-light`、`--wrap`、`--color`、`--plate`、`--decal`。喷漆同时影响车辆和角色。只想临时试装就用 `run`。

运行选项放在显式命令之后。只有省略子命令时才能使用根简写。空的 `tune set` 会报错，换车请显式指定车辆。纯外观修改保留继承关系，同值不重写文件。预览不询问、不读写选择记忆，歧义时请传精确 ID。只有编辑成功后才保存已确认的选择。

```sh
openkart tune show --kart KART --section appearance
openkart profile set player.json character=DRIVER --tail-light LAMP --wrap WRAP
openkart tune set player.json --skid-mark MARK --exhaust EFFECT --dry-run
openkart profile check player.json --ghost best
```

用本机 ID、名称或中文关键词替换占位符。查询按车辆代际筛选，写入前再检查槽位、挂点和资源。多项匹配时在终端选择，非交互环境请传准确 ID。`--bypass-param-confirm` 只跳过最后确认。编辑时自动选择对应代际的尾灯和车膜字段，替换另一代的选择。

`profile set` 只用 `字段=值` 时仍可离线操作。加外观参数时需配置客户端或传 `--client`，先应用字段再应用外观参数，校验成功才保存。用 `profile unset` 移除具体字段以恢复继承。纯外观保留官方 PB 资格，可用 `--ghost best`。请用 `profile check` 核对叠加 YAML 后的实际结果。

## 改装同一个文件

先查当前车的能力。下面两条修改命令针对不同车型，按实际情况选用。

```sh
openkart tune show --kart KART
openkart tune show --kart KART --section skills --json
openkart tune set player.json --tunes KEY_A,KEY_B,KEY_C --tier max
openkart tune set player.json --wrap WRAP --parts top --level max --research all --skills SKILL_A,SKILL_B,SKILL_C --points max --exceed stock
openkart run --profile player.json --ghost off
```

两条子命令都支持 `--client`、`--region`、`--kart` 和 `--kart-item-id`。用 `--section tunes|skills|parts|exceed|appearance` 查看详情。粒子与技能可用 ID、效果键、本地名称或唯一子串。单项后加 `=N` 指定档位或点数，默认取最高可用档。`--level max` 只给出预算，不自动分配技能。首次选择时推导研究行，后续修改沿用原研究。`--parts top` 要求四槽全部开放，按品级和档位选择本机有商品且有参数的可用部件。`--exceed stock` 保留原车类型。本机类型表只包含部分驾驶参数，因此不自动换型，仍可使用完整的旧版显式字段。

`set` 可加 `--dry-run` 预览，或用 `--reset` 先清除文件中的性能改装及依赖旧代成长的涂装槽，保留独立外观。命令会在关闭幽灵的条件下验证选择，写回本包的装备 ID 与分配结果。正式比赛前请用实际运行参数和 YAML 默认值再次预检。

## 复制刚跑完的比赛

结算和音乐结束后按 **C**，窗口标题会确认已复制 `openkart run --share TOKEN`。剪贴板失败时可从终端复制。需要应用持有剪贴板的桌面环境请在退出前粘贴。

可用 `openkart profile decode TOKEN` 检查内容。令牌是 URL 安全的 Base64 JSON，任何拿到令牌的人都能读取。内容包括本场生效的 profile（含手填的 Exceed 字段）、赛道、圈数、速度、模式、区服和是否使用本地最佳幽灵。不会附带本机路径、录像文件、成绩、按键、画面或声音配置。文件幽灵会转为关闭，外置原车数据需自行在本机指定。接收者需要兼容的资源包，复跑使用自己的客户端，跳过自己的默认 profile 和 YAML 装备，仍可用运行参数覆盖。

## 离线自动化

用 `openkart schema --json` 查看命令索引，用
`openkart schema --command api.profile.patch --json` 查看补丁字段和类型。
将 `PROFILE` 和 `CFG` 设为已有目录下两个不同的绝对路径，把 `PACK` 换成资源目录。
以下命令可离线创建部分档案和 YAML，仅读写显式指定的文件，不打开资源包或读取历史选择。

```sh
printf '%s\n' '{"format":"openkart.profile/1"}' |
  openkart api profile create --profile "$PROFILE" --input -
printf '%s\n' '{"client":"PACK","region":"auto"}' |
  openkart api config create --config "$CFG" --input -
openkart api profile read --profile "$PROFILE"
openkart api config read --config "$CFG"
openkart api config set-profile --config "$CFG" --profile "$PROFILE" --dry-run
```

创建不覆盖已有文件。配置输入可用 YAML 或 JSON，须提供非空 `client` 和 `region`，其余部分按需填写。
只保存明确给出的设置。读取返回原始字节的 `revision`，不追踪配置内的引用。
切档时验证档案，仅修改顶层 `profile` 为绝对路径。把预览中的 `revision` 赋给 `REV`，
将 `--dry-run` 换成 `--if-revision "$REV"` 即可提交。解除引用时把 `--profile "$PROFILE"`
换成 `--clear` 并重新预览。遇到不能无损修改的复杂 YAML 请手动编辑。

修改已有档案时，将以下 JSON 存入 `patch.json`。用 `set` 设置字符串选择器，用 `unset` 清除着色覆盖。
两项都要提供，至少一项非空。字段使用规范顶层名称或 `equipment.FIELD`，整项替换，禁止重复、别名、
空值赋值和修改格式。更换已有绑定行的车型时须显式处理旧行。灯、涂装和原车 Exceed 冲突也须同时解除。

```json
{"schema":"openkart.profile-patch/1","set":{"character":"DRIVER"},"unset":["riderColor"]}
```

```sh
openkart api profile patch --profile "$PROFILE" --input patch.json --dry-run
openkart api profile patch --profile "$PROFILE" --input patch.json --if-revision "$REV"
```

第二条命令使用**本次档案预览**的 `revision`。先检查 `changes`，再提交。
预览不加锁、不写文件。`changed` 表示有差异，`committed` 表示已写入，`resultRevision` 是计划结果的修订号。
同值不重写，过期修订即使同值也会失败。冲突后先重读。文件校验不保证能开跑。

每份文档上限为 1 MiB。`--input -` 要求接入非终端输入并在传完一份文档后关闭。
使用独立普通文件，禁止设备、链接跳转和输入输出硬链接同源。
成功时标准输出只有一个 JSON 值，失败时标准错误只有一个 `openkart.error/1` 对象。
退出码 0 表示成功，1 表示内部错误，2 表示用法错误，3 表示路径缺失或需要管道输入，
4 表示文档无效，5 表示冲突或目标不安全，6 表示读写失败。
旧命令保持原有输出。详见[机器协议](../docs/cli-reference.md#offline-machine-protocol)。
