## Data 包换装和改车

静态包没有调校表。把玩家要求的选项直接加入 [比赛](race.md) 预检。
顶配用 --parts top，满级用 --level max，飞宠用 --flying-pet ID。满级不自动加点。

`openkart run --dry-run --one-shot --client DATA --region auto --track 森林 --kart 棉花糖 --parts top --level max --speed standard --mode infinite-boost`

CLI 自动匹配唯一车辆行号，按包内数据计算配件和等级。核对 race.profile.equipment。
多个行号时让玩家选，再加 --kart-item-id。配件并列时让玩家指定 SLOT=ID。别猜行号或稀有度。
“跑森林”要求开局，预检通过后只删除 --dry-run。只改装就停。

### 需要查看装备或兼容性详情时

按 [目录](catalog.md) 查车型 id 和 kartItemIds。示例中 1603 要替换为选定的行号。
车模可能指车型或车膜，含义不清先问。没有独立车模槽。

- 查装备标签 `openkart schema --command api.catalog.list`。每次用一个精确标签，例如
  `openkart api catalog list --client DATA --region cn --kind equipment --category flyingPet`。
  尾焰在 partsBoosterEffect12 下搜“加速器特效”。
- 查兼容槽位 `openkart api catalog tuning --client DATA --region cn --kart-id KART --kart-item-id 1603 --section appearance`。
  看配件用 `openkart tune show --client DATA --region cn --kart KART --kart-item-id 1603 --section parts`。
  查各级点数用 skills。满级只加 --level max，不自动分配技能点或解锁研究。

### 组合示例

`openkart run --dry-run --one-shot --client DATA --region cn --track village_R01 --kart cottonXUN_20year --kart-item-id 1603 --character bazzi --color 1 --skid-mark 3 --exhaust 24 --wrap partsCoating12:17 --flying-pet 130 --parts top --level max`

复杂改装才用 --race-equipment。先查 `openkart schema --protocol openkart.race-equipment/1`。
只传装备对象，不加 schema。配件、成长和每项技能用具名字段。输入可用文件或管道，
单个 - 表示管道，名为 - 的文件写作 ./-。以下是 POSIX 示例，先设置 DATA 为实际路径。
启动时要重新传入相同对象。

```sh
printf '%s\n' '{"kartItemId":1603,"colorId":1,"skidMarkId":3,"flyingPetId":130}' |
  openkart run --dry-run --one-shot --client "$DATA" --region cn --track village_R01 \
    --kart cottonXUN_20year --character bazzi --race-equipment -
```

行号、飞宠、Xun 配件和成长不要同时在 JSON 和
快捷参数里设置。外观参数覆盖 JSON，Xun 配件整组替换。--parts top 在四个已解锁槽位
各取稀有度数字最小、再取等级最高的配件。并列时指定 SLOT=ID。--level max 根据包内
等级预算表取值，保留已有技能和研究，新车从空白开始。其他世代使用各自的装备字段。
飞宠可能被隐藏，静态截图无法证明动态效果。

要保存改装时查 `openkart schema --command api.tune.compile` 生成档案补丁，再按 [存档](profile.md) 预览和提交。
