## 命令失败时

先看退出码和 stderr。API 命令读 JSON 的 code、field、message，普通命令直接读错误文本。
只修报错指向的参数。有新信息才重试。同样的错误再次出现就停，告诉玩家失败在哪一步、还缺什么。
不要为了通过检查去掉 --one-shot、换资源、改配置或擅自取消玩家指定的要求。

| 看到什么 | 下一步 |
| --- | --- |
| 找不到程序 | 按 SKILL.md 检查安装位置。仍找不到就报告缺少可执行文件 |
| invalid_pack、资源目录不存在 | 核对 --client 指向包含 aaa.pk 的 Data 目录。静态包用 --content。路径有空格时整体加引号 |
| usage 且 field 为 --region | 目录 API 不接受 auto。普通搜索改用 [列表](catalog.md)，需要车辆行号时确认具体地区 |
| items 为空或有重名 | 核对地区，缩短关键词。仍有多个版本就列名字和 ID 等玩家选 |
| invalid_tuning、配件不兼容 | 重查该车型的 kartItemIds 和对应槽位。不要沿用旧车行号或随便换一个数字 |
| missing_capability | 静态包没有改装表。说明当前包缺的功能，询问是否换包或取消改装 |
| check cannot use execution options | 按 [比赛](race.md) 把双人、无窗口等执行选项移到 run。检查通过后才按原请求启动 |
| Missing grid slot 1 | 当前赛道缺少第二个发车位，询问是否换图。不要静默改成单人 |
| 检查成功但没有窗口 | check 本身不开窗口。若 run 已执行，检查进程、显示环境和图形报错。不要把无窗口试跑当成桌面启动成功 |
| 写入冲突、结果不明 | 按 [存档](profile.md) 重新读取文件和 revision，确认是否已经写入，不盲目重放 |
