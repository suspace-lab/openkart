## Data 包换装和改车

静态包没有调校表。先从 [目录](catalog.md) 确认车型。车型的 id 传给 --kart。kartItemIds 是该车型对应的数字行号列表，选定一行传给
--kart-item-id。多个行号时先确认。下文的 1603 要换成实际行号。车模可能指车型，也可能是车膜，含义不清先问。
没有独立车模槽。不要按 ID 猜颜色或稀有度。

- 查装备标签 `openkart schema --command api.catalog.list`。每次用一个精确标签，例如
  `openkart api catalog list --client DATA --region cn --kind equipment --category flyingPet`。
  尾焰在 partsBoosterEffect12 下搜“加速器特效”。
- 查兼容槽位 `openkart api catalog tuning --client DATA --region cn --kart-id KART --kart-item-id 1603 --section appearance`。
  看配件用 `openkart tune show --client DATA --region cn --kart KART --kart-item-id 1603 --section parts`。
  查各级点数用 skills。满级只加 --level max，不自动分配技能点或解锁研究。

### “用棉花糖跑森林，满级顶配，无限加速”

以下是示例对话中的假设结果，实际要用本机返回值。任何一步有多个合理候选，先列候选等玩家选。

1. `openkart config show` → 假设 client 为 /games/Data，region 为 cn。若是 auto，先确认资源地区。
2. `openkart api catalog list --client /games/Data --region cn --kind karts --search 棉花糖`
   → 假设玩家确认了 `{"id":"cottonXUN_20year","kartItemIds":[1603]}`。车型和行号分别保留。
3. `openkart api catalog list --client /games/Data --region cn --kind tracks --search 森林`
   → 假设玩家从 items 中选了 forest_R02。不要按“森林”直接猜赛道。
4. `openkart api catalog tuning --client /games/Data --region cn --kart-id cottonXUN_20year --kart-item-id 1603 --section parts`
   → 核对 data 中的可用配件。再用
   `openkart api catalog tuning --client /games/Data --region cn --kart-id cottonXUN_20year --kart-item-id 1603 --section skills`
   查看 data.budgets。确认支持 Xun 配件和等级才继续，顶配并列时先问。不要自行加点。
5. `openkart check --explain --one-shot --client /games/Data --region cn --track forest_R02 --kart cottonXUN_20year --kart-item-id 1603 --parts top --level max --speed standard --mode infinite-boost`
   → 核对 race 中的赛道、车型、装备、速度和模式。失败看 [排错](troubleshooting.md)。只配车或只检查就停。
6. 这里“跑森林”就表示要开局，检查通过后继续执行
   `openkart run --one-shot --client /games/Data --region cn --track forest_R02 --kart cottonXUN_20year --kart-item-id 1603 --parts top --level max --speed standard --mode infinite-boost`。
   按实际状态回复，不宣称完赛。

### 其他装备选项

例如本地 CN P3563 确认车型和行号后，给检查和启动两步都加上玩家要求的选项。
  下面只演示检查。旧版本先查 `openkart run --help`，缺少相应参数时用装备 JSON 或 [严格计划](advanced.md)。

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
飞宠可能被隐藏，静态截图无法证明动态效果。
