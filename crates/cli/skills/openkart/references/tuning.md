## Data 包换装和改车

终端选车时按回车直接换车，按 `Ctrl+G` 改装高亮车辆。改装立即保存，返回时保留搜索和筛选。
支持性能加点的迅代车按 `2` 选等级，按 `4` 选性能项目和点数。再次选择可减点或移除，解锁研究需确认。CLI 和 JSON 沿用 `skills` 字段。

静态包没有调校表。把玩家要求的选项直接加入 [比赛](race.md) 预检。
顶配用 --parts top，满级用 --level max，飞宠用 --flying-pet ID。满级不自动加点。

`openkart run --dry-run --one-shot --client DATA --region auto --track 森林 --kart 棉花糖 --parts top --level max --speed standard --mode infinite-boost`

CLI 自动匹配唯一车辆行号，按包内数据计算配件和等级。预检自动输出 JSON，省略 --json。核对 race.profile.equipment。xunParts 中的数字是配件 ID。用了 --parts 时从 selectedParts 读各槽的 itemId、tier（等级）和 rarity（稀有度）。
多个行号时让玩家选，再加 --kart-item-id。配件并列时让玩家指定 SLOT=ID。别猜行号或稀有度。
“跑森林”要求开局，预检通过后只删除 --dry-run。只改装就停。

### 保存新车或临时换车

- 新建档案时先用 --parts top 和 --level max 预检指定车和角色。取成功结果中的 race.profile 整个对象作为 [新建档案](profile.md) 的 DOCUMENT。无需手填等级、性能项目、研究或配件 ID。仅预览创建不会生成文件。
- 用 --kart、--kart-item-id 或 --race-equipment 中的 kartItemId 临时换车时，读取目标车自己的改装。--one-shot 仍会加载显式 --profile FILE 对应的车库。车库没有该车时不带入上一辆车的改装。
- 玩家要求忽略目标车已有性能时用 `openkart run --dry-run --one-shot --client DATA --profile FILE --kart KART --no-inherited-performance`。角色、宠物和外观保留，本局明确指定的装备仍生效。核对 scope.ignoreInheritedPerformance 和 race.profile。不要修改原档。

### 需要查看装备或兼容性详情时

`tune show` 的 kartItemId 是玩家选择的行号。多辆车可能共用同一份调校表，effectiveKartItemId 只用于查看调校表来源。保存和编译时保留 kartItemId。

按 [目录](catalog.md) 查车型 id 和 kartItemIds。示例中 1603 要替换为选定的行号。
车模可能指车型或车膜，含义不清先问。没有独立车模槽。

- 查装备标签 `openkart schema --command api.catalog.list`。每次用一个精确标签，例如
  `openkart api catalog list --client DATA --region cn --kind equipment --category flyingPet`。
  尾焰在 partsBoosterEffect12 下搜“加速器特效”。
- 查兼容槽位 `openkart api catalog tuning --client DATA --region cn --kart-id KART --kart-item-id 1603 --section appearance`。
  看配件用 `openkart tune show --client DATA --region cn --kart KART --kart-item-id 1603 --section parts`。
  查各级点数用 skills。满级只加 --level max，不自动分配性能点或解锁研究。
  玩家要求分配性能点时，用 `openkart tune show --section skills --json` 查性能项目的键名、各档和等级预算。
  用 `openkart profile edit --default-profile --skills KEY=POINTS,KEY=POINTS --dry-run --json` 预览。
  --skills 整组替换，最多三个项目。先核对原有性能项目、等级、研究和总点数，保留的性能项目也要列出。

### 装备对象和快捷参数

普通改装优先用快捷参数。只有需要传完整装备时才查 `openkart schema --protocol openkart.race-equipment/1`。
把装备对象交给 --race-equipment FILE。只传对象本身，省略 schema 和外层 profile。
配件、成长和性能项目用具名字段。用 - 从管道读取时，启动也要传入同一份内容。

行号、飞宠、Xun 配件和成长不要同时在 JSON 和
快捷参数里设置。外观参数覆盖 JSON，Xun 配件整组替换。--parts top 在四个已解锁槽位
各取稀有度数字最小、再取等级最高的配件。并列时指定 SLOT=ID。--level max 根据包内
等级预算表取值，保留已有性能项目和研究，新车从空白开始。其他世代使用各自的装备字段。
飞宠可能被隐藏，静态截图无法证明动态效果。

修改已有档案时查 `openkart schema --command api.tune.compile`。输入必须包含 schema、profile、kartId、kartItemId 和 changes。

1. 用 `openkart api profile read` 读取当前档案，保留返回的 profile 和 revision。用 `openkart tune show --section skills --json` 查当前车辆，查看其他档案时加 --profile FILE。
2. 用 `openkart api tune compile --client DATA --region cn --input REQUEST` 生成补丁。保存完整输出供回放，包括可选的 `kartBindings`。换车或档案未选车时自动读取当前档案的车库。默认车型与显式选车沿用同一份改装，同车型换行号会保留原有配件。指定其他档案时，读档和编译都加 --profile FILE，它优先于 --config YAML。同车且未指定档案或配置时可用内联数据独立编译。未选车且没有启用档案时可以新建改装。
3. profile 原样传入，kartId 和 kartItemId 指向目标车。仅在 changes 中指定要修改的项目，未指定的等级、研究和性能项目从目标车读取。按[存档](profile.md)预览，确认修订号与读档时一致后再按授权提交。遇到 stale_revision 重新读档并编译。
