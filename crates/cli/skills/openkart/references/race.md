## 临时比赛

普通临时比赛先执行这一条。只想“开一局”且没指定资源时可直接用它。

`openkart check --explain --one-shot --client DATA --region cn`

指定了赛道、车、角色时，改用下面第一条。检查失败时读报错并修正对应参数，
别去掉 --one-shot 绕过错误。成功时核对 race、records 和 explanation.desktopVerified。
检查只验证初始化。只要求检查就到此为止。

1. `openkart check --explain --one-shot --client DATA --region cn --track TRACK --kart KART --character CHARACTER`
2. **仅在要求开局且检查通过时**，把 check --explain 换成 run，其余参数原样保留。
   `openkart run --one-shot --client DATA --region cn --track TRACK --kart KART --character CHARACTER`

无窗口试跑时只给 run 加 `--headless --ticks 400`。倒计时也占 ticks。
报告实际结果。tick_limit 表示到达步数上限，不能据此说已完赛。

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

### 故事模式

列章节用 `openkart run --client DATA --story list`。玩家能操作终端时可用
`openkart run --client DATA --story play` 进入交互选关。非交互环境先列出章节让玩家选。
