## 先看玩家要做到哪一步

有终端时直接执行，读到结果再决定下一步。只问用法时给命令即可。
默认只操作这一局。未经明确要求，不创建、导出、覆盖或启用档案，不改 YAML、
默认选择或个人纪录，不录制、不代驾。保存失败时不要换个位置另存。

| 玩家请求 | 执行顺序 | 何时停 |
| --- | --- | --- |
| 查图、找车、看配件 | 查目录 | 返回匹配的名字和 ID |
| 检查能不能跑 | 查指定资源 → check | 报告检查结果，不开窗口 |
| 开一局、帮我玩这张图 | 查指定资源 → check → run | 如实报告窗口或进程状态 |
| 无窗口试跑 | 检查通过后给 run 加 `--headless --ticks 400` | 报告实际模拟结果，倒计时也占 ticks |
| 存为默认、改档案 | 读目标 → 预览 → 按授权写入 → 回读 | 核对实际更改 |
| 看录像、故事、联机 | 直接看下方对应章节 | 不套用普通比赛参数 |

### 1. 确定资源位置

优先用玩家给的路径。缺路径时用 `openkart config show` 只读查看已有配置中的资源目录和地区。仍不知道就问玩家，别运行 config init。
只用有权使用的本地资源。每条命令都替换占位符，路径和搜索词作为独立参数传入，
不要把资源名拼成可执行脚本。不要公开分享码、邀请文件或本地路径。

- DATA 指包含 aaa.pk 的 Data 目录。CONTENT 指 Unix 上的静态包目录。二选一，全程保持一致。
- cn 是国服示例。目录 API 要求明确传 cn、kr、tw、en 或 zz。不要传 auto。
- 示例中的 TRACK、KART、CHARACTER 分别换成实际 ID。没指定的选项连同值一起省略。
  不要把示例里的车、地图、装备强加给玩家。

### 2. 按需查名字，拿到 ID

例如“用棉花糖跑森林”，分两次查询。静态包把 `--client DATA` 换成 `--content CONTENT`。

- `openkart api catalog list --client DATA --region cn --kind tracks --search 森林`
- `openkart api catalog list --client DATA --region cn --kind karts --search 棉花糖`
- 指定了角色再查 `openkart api catalog list --client DATA --region cn --kind characters --search QUERY`。

看返回的 items。唯一明确匹配就用 id，保留完整前缀。多个合理候选就列出 name 和 id 让玩家选，
不要默选第一项。若 candidateReason 为 editionSuffixRemoved 且 match 为 null，
这是去掉“限定版”后的建议，需要确认。没有结果时缩短关键词再查，仍无结果就说明缺哪项。
周年车可试“车名20周年”，胎印可试“名称轮胎印”。翻页把 nextOffset 传给 --offset，
保持查询条件和 catalogRevision 不变。

### 3. 先检查，再按请求启动

普通临时比赛先执行这一条。只想“开一局”且没指定资源时可直接用它。

`openkart check --explain --one-shot --client DATA --region cn`

指定了赛道、车、角色时，改用下面第一条。检查失败时读报错并修正对应参数，
别去掉 --one-shot 绕过错误。成功时核对 race、records 和 explanation.desktopVerified。
检查只验证初始化。只要求检查就到此为止。

1. `openkart check --explain --one-shot --client DATA --region cn --track TRACK --kart KART --character CHARACTER`
2. **仅在要求开局且检查通过时**，把 check --explain 换成 run，其余参数原样保留。
   `openkart run --one-shot --client DATA --region cn --track TRACK --kart KART --character CHARACTER`

例如玩家说“只检查”，可以回复“检查通过，使用的是〔实际赛道〕和〔实际车辆〕，未打开窗口。”
不要把返回的 command 直接交给 shell。里面的 DATA 或 CONTENT 仍是占位符。
--one-shot 跳过 YAML、档案、记忆选择、幽灵和个人纪录，不能搭配 --config 或录制。
仅加 --no-profile 和 --no-loadout-defaults 仍会读取 YAML。明确要求沿用存档时，
去掉 --one-shot，另加 `--ghost off --records off`，除非玩家要求记录。
`openkart share make` 生成的分享码不含本地路径和纪录策略。

### 静态包示例（Unix）

