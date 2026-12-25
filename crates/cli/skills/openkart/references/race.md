## 临时比赛

### “帮我开一局”或“只检查，别启动”

假设 `openkart config show` 返回 `client: /games/Data` 和 `region: auto`。
用实际路径替换示例，没指定车和图就省略这些选项。

1. `openkart check --explain --one-shot --client /games/Data --region auto`
2. 失败就按 [排错](troubleshooting.md) 处理。成功时核对 race.track、race.profile.kart、
   records 和 explanation.desktopVerified。例如 records 为 off、desktopVerified 为 false，
   表示只验证了初始化。**只要求检查就停**，回复实际赛道和车，说明没开窗口。
3. 要求开局且检查通过才执行 `openkart run --one-shot --client /games/Data --region auto`。
   桌面进程可能一直运行。启动后不要因没有立即退出就再开一个窗口。

### 指定赛道、车和角色

先从 [目录](catalog.md) 取 ID。保留玩家指定的比赛选项，没指定的选项和值一起省略。

1. `openkart check --explain --one-shot --client DATA --region cn --track TRACK --kart KART --character CHARACTER`
2. **仅在要求开局且检查通过时**，把 check --explain 换成 run，保留相同的赛道、车辆、角色、模式、圈数和装备。
   `openkart run --one-shot --client DATA --region cn --track TRACK --kart KART --character CHARACTER`

### 先分清哪些参数能带进检查

- 圈数（--laps）、模式、速度和装备在 check、run 两步都加。
- 现代包普通无限加速两步都加 `--speed standard --mode infinite-boost`。--speed infinite 是加长加速。
- --local-player、--headless、--ticks、--vsync、--screenshot 和 --connect 都不能给 check。
  截图看 [高级操作](advanced.md)，直连看 [联机](multiplayer.md)，两者都不能加 --one-shot。

“我要同屏双人”需要桌面键盘、计时赛和第二个发车位。只说“双人”且不清楚是同屏还是联网时先问。

1. `openkart check --explain --one-shot --client /games/Data --region auto --mode time-attack`
2. 成功后 `openkart run --one-shot --client /games/Data --region auto --mode time-attack --local-player`。
   初始化成功无法证明有第二个车位。不要与无窗口、故事、直连或无限加速混用。

### “用 Pebble 无窗口试跑，普通无限加速”

示例静态包位于 /games/Pack。即使包里只有一辆车，也要明确带上玩家指定的车型。
下例没有指定圈数。玩家说了圈数时，把它转为数字，在下面第 2 和第 3 步都加上 --laps 和该数字。
执行 run 前核对 race.laps 与玩家要求一致，不一致就修正并重新检查。

1. `openkart list karts --content /games/Pack --region auto --search Pebble --json`
   → 假设唯一匹配为 demo.pebble/pebble。
2. `openkart check --explain --one-shot --content /games/Pack --region auto --kart demo.pebble/pebble --speed standard --mode infinite-boost`
3. 仅在这组参数检查通过后执行
   `openkart run --one-shot --content /games/Pack --region auto --kart demo.pebble/pebble --speed standard --mode infinite-boost --headless --ticks 400`。

倒计时也占 ticks。例如 outcome 为 tick_limit、completed_laps 为 0，就回复“已模拟 400 步，
实际完成零圈”。无输入时延长模拟也不保证能完赛。

### 临时比赛和存档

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

### 故事模式

列章节用 `openkart run --client DATA --story list`。玩家能操作终端时可用
`openkart run --client DATA --story play` 进入交互选关。非交互环境先列出章节让玩家选。
