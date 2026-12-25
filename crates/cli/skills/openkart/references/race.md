## 普通比赛只组装一次参数

先执行完整的 `openkart run --dry-run --one-shot --client DATA --region auto`，
把下面选好的参数加在同一条命令里。静态包用 --content 替换 --client。
只预检时不要删除 --dry-run。不要把示例路径、圈数或车型当成默认值。

### 选比赛和运行方式

| 选择 | 参数 | 限制 |
| --- | --- | --- |
| 赛道、车、角色 | --track、--kart、--character | 传 [目录](catalog.md) 中的完整 ID，每个点名的资源都要传 |
| 圈数 | --laps | 把玩家说的圈数转成正整数，与模拟步数分开 |
| 现代包普通无限加速 | --speed standard --mode infinite-boost | --speed infinite 是加长加速 |
| 计时赛 | --mode time-attack | 换模式时保留玩家仍要求的速度 |
| 同屏双人 | --local-player --mode time-attack | 需要桌面键盘和第二个发车位，与无限加速、无窗口、故事、直连互斥 |
| 无窗口 | --headless，指定步数时加 --ticks | 无法录 KSV，不能开同屏。未指定时程序默认 300 步 |
| 临时改装 | [改装](tuning.md) 中的行号和选项 | 静态包不支持改装 |
| 指定档案 | --profile FILE --ghost off --records off | 去掉 --one-shot，核对继承的 YAML 默认值 |
| 录制 | [录像](replay.md) | 要求现场桌面比赛，不能加 --one-shot |

只说“双人”而无法判断同屏还是联网时先问。互斥要求不能自行改成另一种玩法。

### 核对预检结果

成功时 dryRun 为 true。核对 race.track、race.profile.kart、race.profile.character、
race.laps、race.speed、race.mode 和装备，再核对 execution.headless、ticks、
localPlayer、recordRequested。用本轮要求核对，别和示例比。records 为 off 只描述预检，
desktopVerified 为 false 表示未打开窗口。预检不跑模拟步数，也不会写录像。
失败看 [排错](troubleshooting.md)。预检成功且要求开局，原命令只删除 --dry-run。
桌面进程可能持续运行，不要重复开窗口。管道输入需再次传入相同内容。

例如玩家要求同屏计时赛，预检用
`openkart run --dry-run --one-shot --client /games/Data --region auto --mode time-attack --local-player`。
它会检查第二位车手的加入条件，静态包还会校验发车位。不能据此保证画面或键盘正常。

### 无窗口试跑示例

假设静态包位于 /games/Pack，玩家只指定 Pebble 和普通无限加速。
若玩家还指定圈数、角色或步数，预检时就加上，核对相应字段。

1. `openkart list karts --content /games/Pack --region auto --search Pebble --json`，假设唯一匹配为 demo.pebble/pebble。
2. `openkart run --dry-run --one-shot --content /games/Pack --region auto --kart demo.pebble/pebble --speed standard --mode infinite-boost --headless`
3. 核对后只删除 --dry-run 执行。倒计时也占步数。报告 ticks、completed_laps 和 outcome。
   tick_limit 表示达到步数上限，不能据此说已完赛。

### 静态包（Unix）

散装目录可用 `openkart content validate CONTENT`。散装和打包目录都可以查询和试跑。
下面是地区 cn、模拟 400 步的示例。

- 查询 `openkart list tracks --content CONTENT --region cn --json`
- 预检 `openkart run --dry-run --one-shot --content CONTENT --region cn --headless --ticks 400`
- 要求试跑且预检通过才执行 `openkart run --one-shot --content CONTENT --region cn --headless --ticks 400`

### 其他入口

故事、直连、截图、严格计划都不接受 run --dry-run。分别按下面的故事流程、
[联机](multiplayer.md) 或 [高级操作](advanced.md) 执行。
`openkart share make` 生成的分享码不含本地路径和纪录策略。

列章节用 `openkart run --client DATA --story list`。玩家能操作终端时可用
`openkart run --client DATA --story play` 进入交互选关。非交互环境先列出章节让玩家选。
