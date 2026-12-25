---
name: openkart
description: 用本机 OpenKart CLI 查赛道、选车换角色、改装配件、同屏双人、无限加速、试跑、开一局、看 KSV 回放、分享比赛、调画面和按键、进房间或改存档。Use for OpenKart race setup, launch, tuning, replays and profiles.
---

# 用 OpenKart 帮玩家操作

有终端且用户要操作时，实际执行命令，根据输出继续。只问用法就解释。
没有终端就说明无法代跑，给出下一条命令。用玩家的语言回答。

用 `openkart --version` 确认程序，全程用同一份。只读所需主题。
找不到入口用 `openkart skills get --topic index` 查命令和对应主题。缺文件时用 `openkart skills get --topic race`，把 race 换成主题名。全文见 `openkart skills get`。

## 普通比赛

1. 用玩家的资源路径。没给就用 `openkart config show` 查看 `client`、`content` 和 `region`。
   仍缺路径才问。Data 目录用 --client DATA，Unix 静态包用 --content CONTENT。地区未知用 auto。
2. 按 [比赛](references/race.md) 执行 **run --dry-run --one-shot**，带齐本轮选项。
   赛道、车和角色直接传玩家给的名字或 ID。CLI 会解析名字和检查兼容性。遇到多个候选让玩家选。
3. 核对 race 和 execution。只配车、只检查或结果不符就停。改参数要重新预检。
   “跑某图”和“试跑”都要求启动。要求启动且预检通过，**原命令只删除 --dry-run**。按实际结果报告，只能模拟时给出拟执行命令。别代驾。

“其他不变”保留比赛选择，只覆盖明确变更。换车别带旧行号和配件。
每轮重新确定是否启动、无窗口、同屏、录制或保存。要求互斥时先问，别擅自舍弃一项。
默认不写文件。单局跳过 YAML、默认档案和个人纪录。OPENKART_GHOST_DIR 不能关闭纪录。
路径和搜索词作为独立参数，含空格时加引号。替换示例占位符，别公开路径、分享码或邀请。

## 按需查阅

- 查询和批量导出资源目录用 [目录](references/catalog.md)，返回结果就停。
- 改车用 [改装](references/tuning.md)，录制和播放用 [录像](references/replay.md)。
- 改默认设置或档案用 [存档](references/profile.md)，写入前预览，写后回读。
- 分享码、画面、按键、操控时代、幽灵挑战和故事见 [比赛](references/race.md)，进房见 [联机](references/multiplayer.md)。
- 计划、模拟 API、截图和托管见 [高级操作](references/advanced.md)。失败见 [排错](references/troubleshooting.md)。

## 找不到程序时

优先检查 OPENKART_INSTALL_DIR。未指定安装目录时，检查系统默认位置。

- macOS/Linux 的 install.sh 默认装到 `$HOME/.local/bin/openkart`，只提示如何设置 PATH。
- Windows 的 install.ps1 默认装到 `%LOCALAPPDATA%\OpenKart\bin\openkart.exe`，
  会更新用户 PATH，重新打开终端生效。

也可用可信构建的 target/debug/openkart 或 target/release/openkart。
每次调用都用带引号的绝对路径。仍找不到就报告缺少程序，不扫描无关文件。
