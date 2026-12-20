本地只读会话

沿用 run 的比赛配置和结算输出。启动器用 --events-v1 传入专用管道的写端。
事件按行输出 JSON，包含会话、重试轮次、逻辑动作和观测。不会从管道读取控制指令。
用 openkart schema --command session --json 查询协议。示例见 examples/session.py。

--events-scope lifecycle 仅订阅比赛状态。默认 drive 还发送驾驶观测和区间统计。
管道与标准输出相互独立。无人值守启动时关闭交互输入。详见 docs/session.zh-CN.md。
