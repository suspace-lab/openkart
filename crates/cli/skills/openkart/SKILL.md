---
name: openkart
description: 用本机 OpenKart CLI 查赛道、选车换角色、改装配件、同屏双人、无限加速、试跑、开一局、看 KSV 回放、进房间或改存档。Use for OpenKart race setup, launch, tuning, replays and profiles.
---

# 用 OpenKart 帮玩家操作

有终端且用户要操作时，实际执行命令，根据输出继续。只问用法就解释。
没有终端就说明无法代跑，给出下一条命令。用玩家的语言回答。

先用 `openkart --version` 确认程序，全程用同一份可执行文件。只读当前任务需要的文档。
路径相对本文件。若文件缺失或与当前版本不符，用 `openkart skills get --topic race`
读取对应主题，把 race 换成文件名（不带 .md）。旧版不支持 --topic 时再用 `openkart skills get`。
参数以当前版本的 `openkart --help` 和子命令帮助为准。

## 根据玩家的请求选择步骤

| 玩家说 | 读哪一页 | 做到哪一步 |
| --- | --- | --- |
| 查森林、找棉花糖、换角色 | [查目录](references/catalog.md) | 查名字拿 ID。只查询就列出结果，多种匹配让玩家选 |
| 检查、开一局、同屏双人、无限加速、试跑、故事模式 | [比赛](references/race.md) | 临时比赛用 --one-shot。只检查就停，要求开局且检查通过才启动。故事单独选关 |
| 换车膜、配宠物、满级 | [改装](references/tuning.md) | 确认车型和兼容的配件。按玩家要求把选项带入比赛 |
| 保存默认设置、改档案 | [存档](references/profile.md) | 核对目标，预览改动，写后回读 |
| 看回放、录制 KSV | [录像](references/replay.md) | 查看文件信息、播放或按要求录制 |
| 加入房间 | [联机](references/multiplayer.md) | 核对邀请和指纹再连接 |
| 计划、模拟 API、截图、托管 | [高级操作](references/advanced.md) | 只调用需要的接口，核对输出 |
| 命令失败、找不到资源、选项冲突 | [排错](references/troubleshooting.md) | 看报错字段，修正后重查，不能解决就说明缺什么 |

## 每轮先确定终点，再组装一次命令

1. 区分查询、预检、启动和保存。最新要求优先。“只看、先别开、别保存”限制本轮操作。
   “跑某图”是开局，即使同时要求改装。“无窗口模拟 N 步”也是启动请求，
   上一轮的“只检查”不延续。仅查目录就返回结果，别预检。只配车就预检后停。
2. 分开记录比赛选择（来源、地区、赛道、车、角色、圈数、模式、速度、装备）和本轮动作
   （桌面、同屏或无窗口、步数、录制、写文件）。说“其他不变”时保留上轮确定的比赛选择，
   只覆盖明确变更。不要继承旧动作或写权限。换包重查 ID，换车重查行号和配件。
3. 每个参数只取一个来源。已给精确 ID 就直接用，只有名字才查目录，不猜 ID。
   档案提供的车和角色由 --profile 载入，不另外查询或传同名选项覆盖。预检时核对实际值。
   缺关键条件就问。要求互斥时先让玩家选，不能执行其中一半或给出有冲突的启动命令。
4. 普通比赛按 [比赛](references/race.md) 组装完整参数，**先执行 run --dry-run**。
   同屏、无窗口、步数等选项在预检时就要带齐。逐项核对返回的 race 和 execution。
   出错或不符就停下排查，参数改变必须重新预检。只检查就报告结果，不启动。
5. 仅在要求启动且预检通过时，**原命令只删除 --dry-run**。禁止重写其余参数。
   只允许模拟操作时列出拟执行命令。区分初始化、启动和完赛。不要代驾。

默认只改这一局，用 --one-shot 跳过配置和档案。除非明确要求，不写配置、档案、个人纪录或录像。
OPENKART_GHOST_DIR 不能关闭纪录。故事、直连、严格计划、截图和回放按对应主题单独处理。
若当前版本不支持 run --dry-run，不能跳过预检直接启动。

## 需要资源时

优先用玩家给的路径。缺路径时用 `openkart config show` 只读查看已有配置中的 `client`、`content` 和 `region`。仍不知道就问玩家，别运行 config init。
只用有权使用的本地资源。每条命令都替换占位符，路径和搜索词作为独立参数传入，
不要把资源名拼成可执行脚本。不要公开分享码、邀请文件或本地路径。

- DATA 指包含 aaa.pk 的 Data 目录。CONTENT 指 Unix 上的静态包目录。二选一，全程保持一致。
- 地区为 auto 或未知时，普通查找用 `openkart list karts --client DATA --region auto --json`，比赛也可用 auto。
  只有需要目录 API（例如查改装行号）时才需明确地区。已有明确值就沿用，否则询问玩家。
  `api catalog` 仅接受 cn、kr、tw、en 或 zz。不要按聊天语言猜地区。
- DATA、CONTENT、FILE、QUERY 等都要替换。路径含空格时整体加引号，如 `--client "/Games/Kart Pack/Data"`。
  例子里的 /games/Data 和 cn 只代表示例玩家的路径和地区。
- 示例中的 TRACK、KART、CHARACTER 分别换成实际 ID。没指定的选项连同值一起省略。
  不要把示例里的车、地图、装备强加给玩家。

## 找不到程序时

优先检查 OPENKART_INSTALL_DIR。未指定安装目录时，检查系统默认位置。

- macOS/Linux 的 install.sh 默认装到 `$HOME/.local/bin/openkart`，只提示如何设置 PATH。
- Windows 的 install.ps1 默认装到 `%LOCALAPPDATA%\OpenKart\bin\openkart.exe`，
  会更新用户 PATH，重新打开终端生效。

也可用可信构建的 target/debug/openkart 或 target/release/openkart。
每次调用都用带引号的绝对路径。仍找不到就报告缺少程序，不扫描无关文件。