散装目录可先用 `openkart content validate CONTENT`。散装和打包目录都可执行下列步骤。
静态包没有装备或调校表，省略车辆行号、配件、等级和宠物。重名时用完整 ID。

- 查询 `openkart list tracks --content CONTENT --region cn --json`
- 检查 `openkart check --explain --one-shot --content CONTENT --region cn`
- 仅当玩家要求无窗口试跑时执行 `openkart run --one-shot --content CONTENT --region cn --headless --ticks 400`

## Data 包换装和改车

车型的 id 传给 --kart。kartItemIds 是该车型对应的数字行号列表，选定一行传给
--kart-item-id。多个行号时先确认。下文的 1603 要换成实际行号。车模可能指车型，也可能是车膜，含义不清先问。
没有独立车模槽。不要按 ID 猜颜色或稀有度。

- 查装备标签 `openkart schema --command api.catalog.list`。每次用一个精确标签，例如
  `openkart api catalog list --client DATA --region cn --kind equipment --category flyingPet`。
  尾焰在 partsBoosterEffect12 下搜“加速器特效”。
- 查兼容槽位 `openkart api catalog tuning --client DATA --region cn --kart-id KART --kart-item-id 1603 --section appearance`。
  看配件用 `openkart tune show --client DATA --region cn --kart KART --kart-item-id 1603 --section parts`。
  查各级点数用 skills。满级只加 --level max，不自动分配技能点或解锁研究。
- 例如本地 CN P3563 确认车型和行号后，给检查和启动两步都加上玩家要求的选项。
  下面只演示检查。旧版本先查 `openkart run --help`，缺少相应参数时用下方计划或装备 JSON。

`openkart check --explain --one-shot --client DATA --region cn --track village_R01 --kart cottonXUN_20year --kart-item-id 1603 --character bazzi --color 1 --skid-mark 3 --exhaust 24 --wrap partsCoating12:17 --flying-pet 130 --parts top --level max`

复杂改装才用 --race-equipment。先查 `openkart schema --protocol openkart.race-equipment/1`。
只传装备对象，不加 schema。配件、成长和每项技能用具名字段。输入可用文件或管道，
单个 - 表示管道，名为 - 的文件写作 ./-。以下是 POSIX 示例，先设置 DATA 为实际路径。
启动时要重新传入相同对象。

```sh
printf '%s\n' '{"kartItemId":1603,"colorId":1,"skidMarkId":3,"flyingPetId":130}' |
  openkart check --one-shot --client "$DATA" --region cn --track village_R01 \
    --kart cottonXUN_20year --character bazzi --race-equipment - --explain
```

宠物或性能改装需要匹配的车辆行号。行号、飞宠、Xun 配件和成长不要同时在 JSON 和
快捷参数里设置。外观参数覆盖 JSON，Xun 配件整组替换。--parts top 在四个已解锁槽位
各取稀有度数字最小、再取等级最高的配件。并列时指定 SLOT=ID。--level max 根据包内
等级预算表取值，保留已有技能和研究，新车从空白开始。其他世代使用各自的装备字段。
飞宠可能被隐藏，静态截图无法证明动态效果。现代包普通无限加速用
`--speed standard --mode infinite-boost`。

## 故事、联机和录制

- 列章节用 `openkart run --client DATA --story list`。玩家能操作终端时可用
  `openkart run --client DATA --story play` 进入交互选关。非交互环境先列出章节让玩家选。
- 直连房间用 `openkart run --client DATA --track TRACK --connect HOST:PORT --invite FILE --pin HEX`。
  使用独立确认的指纹。房间提供规则文件时加 --rules FILE。
- 仅在要求录制时用 `openkart run --client DATA --track TRACK --record FILE --ghost off --records off`。

## 高级用法：严格计划（无需落盘）

普通开局跳过本节。需要可复现计划时，输入是 race-spec，可内嵌 openkart.profile/1。
api tune compile 返回的档案补丁不能当装备或计划。下面的 POSIX 示例用管道在内存中传递
JSON（上限 1 MiB）。请先设置 DATA，按玩家要求替换示例值，包括技能和研究。

