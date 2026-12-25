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

### 普通临时比赛先判断要不要启动

- “只检查”“只配车”到 check 就停。“用某车跑某图”“跑一局”表示要开桌面比赛，
  即使同时要求改装，也要在检查通过后继续 run。若仅允许模拟操作，列出拟执行的 run 命令。
- 玩家指定圈数时，把原话里的数字转为整数，两步都传 --laps。执行前对照原话检查圈数，不能照搬示例。
- “无窗口试跑”也要先 check。每次换车、圈数、模式或装备后重新检查，不能沿用另一局的检查结果。
- “用棉花糖跑森林”先查目录，把选定的两个 ID 明写在 check 和 run 中。只有一辆车也要传 --kart。
  已有明确 ID 就跳过查名。两步使用相同的比赛参数，不用输出中的 command 或 --share 替换。

“满级顶配”之类的组合请求看 [改装实例](references/tuning.md)。只配车就检查后停。
“其他不变”沿用上次明确的赛道、圈数、角色和模式。换车型时重新核对行号和配件，
不要把旧车行号套给新车。如果没有上次参数，先问要沿用哪套，别假定 --one-shot 会继承存档。
默认只改这一局。未经明确要求，不写配置、档案、个人纪录或录像，不代驾。
OPENKART_GHOST_DIR 不能关闭纪录。检查通过、窗口启动和完赛要分开报告。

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
