## 普通比赛只组装一次参数

run --dry-run 自动输出 JSON，无需也不接受 --json。按设置来源选一条命令，只追加本轮要改变的值。挑战幽灵见 [录像](replay.md)，故事和直连见下方其他入口。

| 设置来源 | 预检入口 |
| --- | --- |
| 独立单局 | `openkart run --dry-run --one-shot --client DATA --region auto`。静态包改用 --content CONTENT。优先用玩家给的路径，缺路径才用 `openkart config show` 查 client、content 和 region。仍缺路径就问玩家 |
| 指定 YAML | `openkart run --dry-run --config YAML`。使用默认配置时省略 --config YAML。核对 sources.config 为 loaded，继承项为 yaml |
| 指定 JSON 车手 | 在上述任一入口加 --profile FILE。核对 sources.profile 为 cli，最终车手见 race.profile |

### 选比赛和运行方式

| 选择 | 参数 | 限制 |
| --- | --- | --- |
| 赛道、车、角色 | --track、--kart、--character | 直接传名字、关键词或 ID。多项匹配让玩家选，找不到再查 [目录](catalog.md) |
| 圈数 | --laps | 把玩家说的圈数转成正整数，与模拟步数分开 |
| 速度档位 | --speed | 先用 [api catalog pack](catalog.md) 查当前包的 speeds 和 defaultSpeed。指定 auto 使用包默认档位，省略时可能继承已有设置 |
| 现代包普通无限加速 | --speed standard --mode infinite-boost | --speed infinite 是加长加速 |
| 计时赛 | --mode time-attack | 换模式时保留玩家仍要求的速度 |
| 同屏双人 | --local-player --mode time-attack | 两人共用车、角色和装备。没有独立 2P 参数。检查 schema 的 localPlayer 和 conflictsWith，不能与无限加速或 --share 组合 |
| 无窗口 | --headless，指定步数时加 --ticks | 无法录 KSV，不能开同屏。未指定时程序默认 300 步 |
| 临时改装 | [改装](tuning.md) 中的选项 | 静态包不支持改装 |
| 指定档案 | --profile FILE | 只传要覆盖的字段，核对档案中的车和角色 |
| 录制 | [录像](replay.md) | 只用于现场桌面比赛 |

### 核对结果

| 阶段 | 看哪些字段 | 能告诉玩家什么 |
| --- | --- | --- |
| 预检 | dryRun、race.track、race.profile、race.laps、race.speed、race.mode | 本机解析出的赛道、车、角色、装备和规则 |
| 预检 | execution 的 headless、ticks、localPlayer、recordRequested、desktop | 拟执行方式。desktopVerified 为 false，尚未验证窗口和键盘 |
| 预检 | sources、scope | 设置来源、同屏人数、可分享内容、录像人数和启动时个人纪录权限 |
| 无窗口执行后 | ticks、completed_laps、outcome | 倒计时也占步数。tick_limit 表示跑到步数上限，finished 才是完赛 |

sources.profile 为 none 表示没读车手档案，最终选中的车和角色仍看 race.profile。YAML 的 video 设置在 execution.desktop 中核对。
预检的 records 为 off 只描述本次检查。需要启动时仅删 --dry-run，管道输入也要原样重放。
桌面进程可能持续运行，不要重复启动。

同屏预检示例 `openkart run --dry-run --one-shot --client DATA --mode time-attack --local-player`。
CLI 会检查第二位车手的加入条件。只说“双人”时，先确认同屏还是联网。

### 静态包（Unix）

散装目录可用 `openkart content validate CONTENT`。散装和打包目录都可以查询和试跑。
下面是地区 cn、模拟 400 步的示例。

- 查询 `openkart list tracks --content CONTENT --region cn --json`
- 预检 `openkart run --dry-run --one-shot --content CONTENT --region cn --headless --ticks 400`
- 要求试跑且预检通过才执行 `openkart run --one-shot --content CONTENT --region cn --headless --ticks 400`

### 驾照与驾校

