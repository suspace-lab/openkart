# OpenKart P00 后架构与性能审计

审计基线为 [9551337](https://github.com/suspace-lab/openkart/tree/9551337)，分支 refactor/p00-host。范围包括构建依赖、会话与事件、赛道场景、训练、桌面和第三方接口。本次没有修改项目代码。下文的优先级是审计建议，未调整正式路线图。

## 结论

**先修复会话错误被隐藏的问题，再优化动态赛道的场景树更新。** 当前分层已足够支持两项工作。近期没有证据支持再拆一批 crate、移除静态赛道、统一不同车型的物理或引入通用插件平台。

| 建议顺序 | 问题和影响 | 证据 | 通过条件 |
|---|---|---|---|
| 1 | 速度读取、事件确认、呈现版本更新失败，调用方仍收到成功 | 故障注入可复现 | 能区分未推进、已推进但交付异常、已完整交付。重试不重复推进或发事件 |
| 2 | 动态赛道每步强制更新层级，影响训练和重置 | Release 计时和代码一致 | 同输入逐帧一致，动态样本耗时下降，静态和其他车型无回退 |
| 3 | 多环境启动串行，增加线程同时抬高进程内存 | 六轮换序测试和源码 | 分开报告创建、常驻、吞吐，保证各世界可独立重开和退出 |
| 4 | 公开接口随内部模块扩张，数字协议要求第三方理解内部布局 | 导出和调用链审查 | 对外符号清单、旧调用方编译、协议样例和错误语义进入 CI |
| 5 | 桌面缺少能区分 CPU、GPU、等待和读回的连续帧数据 | 本次仅能测软件渲染命令 | 在目标显卡上测稳定驾驶、加载、卡顿和恢复，按阶段比较 |

## 一、架构

### 依赖隔离成立，仍需限定对外承诺

独立执行 cargo tree --locked -p 包名 -e normal,build --prefix none。race-core、rl、rl-ffi 的树中均未发现 renderer、runtime、bevy_render、bevy_window、wgpu、winit、rodio。CLI 含桌面依赖，符合其同时提供桌面和无头命令的定位。训练仍使用 Bevy ECS，并需要用户提供资源。CI 的独立检查和发布时分开构建 CLI、FFI 应保留。只跑工作区联合构建会合并 Cargo 功能，无法单独证明隔离。

| 层 | 现状与建议 |
|---|---|
| simulation、rules | 保留物理、路线、场景计算和规则判定。两轮和四轮继续用各自的动力学。配置进入引擎时确定车型，避免后续从显示状态反推 |
| race-core | 继续拥有输入、帧版本、事件签收和场景编译。把重试和失败语义在这里定义清楚 |
| race-engine | 生命周期与无头世界共用，desktop 增加视图和 GPU。层级计算仍包含朝向相机、裁剪和动画回调，需要先证明哪些节点影响道路或事件，才能省略计算 |
| race-host | 负责准入、加载、会话、输入和观测。将数据读取、提交确认、画面发布区分为可诊断的步骤 |
| runtime、renderer | [runtime](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/runtime/src/lib.rs) 和 [renderer](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/renderer/src/lib.rs) 均使用通配重新导出。保留旧路径并建立公开符号快照，新增符号经审查后再承诺稳定 |
| rl、rl-ffi | 保留同一套推进逻辑。快照能力、并行策略和观察频率分开说明。批量训练需要明确错误后的恢复边界 |

[RaceEngine](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/host/engine.rs#L57) 的 21 个方法中有 13 个签名使用 f64。真正的维护负担在于操作号、数组位置和返回布局必须成对理解。例如 [宿主](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/host/session.rs#L411) 发送 36 个数和操作号 8，[引擎](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-engine/src/asset/core_scene/mod.rs#L396) 接受 20、36 或 40 个数。建议先为场景更新增加内部具名参数和唯一编解码器，保留旧入口。不要直接给公开 trait 增加第三方必须实现的方法。

[模式表](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/options.rs#L434) 当前只接通计时与无限加速。已有规则代码不代表第三方可以注册新玩法。近期先承诺经过测试的控制输入、观测、训练和错误语义。自定义赛道、车型、规则注册仍需用最小第三方示例验证。现有[类型测试](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/runtime/tests/public_types.rs)覆盖部分类型等价关系，无法发现所有方法删除、字段改名或错误语义变化。

### 会话会隐藏真实错误

独立 Rust 客户端用真实 village_R01 会话，每次只替换一个底层返回值。每组从零开始推进 400 次，16 毫秒间隔，第二次提交前进按键。每组上层 advance 都返回了 400 次成功。

| 注入条件 | 实际结果 |
|---|---|
| 正常 | 末帧速度 177.48 km/h，速度向量约 [0.0454, 0.0003, -49.2991]，模拟版本 400，观测中的呈现版本 399 |
| simulation_read 返回错误 | 速度仍为 177.48 km/h，速度向量变成 [0, 0, 0] |
| race_frame_acknowledge 返回错误或 Ok(false) | 两组均无上层错误，调用方不能判断本次签收结果 |
| race_engine_present 返回错误 | 模拟版本到 400，呈现版本一直为 0。这里测的是版本提交，没有模拟显卡故障 |

原因见 [read_velocity 和 acknowledge](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/host/session.rs#L334)、[advance_edges](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/host/session.rs#L433)、[速度初值](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/host/session.rs#L724)。[事件队列](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-core/src/delivery.rs#L57)封存后依靠确认或拒绝处理票据。同一代内持续缺失确认可能保留票据，未测得正常比赛有泄漏。Ok(false) 可能表示重复确认，需要和底层错误分别处理。退出时 [end](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/host/session.rs#L549) 也忽略清理结果，属于同类风险。

建议先加故障回归和可选诊断，旧接口保持兼容。记录会话、请求、版本和失败阶段。对已完成物理推进的帧，允许补读或重新提交同一版本，禁止为补交而重放输入。补测重复确认、解码失败、退出失败与下一帧恢复。故障注入证明了错误处理缺口，不能据此推断正常玩家已经频繁遇到问题。

## 二、性能

Linux x86_64，AMD EPYC 9V74，容器配额 4 核、16 GiB，Rust 1.91.1，Release opt-level 2。P3563、CN、dragonSaberX、bazzi、一圈。测试未固定核或清空文件缓存。同一版本内比较，未做重构前后性能归因。

### 单环境

每张赛道独立启动三次。先在零时刻初始化，187 步中性输入，第 188 步按住前进，记录 800 步。每轮逐步核对普通会话与训练的位置和速度位模式，以及 Env 与训练的单精度路线距离。所有断言通过。表中两列数值分别为单步中位数和 P95，先在每轮内计算，再取三轮中位数。P95 表示约 95% 的操作在这一时间内完成。

| 观测项 | village_R01，476 节点 | abyss_I01，3,506 节点 |
|---|---:|---:|
| 普通无头会话 advance | 9.73 / 13.60 µs | 975.05 / 2,141.37 µs |
| 训练 rollout.advance | 8.16 / 10.71 µs | 975.19 / 1,704.09 µs |
| Env.step 加观测行 | 8.44 / 10.95 µs | 966.02 / 1,760.28 µs |
| 单独重放场景操作 8 | 正常路径不执行 | 938.79 / 1,844.45 µs |

同一时间轴上的几条路径依次计时，缓存和调度会影响小差异。场景重放使用另一个世界和前一帧位置，不能直接相减推算物理耗时。两张赛道的内容和节点数不同，约 120 倍的训练步差距仅描述这两个样本。

- PreparedRace::load 中位数分别为 76.54 和 104.73 ms。随后首次创建普通会话为 55.41 和 104.39 ms。加载与创建分开计时，未包含桌面启动。
- 在已有普通会话的条件下，再建 rollout 分别为 46.70 和 189.93 ms。动态样本三轮范围 90.75 至 578.53 ms，波动很大，暂不设硬阈值。
- 首次预跑后再做 15 次 reset_with_preroll(187)，每次重置前推进 8 步。静态中位数 1.47 µs，动态 157.53 ms，返回的起始 Step 均一致。[Env](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/rl/src/lib.rs#L85) 会缓存可用快照，[动态会话](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/host/session.rs#L1155)明确拒绝快照，因而重放 187 步。建议区分“不支持快照”和其他错误，避免 snapshot().ok() 隐藏应当报告的故障。不要通过省略动态时钟和事件状态来复用静态快照。

### 动态场景的耗时集中在哪里

另在临时源码副本中记录 [操作 8](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-engine/src/asset/core_scene/mod.rs#L396) 的子阶段。取相同 800 个时刻、四个世界共 3,200 次调用，按各段总耗时占比计算。计时输出在区间外，分段数据只用于定位。该比例不代表整个游戏一帧的时间分布。

| 阶段 | 占比 |
|---|---:|
| 节点层级和变换，包含朝向相机的计算 | 72.62% |
| 裁剪与收集事件，包含相关边界计算 | 16.51% |
| 动画回调采样 | 4.99% |
| 可见性与启用状态 | 4.35% |
| 获取场景和准备输入 | 1.53% |

[宿主](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/host/session.rs#L411)将强制更新参数设为 1。[层级算法](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/simulation/src/scene/mod.rs#L700)从根节点传播变化，启用的子节点也会重算。建议先给根节点、实际重算节点、姿态覆盖、移动道路、触发器和回调计数，再试验跳过依赖没有变化的子树。直接把参数改成 0 可能留下过期变换。先验证父节点变化、隐藏后重新出现、重开、移动道路接触和事件顺序，再看收益。

次要成本包括[每步创建可见性向量](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-engine/src/asset/core_scene/bank.rs#L438)和事件暂存。已有 enabled_into 可以复用空间。值得试验，但即使完全消除可见性阶段，对该样本的改善也有限。加载时[生成 JSON 清单](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-engine/src/asset/core_scene/mod.rs#L82)，[宿主再解析](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-host/src/host/bootstrap.rs#L1315)，两张图分别约 48 KB 和 375 KB。该开销发生在建世界时，不能解释持续驾驶的毫秒级差异。

### 四环境并行

固定四个 village_R01 环境，每批重复 8 步，每组预跑后计时 100 批，重复 10 组。每进程 32,000 个有效环境步，每种线程数六次独立进程，覆盖全部启动顺序。吞吐仅算推进和收集，不含加载及重置。内存为整个进程峰值 RSS。

| 工作线程 | 创建四环境中位数 | 吞吐中位数，步/秒 | 六轮范围 | 峰值内存中位数 |
|---:|---:|---:|---:|---:|
| 1 | 205 ms | 95,757 | 87,533–104,646 | 44.6 MiB |
| 2 | 216 ms | 136,521 | 109,684–169,080 | 64.3 MiB |
| 4 | 408 ms | 188,209 | 139,948–215,373 | 102.7 MiB |

四线程吞吐约为单线程的 1.97 倍，峰值内存约为 2.30 倍。短批次预试曾显示两线程最快，增加样本后顺序变化，不宜直接修改默认线程数。

[VecEnv::new](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/rl/src/batch.rs#L147) 启动一个线程后立即等待其初始化完成，[工作线程](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/rl/src/batch.rs#L69) 又在整个环境创建阶段持有加载器锁。[共享赛道](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/simulation/src/app_runtime/course.rs#L29) 在各自世界初始化后才比较和共享一致数据。优先测量重复解析、每世界内存和分配器保留量，再考虑将不可变数据提前编译并共享。单改启动顺序仍会受锁限制。峰值变化不足以证明内存泄漏。

### 桌面

使用现有 Linux Debug CLI、Xvfb、Mesa lavapipe 软件 Vulkan，禁用 Mesa 着色器磁盘缓存，每项独立启动三次。计时从启动 CLI 到退出，含加载、初始化、渲染、读回、PNG 编码与写盘，不含 Xvfb 启动。三次同类图片哈希一致。

| 操作 | 时间中位数 | 峰值 RSS 中位数 |
|---|---:|---:|
| dragonSaberX 车辆预览，640×480 | 5.584 s | 299.2 MiB |
| abyss_I01 比赛截图，1280×720，2021kclV1、BaiSuzhen | 24.425 s | 979.1 MiB |

[截图读回](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-engine/src/render/port/desktop_readback.rs#L15) 会等待 GPU 提交。[一般画面准备](https://github.com/suspace-lab/openkart/blob/9551337d897b24831ccd57c91141cbf23c484e92/crates/race-engine/src/renderer_frame.rs#L65)会多次遍历模型并构建集合。后者是待测点。本机没有独立显卡设备，不能把上述结果换算成 FPS，不能判断 Windows、macOS 或真实显卡的稳定帧率。建议下一轮在同一硬件、画质、输入下分别记录首帧、稳定驾驶 60 秒和恢复过程，分离 CPU 准备、GPU 用时、等待呈现和截图读回。

## 三、执行建议

1. 用故障适配器建立不可重复推进的回归测试，同时保留当前训练与普通会话的一致性检查。
2. 固定两张代表赛道，再增加一张节点多但无动态更新的赛道和一张小型动态赛道。先补分段计数，再试验局部更新。长尾、内存及正确性一起验收。
3. 针对短任务优化建世界，长任务优化推进。使用同一协议、同一套车辆物理选择和同一个训练入口。动态快照另列设计议题。
4. 以已有第三方调用场景收敛公开接口。保持原 Rust 路径、CLI、C、Python 和资源准入方式。采用独立编译和版本对照，暂缓插件平台。

本次审计使用独立调用方和临时计时脚本。没有重新验证所有车型、所有资源包、全部平台或线上发布流程。
