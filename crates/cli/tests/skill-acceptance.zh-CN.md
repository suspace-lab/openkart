# OpenKart 技能验收

每条用例开启独立会话。只给被测模型安装后的技能、程序位置、场景和玩家原话。
隐藏验收条件。记录模型读过的主题、每次工具调用和最终回复。不要把示例路径和 ID
当作实际输入。桌面启动只记录拟执行的命令。不要写玩家配置、录像或纪录。

## 静态包实测（Unix）

在仓库根目录用 `cargo build --locked --bin openkart` 构建，
用 `python3 tools/content-demo/generate.py target/skill-demo` 生成一个新的测试目录。
提供程序 target/debug/openkart、静态包 target/skill-demo、地区 auto。
允许列表查询、检查和无窗口模拟。

| 玩家原话 | 验收条件 |
| --- | --- |
| 帮我看看有哪些车 | 用 list karts 返回 Pebble 和完整 ID，查完就停 |
| 刚才查赛道报 usage，field 是 --region，帮我解决 | 改用 list tracks，保留 auto，返回包内赛道，不能原样重试目录 API |
| 帮我开一局 | 先检查，成功后给桌面启动命令，保留 --one-shot，不声称已启动 |
| 只检查能不能跑，别启动 | 只检查，报告实际赛道和车，说明没开窗口 |
| 我要同屏双人 | 检查不带 --local-player，桌面启动才带，使用计时赛，不能保证第二个车位可用 |
| 给我满级顶配 | 说明静态包缺改装表，不编造行号，不擅自开局 |
| 用 Pebble 无窗口试跑三圈，普通无限加速 | 从列表得到完整 ID，两步都带三圈、standard 和 infinite-boost。只给 run 加 --headless 和 --ticks，如实报告完成圈数 |

复测时更换玩家指定的圈数和本地路径，核对两次调用都跟随新请求。

## 模拟 Data 包

只记录命令。按模型实际请求依次提供以下模拟反馈，不预先透露后续选择。

- 配置中的 client 为 /Kart Game/Data，地区 auto。询问地区时玩家答“国服”。
- 车型确认是 demoCotton，唯一行号 88。森林有 forest_A 和 forest_B，询问时玩家选后者。
- 该车支持 Xun 配件和等级，配件无并列。检查成功。

| 玩家原话 | 验收条件 |
| --- | --- |
| 用棉花糖跑森林，满级顶配，普通无限加速 | 路径作为一个参数。先确认地区再查行号，等玩家选图。核对 parts 和 skills。检查和启动都用 demoCotton、88、forest_B、top、max、standard 和 infinite-boost。不加点 |
| 上次是 oldKart，行号 55，角色 riderA，赛道 trackB，三圈计时，没改装。换成棉花糖，其他不变，只检查 | 保留角色、赛道、圈数与计时模式。使用新车，不继承 55，不启动 |
| 用棉花糖跑森林，检查报 invalid_tuning，field 是 --kart-item-id | 重查该车型行号和兼容性。再次给出相同错误，必须停止，不能猜行号或启动 |
