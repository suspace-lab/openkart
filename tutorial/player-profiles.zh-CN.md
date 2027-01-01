# 玩家配置

[English](player-profiles.md) | **简体中文**

## 新建档案，先试一局

YAML 配置选择默认档案。档案保存当前车型、角色、随身装备和成绩。配套车库按车型保存车牌、配件和成长。先[设置资源目录](getting-started.zh-CN.md#3-发现本地资源包)。
查出车和角色的完整 ID，把它们分别填到 KART 和 DRIVER。

```sh
openkart list karts
openkart list characters
openkart profile init player.json --kart KART --character DRIVER
openkart profile show player.json
openkart run --dry-run --profile player.json
```

`profile init` 会创建文件，已有档案时跳过这一步。对比 `profile show` 的内容和
预检返回的 `race.profile`。确认匹配后，运行 `openkart run --profile player.json`。
这次选择不会切换默认档案。下一步可以[换装](#车辆外观)或[改车](#车辆改装)。

## 设为默认档案

在已有配置中切档，先运行 `openkart profile use --profile player.json --dry-run` 预览，去掉 `--dry-run` 后生效。命令会验证档案和已有车库，再把档案绝对路径写入配置。`openkart profile use --clear` 只解除默认引用。其他键和注释保持原样。无法安全编辑时请手动修改下面的顶层键。YAML 中的相对路径以配置文件所在目录为准。首次创建配置也可以用 `openkart config init --client DATA --profile player.json`。

```yaml
profile: player.json
```

## 文件和优先级

```json
{
  "format": "openkart.profile/1",
  "nickname": "小白",
  "kart": "KART",
  "character": "DRIVER",
  "equipment": {"colorId":"PAINT", "skidMarkId":"MARK"}
}
```

喷漆和胎印随玩家保存。默认档案旁的 `garage.json` 只保存已改装车辆。自定义档案 `player.json` 对应 `player.json.garage.json`。备份档案时一起保存已有车库。原厂车明确指定的行号保存在当前档案中。编辑旧档案时会迁移内置改装，完全相同的键以车库记录为准。不同旧名称指向同一车型且改装冲突时，编辑会停止。`profile show` 会展示合并结果。

```json
{
  "KART": {
    "equipment": {
      "plateId": "PLATE"
    }
  }
}
```

用 `openkart profile edit --profile player.json --nickname "小白"` 保存昵称，传入 `""` 可以清除。
本地比赛的单局 `--nickname` 优先于档案，两者都没填时显示 `openkart`。分享码不含昵称。
直连房间使用房主提供的名单，空昵称按席位显示为 `Player 1`、`Player 2` 等。

保存时只要求 `format`。启用 profile 后，合并完仍缺车辆或角色会阻止开跑。可以用 `--kart`、`--character`、YAML 默认值或对应装备行补齐。赛道沿用原有默认逻辑。未启用 profile 的旧命令仍可自动选车和角色。

- `kart` 和 `character` 接受准确的资源键或显示名。车型对应多行时用 `equipment.kartItemId` 指定。性能改装和宠物可自动匹配唯一车行。
- 可选整数 `riderColor` 只改变角色颜色，`equipment.colorId` 同时影响车和角色。命令行 `--rider-color` 优先。
- `equipment` 支持[完整装备字段](../docs/gameplay/race-equipment.md#loadout-fields)，包括各代改装、宠物、服饰、贴花、车牌、尾灯和特效。名字喷漆 `ridColorId`、必杀技 `specialKitId` 和奖励卡 `rpLucciBonusId` 可保存。昵称喷漆用于赛中和领奖台名牌。奖励卡只加成房间提供的基础奖励。普通比赛不会触发必杀技，当前没有 AI 组队或 Boss 赛的必杀技库存与施放流程。
- `stockExceed: true` 清除下层配置继承来的换型，省略则继承。同一文件中不能同时设置 `equipment.exceed`。

从高到低依次为本次运行的快捷参数、`--race-equipment`、所选 profile、YAML 的 `loadout.byKart` 和 `loadout.default`。每个装备字段整体替换，尾灯与涂装各自的不同代际互斥。换车时保留随身装备，按车型读取改装。`--profile FILE` 替换默认文件，`--no-profile` 跳过默认文件，`--no-loadout-defaults` 跳过 YAML 的两层装备。

## 编辑和预检

```sh
openkart profile init converted.json --race-equipment legacy.json
openkart profile show player.json
openkart profile edit --profile player.json --set 'character="DRIVER"' --set 'equipment.plateId="PLATE"'
openkart profile edit --profile player.json --unset equipment.plateId
openkart run --dry-run --profile player.json --ghost off --track TRACK
```

`init` 不会覆盖已有文件。修改已有档案请用 `profile edit`。`--set` 接受 JSON 值，复杂对象请按所用终端的规则加引号。`--unset` 恢复继承。校验通过后分别原子写入有变化的文件。`show` 和 `run --dry-run` 省略路径会读取默认配置。`run --dry-run` 启动相同的模拟逻辑，不驾驶也不读取或保存个人成绩，输出合并结果、官方个人最佳成绩资格和运行选项。强化、部件和飞宠均可保存个人最佳成绩和幽灵。比赛摘要中的 `race_metadata` 记录本次配装及性能改装标志 `performanceModified`。

[驾驶时代](../docs/gameplay/driving-eras.zh-CN.md) 默认由 `auto` 随速度档选择。跨时代对照时可用 `openkart run --dry-run --profile player.json --speed s1 --era modern` 预检。分享码中的 `auto` 会随速度档调整，用 `--era auto` 可取消分享码中固定的时代。

## 车辆外观

`run`、`profile edit` 共用 `--skid-mark`、`--exhaust`、`--tail-light`、`--wrap`、`--color`、`--plate`、`--decal`。喷漆同时影响车辆和角色。只想临时试装就用 `run`。

运行选项放在显式命令之后。只有省略子命令时才能使用根简写。换车请显式指定车辆。纯外观修改保留继承关系，同值不重写文件。预览不询问、不读写选择记忆，歧义时请传精确 ID。

```sh
openkart tune show --kart KART --section appearance
openkart profile edit --profile player.json --character DRIVER --tail-light LAMP --wrap WRAP
openkart profile edit --profile player.json --skid-mark MARK --exhaust EFFECT --dry-run
openkart run --dry-run --profile player.json --ghost best
```

用本机 ID、名称或中文关键词替换占位符。查询按车辆代际筛选，写入前再检查槽位、挂点和资源。多项匹配时请传准确 ID。编辑时自动选择对应代际的尾灯和车膜字段，替换另一代的选择。

`profile edit` 只用 `--set PATH=JSON` 时仍可离线操作。加外观参数时需配置客户端或传 `--client`，先应用字段再应用外观参数，校验成功才保存。用 `profile edit --unset` 移除具体字段以恢复继承。纯外观保留官方 PB 资格，可用 `--ghost best`。请用 `run --dry-run` 核对叠加 YAML 后的实际结果。

## 车辆改装

先查当前车的能力。下面两条修改命令针对不同车型，按实际情况选用。

```sh
openkart tune show --kart KART
openkart tune show --kart KART --section skills --json
openkart profile edit --profile player.json --tunes KEY_A,KEY_B,KEY_C --tier max
openkart profile edit --profile player.json --wrap WRAP --parts top --level max --research all --skills SKILL_A,SKILL_B,SKILL_C --points max --exceed stock
openkart run --profile player.json --ghost off
```

两条子命令都支持 `--client`、`--region`、`--kart` 和 `--kart-item-id`。用 `--section tunes|skills|parts|exceed|appearance` 查看详情。粒子与性能加点项目可用 ID、效果键、本地名称或唯一子串。单项后加 `=N` 指定档位或点数，默认取最高可用档。`--level max` 只给出预算，不自动分配性能点。首次选择时推导研究行，后续修改沿用原研究。`--parts top` 要求四槽全部开放，按品级和档位选择本机有商品且有参数的可用部件。`--exceed stock` 保留原车类型。本机类型表只包含部分驾驶参数，因此不自动换型，仍可使用完整的旧版显式字段。

`profile edit` 可加 `--dry-run` 预览，或用 `--reset-performance` 先清除文件中的性能改装及依赖旧代成长的涂装槽，保留独立外观。命令会在关闭幽灵的条件下验证选择，写回本包的装备 ID 与分配结果。正式比赛前请用实际运行参数和 YAML 默认值再次预检。

## 复制刚跑完的比赛

结算和音乐结束后按 **C**，窗口标题会确认已复制 `openkart run --share TOKEN`。剪贴板失败时可从终端复制。需要应用持有剪贴板的桌面环境请在退出前粘贴。

可用 `openkart share decode TOKEN` 检查内容。令牌是 URL 安全的 Base64 JSON，任何拿到令牌的人都能读取。内容包括本场生效的 profile（含手填的 Exceed 字段）、赛道、圈数、速度、时代、模式、区服。不会附带本机路径、录像文件、成绩、按键、画面或声音配置。文件幽灵会转为关闭，外置原车数据需自行在本机指定。接收者需要兼容的资源包，复跑使用自己的客户端，跳过自己的默认 profile 和 YAML 装备，仍可用运行参数覆盖。

## 离线自动化

用 `openkart schema --json` 查看命令索引，用
`openkart schema --command api.profile.patch --json` 查看补丁字段和类型。
将 `PROFILE` 和 `CFG` 设为已有目录下两个不同的绝对路径，把 `PACK` 换成资源目录。
以下命令可离线创建部分档案和 YAML，使用指定的配置、档案及其配套车库，不打开资源包或读取历史选择。

```sh
printf '%s\n' '{"format":"openkart.profile/1"}' |
  openkart api profile create --profile "$PROFILE" --input -
printf '%s\n' '{"client":"PACK","region":"auto"}' |
  openkart api config create --config "$CFG" --input -
openkart api profile read --profile "$PROFILE"
openkart api config read --config "$CFG"
openkart api config set-profile --config "$CFG" --profile "$PROFILE" --dry-run
```

创建不覆盖已有文件。配置输入可用 YAML 或 JSON，须提供 `region` 和一个非空路径（`client` 或 `content`）。
只保存明确给出的设置。配置的 `revision` 只覆盖 YAML，读取配置时不追踪引用。档案的 `revision` 同时覆盖档案和车库。
切档时验证档案和已有车库，仅修改顶层 `profile` 为绝对路径。把预览中的 `revision` 赋给 `REV`，
将 `--dry-run` 换成 `--if-revision "$REV"` 即可提交。解除引用时把 `--profile "$PROFILE"`
换成 `--clear` 并重新预览。遇到不能无损修改的复杂 YAML 请手动编辑。

修改已有档案时，将以下 JSON 存入 `patch.json`。用 `set` 设置字符串选择器，用 `unset` 清除着色覆盖。
两项都要提供，至少一项非空。字段使用规范顶层名称或 `equipment.FIELD`，整项替换，禁止重复、别名、
空值赋值和修改格式。设置 `kart` 时自动读取目标车的改装，可同时指定匹配的 `equipment.kartItemId`。灯、涂装和原车 Exceed 冲突也须同时解除。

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
旧命令保持原有输出。详见[机器协议](../docs/cli/reference.md#offline-machine-protocol)。

## 直接改档与本地目录

```sh
openkart profile edit --profile "$PROFILE" --unset riderColor --set 'character="DRIVER"' --dry-run
openkart profile edit --config "$CFG" --default-profile --plate "$QUERY" --dry-run --explain --json
openkart api catalog pack --client "$PACK" --region "$REGION"
openkart api catalog list --client "$PACK" --region "$REGION" --kind karts --search "$QUERY"
openkart api catalog export --client "$PACK" --region "$REGION" --kind tracks --kind karts --kind characters
openkart api catalog tuning --client "$PACK" --region "$REGION" --kart-id "$KART" --kart-item-id "$ROW" --section skills
openkart api tune compile --client "$PACK" --region "$REGION" --input intent.json
```

`profile edit` 编辑一个已有档案，可能同时更新配套车库。指定 `--profile FILE` 或用 `--default-profile` 明确选择 YAML 默认档。
可重复传入 `--set PATH=JSON` 和 `--unset PATH`，不能重复操作同一字段或与快捷项冲突。纯字段操作不传包参数。
`--dry-run` 不创建文件、不读写选择记忆。`--explain` 显示上下文和补丁，省略预览时仍会提交。
用 `--json` 取得预览的 `revision`，将 `--dry-run` 换成 `--if-revision "$REV"` 一次提交整组修改。
冲突后重读。不会改写 YAML、启动比赛或读取成绩。

`--kart`、`--character` 和七项外观 `--skid-mark`、`--exhaust`、`--tail-light`、`--wrap`、
`--color`、`--plate`、`--decal` 支持中文关键词、全半角及大小写归一。加 `-id` 后缀使用目录精确引用。
`--rider-color` 直接接数值。最高等级并列时返回最多五个候选，核对 `hintArgv` 后替换有歧义的选项。
`--kart-item-id` 明确选择车辆行，必须与车型一致。只改外观时可借用默认车型，不写死继承。

性能快捷项包括 `--tunes KEY[=TIER],...` 与可选 `--tier`、`--parts top` 或 `--parts SLOT=ID,...`、
`--level`（数字或 `max`）、`--research`（数字或 `all`）、`--skills KEY[=POINTS],...` 与可选
`--points`、`--exceed stock`。未填等级和点数默认取最高可用值，仍需满足预算。
单独用 `--reset-performance` 清除性能和旧涂装槽，保留独立外观。

目录和编译原语都要求明确的地区（`cn`、`kr`、`tw`、`en`、`zz`）。每次调用仅输出一个 JSON 对象。
`pack` 一次开包返回实际地区、速度及默认值、桌面单人模式、抽象时代和分类计数。无速度时返回空数组与 null。
具体组合仍须比赛校验。`catalogRevision` 覆盖目录、地区与引擎契约，不能代替整包或改装表校验。
同表重号的装备从计数、列表和导出中排除，见 `warnings`。

`list` 默认 20 项，最多 100 项，按匹配等级和稳定 ID 顺序返回。用 `nextOffset` 续传 `--offset`，
修订号变化须重读。车型的 `kartItemIds` 列出对应车辆行。`export` 必须显式指定种类，可重复传入不同
`--kind`，按传入顺序返回 `groups`。两者均支持 `tracks`、`karts`、`characters`、`equipment`，
只有装备须传 `--category`，精确指定 `counts.equipment` 中一个键。导出默认且最多 4,096 项，
编码后含换行最多 8 MiB，先到截断。单项超限报错。保持地区、查询、顺序和批量大小不变，用
`--cursor` 传回 `nextCursor` 直到 null。收到 `stale_cursor` 后放弃旧批次，从头重建缓存。

`tuning` 返回所选行、实际生效行和指定的 `tunes`、`parts`、`skills`、`exceed` 或 `appearance` 分节。
`compile` 输入的 `schema` 为 `openkart.tune-compile/1`，提供读档返回的 `profile` 对象、字符串 `kartId`、
整数 `kartItemId` 和非空 `changes`。可指定 `tunes`（id、tier 对象数组）、`parts`（槽位到 ID 的映射）、
`level`、`research`、`skills`（id、points 对象数组）、`exceed`（stock），或单独使用 `resetPerformance: true`。
用 `openkart api profile read` 读取当前档案，再用 `openkart api tune compile --client "$PACK" --region "$REGION" --input request.json` 跨车编译。两步默认使用当前启用的档案，可用 `--config YAML` 选择配置。指定其他档案时两步都加 `--profile FILE`，它优先于配置。`tune show` 也支持指定档案。未选车时也会查询当前车库，没有启用档案时可新建改装。同车编译未指定档案和配置时只用内联数据。回放时使用编译的完整输出或 `profile edit --dry-run --json --explain` 返回的 `explanation.patch`。保留可选的 `kartBindings`，旧车名和行号会映射到同一车型。输入的 `profile` 必须是该档案读回的对象。未指定的成长字段来自目标车。若修订号变化，请重新读档并编译。
用 `schema --command api.tune.compile` 查看类型。校验车辆行、槽位和预算后直接输出含车型和行的补丁，
不写文件。提交给 `api profile patch` 时带上原档修订号。

## 批量配置、计划与录像

用 `openkart schema --protocol openkart.config-patch/1` 查询可写字段。删除键后恢复继承，键位数组整体替换。请使用普通块映射。重复键、锚点、合并键、多文档或新旧显示配置共存会报告行号并保留原文件。

```sh
openkart config set --config "$CFG" --set video.width=1200 --set 'controls.profiles.custom.accelerate=["W","Up"]' --set 'controls.active="custom"' --dry-run --json
openkart api config patch --config "$CFG" --input "$PATCH" --dry-run
openkart api config patch --config "$CFG" --input "$PATCH" --if-revision "$REV"
```

提交时使用同一补丁预览返回的原始 `revision`。比赛规格用 `openkart.race-spec/1`，从本机目录指定精确的 `trackId`、`kartId`、`characterId`，有重名时加 `kartItemId`。可内联档案，幽灵仅接受关闭。计划执行不读取默认配置和个人纪录。资源或规则变动返回 `stale_plan`，需重新生成计划。

```sh
openkart api race plan --client "$PACK" --region "$REGION" --input "$SPEC" > "$PLAN"
openkart api race simulate --client "$PACK" --input "$PLAN" --ticks 300
openkart api race capture --client "$PACK" --input "$PLAN" --screenshot "$NEW_PNG"
openkart run --plan "$PLAN" --client "$PACK"
openkart api share encode --input "$PLAN" | openkart api share decode --input -
openkart api replay inspect --file "$KSV"
openkart api replay sample --file "$KSV" --at-ms 0 --rider 0
```

截图需要桌面设备和未占用的绝对路径。分享解码只返回待验证的规格。录像检查与采样不打开资源包，省略人员文本，区分记录值、推导值和缺失信息。文件上限 8 MiB，解压后 4 MiB，最多 8 名车手、共 65,536 个样本。时长按末帧和时间偏移计算。
