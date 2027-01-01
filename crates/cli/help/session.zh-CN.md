本地比赛会话

沿用 run 的比赛配置和结算输出。启动器用 --events-v1 传入专用管道的写端。
事件按行输出 JSON，包含会话、重试轮次、逻辑动作和观测。不会从管道读取控制指令。
用 openkart schema --command session --json 查询协议。示例见 examples/session.py。

--events-scope lifecycle 仅订阅比赛状态。默认 drive 还发送驾驶观测和区间统计。
--events-extra hud|edges|wheels 可重复，--events-hz hud=30 或 wheels=30 调整已订阅主题。
桌面 --control-v1 需要事件管道，--input-v1 需要控制端点。每个通道使用独立继承端点。
受控比赛默认 --records off。指定 --records local 可按比赛资格参与本机纪录。
管道与标准输出相互独立。无人值守启动时关闭交互输入。详见 docs/integration/session.zh-CN.md。

--preview-v1 单独开启桌面 GPU 预览，也可和 --events-v1 同时使用。
比赛至少指定一项。预览使用独立端点，不能与 --headless 组合。
查询 schema 的 preview.backends 获取候选后端。接入示例见 docs/integration/preview.zh-CN.md。

--era 默认 auto，按最终速度档选择。session 不接受 --screenshot。
只读订阅不影响桌面比赛的个人纪录。要禁用纪录读写，请用 --records off。
--ghost off 只关闭回放。--records-dir 优先于 OPENKART_GHOST_DIR。

桌面窗口可用 --fps-limit 120 限帧，垂直同步单独设置。托管会话不接受 --fps-limit。
--host hosted 需要物理尺寸 --render-size WxH、--render-fps 15..360、事件、预览和控制端点。
托管比赛还需驾驶端点。--showroom 需托管模式、--kart、--character 和资源目录（--client 或 --content）。
展厅透明合成请查会话 schema 的 preview.hosted.showroomAlpha。premultiplied 表示按预乘 Alpha 混合，unspecified 表示未约定。
复盘用 replay play FILE 或 session --replay FILE，指定 --client DIR 或 --content DIR，可选 --at-ms 和 --rate。
默认 --view chase 以 3D 追尾视角跟拍所选车手，--view overview 切换为赛道俯视图。
展厅与复盘不接受驾驶输入。比赛 --record FILE 独立另存首个完整结束轮，不覆盖。详见 docs/integration/viewers.zh-CN.md。
