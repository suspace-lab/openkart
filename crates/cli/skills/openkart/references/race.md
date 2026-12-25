## 普通比赛只组装一次参数

先执行完整的 `openkart run --dry-run --one-shot --client DATA --region auto`，
把下面选好的参数加在同一条命令里。静态包用 --content 替换 --client。
只预检时不要删除 --dry-run。不要把示例路径、圈数或车型当成默认值。

### 选比赛和运行方式

| 选择 | 参数 | 限制 |
| --- | --- | --- |
| 赛道、车、角色 | --track、--kart、--character | 直接传名字、关键词或 ID。多项匹配让玩家选，找不到再查 [目录](catalog.md) |
| 圈数 | --laps | 把玩家说的圈数转成正整数，与模拟步数分开 |
| 现代包普通无限加速 | --speed standard --mode infinite-boost | --speed infinite 是加长加速 |
| 计时赛 | --mode time-attack | 换模式时保留玩家仍要求的速度 |
| 同屏双人 | --local-player --mode time-attack | 需要桌面键盘和第二个发车位，与无限加速、无窗口、故事、直连互斥 |
| 无窗口 | --headless，指定步数时加 --ticks | 无法录 KSV，不能开同屏。未指定时程序默认 300 步 |
| 临时改装 | [改装](tuning.md) 中的选项 | 静态包不支持改装 |
| 指定档案 | --profile FILE | 只传要覆盖的字段，核对档案中的车和角色 |
| 录制 | [录像](replay.md) | 只用于现场桌面比赛 |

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

### 无窗口试跑

例如 `openkart run --dry-run --one-shot --content /games/Pack --kart Pebble --speed standard --mode infinite-boost --headless`。
启动后报告 ticks、completed_laps 和 outcome。倒计时也占步数，tick_limit 不代表完赛。

### 静态包（Unix）

散装目录可用 `openkart content validate CONTENT`。散装和打包目录都可以查询和试跑。
下面是地区 cn、模拟 400 步的示例。

- 查询 `openkart list tracks --content CONTENT --region cn --json`
- 预检 `openkart run --dry-run --one-shot --content CONTENT --region cn --headless --ticks 400`
- 要求试跑且预检通过才执行 `openkart run --one-shot --content CONTENT --region cn --headless --ticks 400`

### 其他入口

故事、直连、截图、严格计划都不接受 run --dry-run。分别按下面的故事流程、
[联机](multiplayer.md) 或 [高级操作](advanced.md) 执行。

列章节用 `openkart run --client DATA --story list`。玩家能操作终端时可用
`openkart run --client DATA --story play` 进入交互选关。非交互环境先列出章节让玩家选。

### 分享比赛

- 要分享本局，给 `openkart share make --one-shot --client DATA` 加比赛选择，省略窗口、步数和录制参数。它自行预检并生成分享码，不开局。只向请求的玩家返回分享码。
- 玩家提供原始码时用 `openkart share decode TOKEN` 离线查看。要开局再用 `openkart run --dry-run --one-shot --client DATA --share TOKEN`，不重复传档案或地区。不要在回复中复述收到的码。
- 已有完整计划用 `openkart api share encode --input PLAN`。JSON 分享包用 `openkart api share decode --input TOKEN_FILE`，再按 [严格计划](advanced.md) 在本机验证。

### 画面、按键和操控时代

本局窗口示例 `openkart run --dry-run --one-shot --client DATA --windowed --width 1280 --height 720 --vsync off --controls wasd`。
核对 execution.desktop 中的画面参数和 controls。全屏把 --windowed 换成 --fullscreen。内置按键可用 default 或 wasd。永久改键按 [存档](profile.md) 预览 controls.profiles 的改动。
切换操控时代加 --era，默认 auto。用 `openkart schema --command run` 查可选值，核对 effectiveEra。包不支持就停。预检不验证实际画面或键盘。

### 幽灵挑战

与幽灵竞速需要读取录像，去掉 --one-shot，先核对将继承的配置。指定 KSV 用 --ghost FILE --records off。
挑战个人最佳用 --ghost best --records local，可能更新个人纪录。玩家禁止写纪录时先说明冲突。
预检不会读取个人最佳，不保证已有幽灵。仅观看录像用 [回放](replay.md)。