```sh
spec='{"schema":"openkart.race-spec/1","trackId":"village_R01","kartId":"cottonXUN_20year","kartItemId":1603,"characterId":"bazzi","ghost":"off","profile":{"format":"openkart.profile/1","equipment":{"colorId":1,"skidMarkId":3,"partsBoosterEffect12Id":24,"partsCoating12Id":17,"flyingPetId":130,"xunParts":{"engine":30,"handle":30,"wheel":30,"booster":30},"xunProgression":{"level":5,"research":1,"skills":[{"id":0,"points":0},{"id":0,"points":0},{"id":0,"points":0}]}}}}'
plan=$(printf '%s\n' "$spec" | openkart api race plan --client "$DATA" --region cn --input -) &&
  printf '%s\n' "$plan" | openkart api race simulate --client "$DATA" --input - --ticks 400
```

仅在上述两步成功且玩家要求开局时，在同一个 shell 里执行：

```sh
printf '%s\n' "$plan" | openkart run --client "$DATA" --plan -
```

--plan 只配一个来源（--client 或 --content），忽略本地设置，禁用纪录和幽灵。
需要文件传递时按下面步骤执行。

1. 用 `openkart api catalog list --client DATA --region cn --kind karts` 查完整 ID 和车辆行号。
2. 按 `openkart schema --protocol openkart.race-spec/1` 构造 SPEC，或用
   `openkart api share decode --input TOKEN_FILE` 解码玩家给的分享码。
   用 `openkart api race plan --client DATA --region cn --input SPEC` 在本地验证。
3. 把完整输出作为 PLAN，传给 `openkart api race simulate --client DATA --input PLAN --ticks 300`。
   需要启动时用 `openkart run --client DATA --plan PLAN`。遇到 stale_plan 重新查询和生成。
   报告 outcome 和警告。tickLimit 只表示到了模拟步数上限。
4. 比赛截图查 `openkart schema --command api.race.capture`，单资源预览查
   `openkart schema --command api.render.preview`。用新的 PNG 绝对路径并核对实际文件。

## 保存设置或档案

仅在明确要求持久化时操作。用 `openkart config path` 定位配置，`openkart profile show`
查看已存档案。创建、导出、覆盖或切换前确认目标。`openkart config set` 仅支持
api.config.patch 列出的键。修改已有 YAML 的 client 或 region 需要先审阅改动。
`openkart config init --client DATA` 只用于新建配置。

1. 用绝对路径读取 `openkart api profile read --profile FILE` 或
   `openkart api config read --config FILE`，记下 revision。按
   `openkart schema --command api.profile.patch` 或 `openkart schema --command api.config.patch`
   准备补丁。车库选择可按 `openkart schema --command api.tune.compile` 生成补丁。
2. 预览 `openkart api profile patch --profile FILE --input PATCH --dry-run`。
   核对差异和版本。获授权后用同一补丁写入
   `openkart api profile patch --profile FILE --input PATCH --if-revision REV`。
3. 核对 changed、committed 和实际文件。冲突、丢失输出或报错但 committed 为 true 时，
   先回读再决定是否重试。离线校验后用 `openkart check --profile FILE` 检查资源兼容性。

## 回放和集成

先用 `openkart api replay inspect --file FILE` 离线查看 KSV。车手序号从 0 开始，
时间单位为毫秒。要求播放时用 `openkart replay play FILE --client DATA`。
托管控制查 `openkart schema --command session`。事件与 GPU 预览需要独立传输通道。
详见同版本的 `docs/session.md`、`docs/preview.md` 和 `docs/cli-reference.md`。

## 命令报错或找不到程序时

Prefer openkart.cli/1 commands for automation. Parse one JSON value on stdout
on success. On failure read openkart.error/1 on stderr and check exitCode
and code. Legacy commands have individual stream contracts.

If `openkart` is missing from `PATH`, first check the one-click install path:
`$HOME/.local/bin/openkart` on macOS/Linux or
`%LOCALAPPDATA%\OpenKart\bin\openkart.exe` on Windows. Check
`OPENKART_INSTALL_DIR` instead when set. Windows `install.ps1` adds the
directory to the user `PATH` (open a new terminal); POSIX `install.sh` only
prints a `PATH` hint, so add it to `PATH` and reopen the terminal or export it
in the current shell.

Use `openkart schema` for the installed command index. Inspect just the
relevant dotted path, e.g. `openkart schema --command api.race.plan`.
Use `openkart --help` and subcommand help for player options. Replace
example paths, IDs and the example region `cn` with local values.
