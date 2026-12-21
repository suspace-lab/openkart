# P00 竞赛与渲染的职责边界

[English](p00-boundaries.md) · [调用链](p00.md) · [开发计划](roadmap.zh-CN.md)

以 v5.1.1 为基线。桌面、无头和训练共用一套比赛逻辑。独立构建训练库时无需窗口、GPU 和音频设备库。CLI 仍包含完整桌面功能。

**P00-1 已完成调度初始化拆分。** 比赛和画面现在按需初始化，先后顺序不限。两者仍共用同一份比赛状态和统计计数。无头运行时不再创建画面调度。

### P00-2 帧提交、画面准备和会话退出

- [比赛调度](../crates/race-engine/src/engine_schedule/driving.rs) 依次处理输入、模拟和观测。[帧状态](../crates/race-core/src/frame.rs) 负责拦截重复请求和过期的画面提交。无头模式仍调用 `present` 更新画面版本，物理状态保持不变。
- JSON 和二进制观测共用[事件队列](../crates/race-core/src/delivery.rs)。先暂存一次性事件，再检查绑定。已交给本地效果系统的事件，编码重试时跳过分发。宿主按帧确认，重复确认无效。
- [画面调度](../crates/race-engine/src/engine_schedule/view.rs) 在同一世界中准备相机、角色和发布数据。画面失败时只重试画面。[桌面退出](../crates/race-engine/src/simulation/view.rs) 先释放视图，清理比赛后再解绑角色。无头退出跳过这两步。即使释放视图报错，[共用退出流程](../crates/race-engine/src/simulation.rs) 也会让旧会话失效。

### P00-3 比赛核心与场景资源

[比赛核心](../crates/race-core/src/lib.rs) 已能单独编译和测试。它负责输入与控制协议、帧版本、事件签收和错误类型。渲染层仍通过原路径导出 `openkart_renderer::RuntimeError`，并负责[判断显卡错误能否重试](../crates/race-engine/src/error.rs)。

[宿主](../crates/race-engine/src/engine_frame.rs) 验证会话与比赛实体，再交给核心检查请求顺序。[本地效果分发](../crates/race-engine/src/race/frame/delivery.rs) 仍访问宿主的效果数据。迁移没有增加第二份比赛状态。

#### CPU 场景资源

| 工作 | 当前归属 | 保持的行为 |
| --- | --- | --- |
| 解析、编译与安装 | resources 解码文件，[race-core](../crates/race-core/src/scene/mod.rs) 从资源图生成场景，并安装到宿主提供的世界。 | 节点顺序、动画关键帧和变换矩阵保持不变。安装失败时释放新场景。 |
| 资源查询 | [场景清单](../crates/race-core/src/scene/manifest.rs)计算绑定、纹理、相机和动画时长。[序列读取](../crates/race-core/src/sequence.rs)负责角色和宠物的表情索引读取。 | 桌面和训练使用同一套计算。保留第一个相机、索引顺序和重复项。 |
| 资源生命周期 | [句柄表](../crates/race-core/src/registry.rs)由核心按线程管理。[ResourceAsset](../crates/race-engine/src/asset/resources/mod.rs)持有句柄，继续提供原有方法。 | `retain` 返回独立句柄，共享原图。修改只替换当前句柄对应的图。先销毁任意一方，另一方仍可用。只有原件计入输入字节数。 |
| 离线道路采样 | [宿主](../crates/race-engine/src/asset/core_scene/mod.rs)从[当前世界](../crates/race-engine/src/cold_runtime.rs)读取比赛状态，核心在同一世界内安装、采样并释放临时场景。 | 比赛中拒绝离线采样。保留参数校验顺序，不改变已安装的赛道。 |

[动画回调](../crates/race-engine/src/asset/core_scene/callbacks.rs)解析控制器、顶点和变形参数。[场景状态](../crates/race-engine/src/asset/core_scene/bank.rs)保存动画历史，两端使用同一份[几何数据](../crates/race-engine/src/asset/geometry.rs)。只有桌面端把结果写入显示模型和材质。旧路径 `openkart_renderer::resources::ResourceAsset` 重新导出同一个类型，包括原有的[显示方法](../crates/race-engine/src/desktop_api/studio.rs)。

## 一次比赛由谁负责