终端用户可以运行 `openkart play`，它在调用前打印实际命令。脚本直接传完整参数。用 `openkart progress --client DATA --json` 只读查询进度。

用 `openkart lesson --client DATA` 列出当前资源包的课程和通过记录。玩家可运行 `openkart lesson play` 在终端按序号选课，输入 `q` 退出。脚本用列表里的 ID 替换示例编号，`openkart lesson --client DATA exam-25 --check` 可准备课程而不开窗。启动课程会在通过后保存本地进度。--speed l3 只选速度档。故事模式的 --story resume 从上次关卡的起点重玩。

### 其他入口

故事、直连、截图、严格计划都不接受 run --dry-run。分别按下面的故事流程、
[联机](multiplayer.md) 或 [高级操作](advanced.md) 执行。

**只查剧情时始终用 list 开头的选择器。** 先用 `openkart run --client DATA --story list` 列章节。把返回的 querySelector 原样交给 --story，依次查任务和难度。清单顺序和章节编号可能不同，按请求核对标题和 ID。可直接用 `openkart run --client DATA --story list:CHAPTER:STEP` 查指定任务。

- status 为 defined 时，levels 列出实际难度编号及 launchSelector。这里只核对任务定义。requires_multiplayer 依赖多人历史，不能单独驾驶。
- **执行 launchSelector 会开局**。只问用法就返回命令，不执行。明确要开局才传入选定的 CHAPTER:STEP:LEVEL。交互选关用 `openkart run --client DATA --story play`。

### 分享比赛

先看 scope.share。includesAllDrivers 为 false 时无法还原双人局。分享码不含画面或按键，接收端可自行指定 --controls。若玩家要求完整还原，先说明限制并停下。

- 要分享本局，给 `openkart share make --one-shot --client DATA` 加比赛选择，省略窗口、步数和录制参数。它自行预检，不开局。成功时 stdout 是一行纯文本分享码，去掉行尾换行后直接传给 --share 或 share decode。只向请求的玩家返回分享码。
- 玩家提供原始码时用 `openkart share decode TOKEN` 离线查看 JSON 比赛规格。要开局再用 `openkart run --dry-run --one-shot --client DATA --share TOKEN`，不重复传档案或地区。不要在回复中复述收到的码。
- 已有完整计划用 `openkart api share encode --input PLAN`。JSON 分享包用 `openkart api share decode --input TOKEN_FILE`，再按 [严格计划](advanced.md) 在本机验证。

### 画面、按键和操控时代

本局窗口示例 `openkart run --dry-run --one-shot --client DATA --windowed --width 1280 --height 720 --vsync off --fps-limit 120 --controls wasd`。

原生窗口限帧可选 60、90、120、144、180、240、300、360 或 unlimited。省略或指定 unlimited 都不额外限帧。预检核对 execution.desktop.fpsLimit（数字或 null）和 vsync。只要求锁帧时保留垂直同步设置，默认开启，实际帧率可能更低。垂直同步开启且上限高于屏幕刷新率或未限帧时，启动提示会在 stderr 显示屏幕刷新率。? Hz 表示未检测到，不能将刷新率当作实测 FPS。关闭垂直同步可能撕裂。限帧只对本次启动生效，不能和 --headless、严格计划或托管参数混用。

用户希望在 60 Hz 屏幕上降低操作延迟时，可建议在上面的预检命令中使用 `--vsync off --fps-limit 120`，确认后移除 `--dry-run` 启动。稳定渲染 120 FPS 时，转向和漂移可能更快得到画面反馈，屏幕仍以 60 Hz 刷新。若不限帧时能超过 120 FPS，限帧还可以降低 GPU 负载。不要承诺延迟改善。如果撕裂影响体验，建议切回 `--vsync on`。

核对 execution.desktop 中的画面参数和 controls。全屏把 --windowed 换成 --fullscreen。内置按键可用 default 或 wasd。永久改键按 [存档](profile.md) 预览 controls.profiles 的改动。
切换操控时代加 --era，默认 auto。用 `openkart schema --command run` 查可选值，核对 effectiveEra。包不支持就停。预检不验证实际画面或键盘。
