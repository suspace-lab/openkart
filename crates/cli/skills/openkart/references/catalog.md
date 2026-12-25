## 查赛道、车型和角色

例如“用棉花糖跑森林”，分两次查询。静态包把 `--client DATA` 换成 `--content CONTENT`。

- `openkart api catalog list --client DATA --region cn --kind tracks --search 森林`
- `openkart api catalog list --client DATA --region cn --kind karts --search 棉花糖`
- 指定了角色再查 `openkart api catalog list --client DATA --region cn --kind characters --search QUERY`。

看返回的 items。唯一明确匹配就用 id，保留完整前缀。多个合理候选就列出 name 和 id 让玩家选，
不要默选第一项。若 candidateReason 为 editionSuffixRemoved 且 match 为 null，
这是去掉“限定版”后的建议，需要确认。没有结果时缩短关键词再查，仍无结果就说明缺哪项。
周年车可试“车名20周年”，胎印可试“名称轮胎印”。翻页把 nextOffset 传给 --offset，
保持查询条件和 catalogRevision 不变。