| 环节 | 当前实现和状态归属 | 拆分决定 |
| --- | --- | --- |
| 车辆和赛道 | [simulation](../crates/simulation/src/app_runtime/native_kernel.rs) 在同一份世界状态中读写物理、路线、碰撞和场景采样。 | 保持独立。保留自定义 Kernel 目前能用的向量接口。 |
| 玩法判定 | [rules](../crates/rules/src/race_lifecycle.rs) 里的 Lifecycle 处理多人计时。[单人 Clock](../crates/race-engine/src/race/lifecycle/mod.rs) 另管单人起跑、圈数、冲线和纪录资格。 | 保留两套不同的计时语义。纯规则继续归 rules，规则绑定和动作执行归竞赛层。 |
| 比赛推进 | [普通入口与训练入口](../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs) 都会对普通单人赛调用 [resident::advance](../crates/race-engine/src/race/lifecycle/orchestrator/resident.rs)。比赛实体持有时钟、驾驶员、录像和规则状态。 | 保持单一写入方。保留先检查圈数再推进物理的顺序，以及带时间戳输入的分段处理。所有赛道共用训练推进和重开逻辑。需要更新的场景先按上一帧车身位置采样，再执行同一次比赛推进。 |
| 帧与事件 | [帧状态](../crates/race-core/src/frame.rs) 检查请求编号和帧版本。[观测模块](../crates/race-engine/src/race/frame/mod.rs) 暂存事件，分发给效果系统，提交版本并编码。 | 保留事件分发和宿主签收两步。画面失败可以重试，不能重复踩一次油门或再发一次碰撞事件。无头模式也需要 present 的版本更新。回位、重开和恢复观测都会清理规则附加数据缓存，只有后两者会触发[控制协议](../crates/race-core/src/protocol.rs)中的帧代际切换。 |
| 加载与会话 | [runtime](../crates/race-host/src/lib.rs) 选择资源和参数。[NativeSession](../crates/race-host/src/host/session.rs) 更新动态场景、提交输入、解码、确认并发布。 | 抽出共用加载和会话。桌面保留窗口、键盘、设备音频、预览和文件操作。声音事件与扬声器播放分别处理。 |
| 训练 | [RL](../crates/rl/src/lib.rs) 保存按键、步数和训练状态。[引擎快照](../crates/race-engine/src/race/lifecycle/practice.rs) 保存驾驶员、时钟、物理、传送和所属世界信息。 | 保持线程与世界归属检查。静态场景允许快照，动态场景沿用现有拒绝行为。训练期间不读写个人纪录。 |

## 为什么不能直接搬走 HeadlessRaceHost

1. **画面资源已从无头启动流程移出。** [CPU 宿主](../crates/race-engine/src/desktop_api.rs) 不再创建模型句柄表、GPU 发布队列、姿态收集器和角色姿态缓存。[比赛调度](../crates/race-engine/src/engine_schedule/driving.rs) 只在收到比赛请求时安装，输入、模拟、观测的执行顺序不变。移动道路和障碍仍会读取场景数据。
2. **车型决定物理行为。** [车辆动力学](../crates/simulation/src/kart/dynamics.rs) 保留两轮和四轮的轮胎与转向差异。[加载器](../crates/race-host/src/host/bootstrap.rs) 目前通过 `driver_options.motorcycle` 传递车型标志。后续拆分时，车型只解析一次，分别交给物理和外观模块。移动道路、障碍、赛道事件和地图道具都可能要求逐步更新场景。
3. **资源需要按顺序释放。** [ResourceAsset](../crates/race-engine/src/asset/resources/mod.rs) 持有线程本地句柄，销毁时注销。静态训练在导入路线和碰撞后释放场景，动态训练要保留。桌面先释放显示对象，[会话结束](../crates/race-engine/src/simulation.rs) 再清场景、重置世界、清比赛与帧状态并回收资源。必须覆盖加载中断、重复开局和旧句柄访问。
4. **公开方法会把类型一起带出去。** 例如 `HeadlessRaceHost::simulation_raw_scene` 接受 `&ResourceAsset`。即使外面还能找到同名类型，两个独立定义也无法互换。迁移要保留原类型的全部公开方法。

## P00-4 构建依赖

箭头表示左边依赖右边，省略基础库。

```text
rl-ffi → rl → race-host → race-engine → race-core
cli → runtime → race-host (desktop) → race-engine (desktop)
renderer → race-engine (desktop)
```

- race-core 负责协议、帧提交、事件签收、场景编译和句柄表。
- race-engine 管理比赛世界、生命周期、调度、动画回调和无头宿主。开启 desktop 后增加画面调度、模型、显卡资源和设备恢复。
- race-host 负责加载、参数、会话和观测。开启 desktop 后增加窗口、音频播放、预览和远程控制。
- runtime 和 renderer 保留旧导入路径，始终启用桌面实现。即使调用方关闭默认功能，公开类型和原有方法也保持可用。

Cargo 会合并同一次构建请求的功能。单独构建 rl 和 rl-ffi 才能验证训练端没有引入桌面库。工作区组合构建用于检查两端能否共用同一类型和同一份状态。

## 对外兼容检查

- **Rust**　旧程序应能把 `openkart_runtime::PreparedRace` 直接传给 `openkart_rl::Env::new`。保留 `HeadlessSession` 与 `NativeSession<openkart_renderer::HeadlessRaceHost>` 的类型等价关系，以及公开字段、固有方法、线程限制和错误语义。SharedCourse 已定义在 simulation，沿用现有类型。
- **命令行和会话**　比较命令参数、退出码、JSON、事件顺序、输入、控制和预览协议。用旧配置、档案、纪录和回放验证读写。不能把首个零时刻样本误计成一次推进。
- **C 和 Python**　用旧头文件编译链接，核对五个 okrl_v1 符号、操作编号、错误处理和缓冲区大小。原始观测为 48+7 列，策略输出为 40+40+6 列。保持原有顺序。
- **行为**　同一平台、资源、时间和输入下逐步比较位置、速度、方向、能量、计时和完赛结果。分别测静态和动态赛道、快照恢复和外部世界快照拒绝。桌面帧长可变，跨路径比较要对齐模拟时间。
- **发布**　分别检查 Linux、Windows、macOS 的桌面画面、音频、预览、重试和退出。独立构建训练依赖树，防止工作区合并功能掩盖依赖。用相同条件复测训练吞吐量。

这些是后续每次迁移的验收要求。基线通过只说明当前实现具备对应行为。

[外部 Rust、C 调用示例及复测命令](p00-checks.md)包含同版本两条路径的对照，以及迁移前后两次输出的逐字节比较。
