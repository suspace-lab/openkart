---
name: openkart
description: 用本机 OpenKart CLI 查赛道、选车换角色、改装配件、同屏双人、无限加速、试跑、开一局、看 KSV 回放、分享比赛、调画面、锁帧和按键、进房间或改存档。Use for OpenKart race setup, launch, tuning, replays and profiles.
---

# 操作 OpenKart

玩家只问用法就解释。要操作时用 `openkart --version` 确认程序，全程用同一份。
先读最相关的一页，跨任务时跟随链接。没有终端时说明未执行，给出下一步命令。

| 玩家想做什么 | 读哪一页 | 何时完成 |
| --- | --- | --- |
| 查名字、ID、支持的时代或导出目录 | [目录](references/catalog.md) | 返回查询结果，不开局 |
| 检查、开局、同屏、无窗口、分享、故事、画面或按键 | [比赛](references/race.md) | 区分预检、启动和完赛 |
| 满级、顶配、换装 | [改装](references/tuning.md) | 只配车就预检，明确要求比赛才启动 |
| 保存设置、创建或切换档案 | [存档](references/profile.md) | 只看差异就停在预览，提交后回读 |
| 播放、采样、录制或挑战幽灵 | [录像](references/replay.md) | 按请求核对时间、车手或导出结果 |
| 加入直连房间 | [联机](references/multiplayer.md) | 核实邀请和指纹后再连接 |
| 严格计划、截图、托管、安装 | [高级操作](references/advanced.md) | 只做请求的步骤 |
| 命令失败 | [排错](references/troubleshooting.md) | 有新信息才重试 |

缺页时用 `openkart skills get --topic race`，把 race 换成文件名（不含 .md）。
找不到入口用 `openkart skills get --topic index`。查单条命令的参数用
`openkart schema --command run`。只有需要全文时才用 `openkart skills get`。

## 配置、玩家和车库

| 文件 | 负责什么 | 如何关联 |
| --- | --- | --- |
| config（YAML） | 资源包、地区、画面、按键和比赛默认值 | 可用 `profile` 指向当前玩家的档案 |
| profile（JSON） | 昵称、角色、当前车型、随身装备、喷漆、胎印和通关成绩 | 档案的路径决定用哪个车库，车型 ID 决定取哪辆车 |
| garage（JSON，可选） | 按车型保存配件、等级、研究、性能加点和车牌等车辆专属设置 | 与档案同目录，由 CLI 自动查找 |

换玩家会换到对应车库。换车会保留随身装备，切回原车会恢复它的改装。备份玩家时带上配套车库。
读档、跨车和未选车编译默认使用当前档案，`--profile FILE` 优先。文件名、切档和补丁回放见[存档](references/profile.md)。

## 普通比赛

1. 从 [比赛](references/race.md) 选择预检入口。继承设置用 --config 或默认配置，独立单局用 --one-shot。两者互斥。
   独立单局缺路径时用 `openkart config show` 查看 `client`、`content` 和 `region`。
2. 用 run --dry-run 带齐执行选项。名字或 ID 直接传给 CLI。多项匹配让玩家选。
   不确定参数就查 `openkart schema --command run` 的 flags、conflictsWith 和 localPlayer。要求冲突就停。
3. 核对 race 和 execution 的最终值、sources 的来源、scope 的实际范围。仅检查、失败或不符就停。改参数后重新预检。
   “跑某图”和“试跑”都要求启动。预检通过且允许启动时，**原命令只删除 --dry-run**。只能模拟时给拟执行命令，不代驾。

锁帧时给原生窗口加 `--fps-limit`，例如 `--fps-limit 120`。垂直同步单独设置。托管会话用 `--render-fps`。详见[比赛](references/race.md)。

“其他不变”保留比赛选择。每轮重新确定启动方式、录制和写入授权。
--one-shot 跳过 YAML、默认档案和个人纪录。OPENKART_GHOST_DIR 只能改目录。
替换占位符，路径和名字作为独立参数传入，带空格时加引号。不要公开本地路径、邀请或收到的分享码。

## 找不到程序时

优先检查 OPENKART_INSTALL_DIR。未指定安装目录时，检查系统默认位置。

- macOS/Linux 的 install.sh 默认装到 `$HOME/.local/bin/openkart`，只提示如何设置 PATH。
- Windows 的 install.ps1 默认装到 `%LOCALAPPDATA%\OpenKart\bin\openkart.exe`，
  会更新用户 PATH，重新打开终端生效。

也可用可信构建的 target/debug/openkart 或 target/release/openkart。
每次调用都用带引号的绝对路径。仍找不到就报告缺少程序，不扫描无关文件。
