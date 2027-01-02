## 查赛道、车型和角色

静态包把 `--client DATA` 换成 `--content CONTENT`。使用同一个资源目录和地区。

### 查询速度档位和模式

运行 `openkart api catalog pack --client DATA --region cn`，将 cn 换成实际区服。
读取 `speeds`、`defaultSpeed` 和 `modes`。自动时代按速度 ID 查询 `eraBySpeed`。
空档位列表的默认值为 null。不要从无效参数报错或跨版本枚举推断当前包的选项。
同一次查询的 `counts` 提供资源数量，`counts.equipment` 的键可用于查装备分类。

### “帮我看看有哪些车”

如果配置显示 region 为 auto 或地区未知，运行 `openkart list karts --client DATA --region auto --json`。
输出是数组，例如 `[{"id":"demo.pebble/pebble","name":"Pebble"}]`。直接列名字和 ID 后停。
按名字筛选可加 `--search 棉花糖`。查赛道用 `openkart list tracks --client DATA --region auto --json`。
列表很长就先给总数和部分结果。此接口没有 kartItemIds，普通改装直接用 [比赛](race.md) 预检。

### 需要行号、分页或匹配详情时

api catalog 要求明确地区 cn、kr、tw、en 或 zz。--kind 只接受 tracks、karts、characters、equipment。单资源渲染另查对应命令。

- `openkart api catalog list --client DATA --region cn --kind tracks --search 森林`
- `openkart api catalog list --client DATA --region cn --kind karts --search 棉花糖`
- 指定了角色再查 `openkart api catalog list --client DATA --region cn --kind characters --search QUERY`。

total 是符合查询条件的总数，items 只含当前页。只问数量就读 total。唯一明确匹配就用 id，保留完整前缀。多个合理候选就列出 name 和 id 让玩家选，
不要默选第一项。若 candidateReason 为 editionSuffixRemoved 且 match 为 null，
这是去掉“限定版”后的建议，需要确认。没有结果时缩短关键词再查，仍无结果就说明缺哪项。
周年车可试“车名20周年”，胎印可试“名称轮胎印”。翻页把 nextOffset 传给 --offset，
保持查询条件和 catalogRevision 不变。

### 查角色、装备或批量导出

- 查角色用 `openkart list characters --client DATA --region auto --json`。Data 装备按标签查，例如 `openkart list equipment --client DATA --region auto --category plate --json`。
- 批量取目录用 `openkart api catalog export --client DATA --region cn --kind tracks --kind karts`。每类只传一次，可加 --kind characters。装备另需 --category。
  每组 total 是跨批总数。保持条件不变，把 nextCursor 传给 --cursor，直到为 null。按 kind 累计 items 数量与该组 total 核对，勿把各批的 total 相加。输出是 JSON 目录，不含资源文件。只在玩家要求时另存，先确认目标。
