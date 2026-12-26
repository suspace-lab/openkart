# 车辆物理、竞速加速与 AI 驾驶行为权威清单

查一个驾驶行为时，先找决定结果和写入状态的函数，再看比赛模式给它传了什么。本文记录仓库内的实际调用关系。表中的参数描述当前实现，尚未逐条与 P3563 原版核对。车辆参数来源见[驾驶时代](../gameplay/driving-eras.zh-CN.md)，道具命中、奖励和锁槽见[道具行为权威清单](item-authority.zh-CN.md)。

B 系列已收尾，复查结论见 B7.4。多人尾流见 C2.2 至 C2.5。下表区分正式比赛、独立模拟和仅保留在引擎或测试中的能力。

## B0　谁推进一帧

| 路径 | 入口和状态归属 | 复用边界 |
| --- | --- | --- |
| 单人计时和正式剧情 | [SimulationParams::advance](../../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs) 接收本帧输入。原生客户端经 [RaceField::drive](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs) 进入 [resident::advance](../../crates/race-engine/src/race/lifecycle/orchestrator/resident.rs) | 正式剧情先推进玩家，再由 [Mission::update](../../crates/race-host/src/story.rs) 驱动 NPC、处理道具和判胜 |
| 同场多车与房间 | [grid](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs) 收齐同一时刻的车手输入，共享本步时间采样，逐车调用 resident::advance | 每辆车各自持有驾驶和物理状态。同场车辆的配对、道具互动和比赛结果另行处理 |
| 独立多人生命周期（引擎接口） | [advance_multiplayer](../../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs) 经 dispatch_multiplayer_edge 和 [DrivingKernel](../../crates/race-engine/src/race/multiplayer/mod.rs) 推进 | 保留排期、提前起跑和同伴快照的处理顺序。仓内房间走上面的同场多车路径，未发现比赛主机调用这组独立接口 |
| 独立数值模拟 | [SimSession::advance_frame](../../crates/simulation/src/session.rs) 从 ControlInput 构造车辆输入，自己持有路线和碰撞环境 | 直接调用同一套 outer_frame::advance_in。这里不负责剧情判定或多人状态 |

### 玩家车辆与时间顺序

| 行为 | 决定结果的代码 | 维护时要保留的边界 |
| --- | --- | --- |
| 按键、组合键、方向反转 | [InputFrame](../../crates/race-core/src/protocol.rs) 读取输入批次，[AcceptedEdge::apply](../../crates/race-engine/src/race/lifecycle/orchestrator/input_timeline.rs) 调用 [command_inline](../../crates/race-engine/src/race/input.rs) 更新按键并发出驾驶指令 | 先按事件时间推进到按键发生处，再处理按键。无时间戳的批次按到达顺序处理。多人快照可以延后处理端点按键 |
| 驾驶指令、重置 | [DriverKernel::apply_driving_command、request_reset、reset_tick](../../crates/simulation/src/race_driver/reset_and_coordinator.rs) | 规则层决定能否复位，车辆层负责取消加速、暂时关闭交互和执行复位。手动复位与自动复位的条件有差异 |
| 车辆协调 | 同文件的 coordinator_with_handlers 组织输入、上一帧已提交的障碍快照、物理推进和路线事件 | [Kernel::drive_frame](../../crates/simulation/src/app_runtime/native_kernel.rs) 连接车辆实例。保留路线事件、驾照金币和多人配对等回调 |
| 数值推进 | [outer_frame::advance_in](../../crates/simulation/src/kart/substep/outer_frame.rs) 将正常行驶时间切成最多 2 ms 的子步。[Step::begin_in、resume_in](../../crates/simulation/src/kart/substep/mod.rs) 按序执行接触查询和积分 | [dynamics](../../crates/simulation/src/kart/dynamics.rs) 负责悬挂、阻力、速度、转向和姿态等计算。保持单精度舍入顺序、剩余时间和物理暂停期间的计时 |
| 同场及多人车辆间碰撞 | [p3563_pair_response](../../crates/rules/src/scenario_ai/collision.rs) 求碰撞响应，[PhysicsPhase::apply_pair_impulse](../../crates/simulation/src/kart/substep/native.rs) 写入线速度、角速度和碰撞标记 | [同场多车](../../crates/race-engine/src/race/multiplayer/pairs/grid.rs) 先固定所有车辆的姿态再累计冲量。[多人远端对手](../../crates/race-engine/src/race/multiplayer/pairs/mod.rs) 按接触顺序逐次处理，只改变本车 |
| 测试与底层操作 | 驾驶测试和正式比赛均通过 [KernelParams](../../crates/simulation/src/app_runtime/native_kernel.rs) 访问当前世界的车辆。独立参数探针 [driving_probe](../../crates/simulation/src/kart/driving_probe.rs) 直接调用车辆算法 | 车辆算法直接接收具名参数。比赛按键、场景和赛道批处理各自保留协议编号，见 B4 |

### 竞速加速

下表中的 Kart 方法集中在 [boost_and_gauge.rs](../../crates/simulation/src/kart/boost_and_gauge.rs)。驾驶输入经[车辆协调器](../../crates/simulation/src/race_driver/reset_and_coordinator.rs)和[物理接口](../../crates/simulation/src/kart/substep/native.rs)到达 Kart。

| 行为 | 判定和写入点 | 关键差异 |
| --- | --- | --- |
| 起步加速 | [in_start_boost_window](../../crates/race-engine/src/race/lifecycle/mod.rs) 统一判断起跑前后 100 ms，含两端。start_booster 读取车辆时长并调用 request_start_boost | 单人和剧情通过比赛时钟操作 6 查询。[多人](../../crates/race-engine/src/race/multiplayer/mod.rs)另检查排期和提前起跑，并换算时钟原点 |
| 普通、团队氮气 | normal_booster 检查车辆状态、油门、槽位和团队资格，成功后移除首槽。apply_booster 写入时长、物理状态、计数和显示事件 | 手动和无缝使用共用 normal_booster_with_charger。手动使用指令另调用 arm_dual。槽位换序走 reorder，独立于消耗 |
| 双重加速与充能器 | arm_dual 在普通或团队加速状态下通过 refresh_dual 检查窗口。[Kart::finish_frame](../../crates/simulation/src/kart/mod.rs) 调用 update_dual 推进双重加速 | activate_charger、charger_expiry 管理充能器的独立状态。改普通氮气时需分别验证这两种联动 |
| 尾流加速 | [规则核心](../../crates/rules/src/slipstream.rs)的 Trail 保存单车轨迹，Slipstream 推进跟车者计时，Output 区分受力倍率和显示状态 | [地面驱动力](../../crates/simulation/src/kart/rail_and_ground.rs)读取 DraftAccelerationScale，初值为 1。[同场推进](../../crates/race-engine/src/race/lifecycle/orchestrator/grid/draft.rs)在四种多人模式中按车写入倍率 |
| 无缝氮气 | [Step::begin_in](../../crates/simulation/src/kart/substep/mod.rs) 在更新状态和漂移计时器后尝试 normal_booster_with_charger | 失败时保留请求，成功时清除请求并登记本帧启动。运动锁抑制充能器激活，不能据此判断首槽是否已消耗 |
| 漂移小喷与触屏辅助 | driving_command 和 start_button_boost 消耗小喷窗口。[auto_boost](../../crates/race-engine/src/race/input.rs) 在人工按键之后检查就绪、安全和油门，再交给 touch_forward_command | 合成的前进按键不应被当成人工松油门来取消氮气显示 |
| 集气、入槽与团队转换 | drift_gauge、speed_gauge 等累计集气，[commit_gauge](../../crates/simulation/src/kart/dynamics.rs) 提交读数。mode_inventory 处理满气与空槽。team_gauge、convert_team_slots 管理团队转换 | [团队同步](../../crates/race-engine/src/replay/policy.rs)通过 [Driver 接口](../../crates/race-engine/src/replay/io.rs) 读取充能并提交团队目标。车辆协调器接收队列命令，先追加后弹出。道具赛的拾取和奖励由道具库存处理 |
| 受击恢复与道具加速 | [车辆反应](../../crates/simulation/src/race_driver/reactions.rs) 接收 ItemReaction。[地图及受击处理](../../crates/simulation/src/race_driver/maps.rs) 可请求恢复加速 | 恢复复用 request_start_boost 的恢复分支，检查运动锁和油门。道具提供的加速时长由道具规则决定，不消费竞速首槽 |

### AI 驾驶

| 策略 | 主要实现 | 共享与差异 |
| --- | --- | --- |
| 普通剧情 NPC | [剧情车队](../../crates/rules/src/scenario_ai/mod.rs) 持有 PathDriver，[Actor::drive](../../crates/rules/src/scenario_ai/actor.rs) 走 move_route | 加速上限为路线限速或基础速度的 1.5 倍，强制停车按 4 倍基础减速度处理。保留限速变化、路线标记和课程队友触发条件 |
| Ex 剧情 NPC | [Actor::drive_ex 和 ex_speed](../../crates/rules/src/scenario_ai/actor.rs) | [共享路径驾驶](../../crates/rules/src/ai/mod.rs)处理路面、距离和路径推进。起步上限为 1.8 倍，加速器一般为 1.5 倍，遇到转向状态 2 为 1.2 倍。强制停车使用基础减速度 |

[剧情驾驶](../../crates/rules/src/scenario_ai/mod.rs)与道具通过[环境查询](../../crates/rules/src/ai/environment.rs)共用 `road_ray`。优先选移动道路，落空才查静态道路。需要检测障碍物时，`course_ray` 以选出的道路为基准，只接受严格更近的障碍物。

## B1　旧驾驶入口退役

仓库内没有生产调用方发送下列命令。原实现和旧测试可从提交 `4a2b1af` 查阅。

| 已移除入口 | 当前行为 |
| --- | --- |
| 规则和多人分发的 `driving-command` | 一次 advance 接收整批 InputFrame。按键经 AcceptedEdge 进入驾驶处理，保留多人重置与特殊能力分支 |
| 规则分发的 `frame-begin` | 规则在本次推进内完成 sample、prepare、分段驾驶和判定。PreparedFrame 只服务当前调用，移除跨命令的 pending_frame 和手工分发标记 |
| 多人查询 `driving-available`、`start-booster-window` | 多人比赛仍在本地调用 driving_available 判断能否行驶，调用 early_booster_window 判断起步时机 |

同场车辆等待其他车手输入、帧内按时间戳分段和结果投递重试各有实际用途，均保留。诊断记录中原来的暂存帧计数位置保留为零，后续字段位置不变。

[入口测试](../../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs)检查旧命令被拒绝、真实倒计时前后复位、组合键、油门对首槽消耗的影响、换序、空帧和完赛后的输入限制。[分段测试](../../crates/race-engine/src/race/lifecycle/orchestrator/resident.rs)对比带时间戳输入和显式短帧的逐位结果。[同场测试](../../crates/race-host/src/world_session/m1_world.rs)覆盖移动道路、独立复位、起步和回滚。

## B2　起步窗口与氮气激活

起步判断只接收同一时钟下的两个整数毫秒值。多人模式先检查已排期且没有提前起跑，再将主机时间截去小数并减去时钟原点。起点为零时不触发。沿用原来的 32 位无符号运算，分别计算上下界。任一端回绕时区间为空。

[手动按键](../../crates/simulation/src/race_driver/reset_and_coordinator.rs)和[无缝请求](../../crates/simulation/src/kart/substep/mod.rs)共用 [normal_booster_with_charger](../../crates/simulation/src/kart/boost_and_gauge.rs)。只有成功使用氮气且车辆没有运动锁时，才调用 activate_charger 检查充能次数、容量和到期时间。无缝请求的成功标记由子步写入，充能器不读取该标记。道具直接提供时长的加速和受击恢复仍走各自的入口。

| 回归位置 | 核对内容 |
| --- | --- |
| [比赛时钟](../../crates/race-engine/src/race/lifecycle/mod.rs)、[多人排期](../../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs) | 窗口两端、窗口外 1 ms、小数毫秒、整数回绕、时钟偏移和提前起跑 |
| [子步测试](../../crates/simulation/src/kart/substep/mod.rs)、[驾驶事件测试](../../crates/simulation/src/race_driver/observation_tests.rs) | 无油门时不消耗，重新踩下后只启动一次。检查 HUD 事件、充能到期时间，以及已有待激活充能时运动锁的作用 |
| [实车起步](../../crates/race-host/src/host/tests/equipment_sweep/triggers.rs)、[剧情与同场比赛](../../crates/race-host/src/world_session/m1_world.rs) | 使用 P3563 车辆和关卡资源验证装备起步、剧情与同场加速时长 |

## B3　统一驾驶内核和碰撞写入

驾驶测试使用 [Driver::new_with 和 with_kernel](../../crates/simulation/src/race_driver/mod.rs) 绑定当前车辆。旧的测试内核及其 48 个 Driver 入口已删除。需要复用测试世界时，在每次取得 World 访问权之后再借用内核，结束借用后才切换车辆或重置世界。

[剧情 NPC](../../crates/rules/src/scenario_ai/mod.rs) 的创建与重置由持有 World 的入口处理。逐帧查询使用 ScenarioParams 和已创建的车手，未初始化时返回错误。[剧情回归](../../crates/rules/src/scenario_ai/context_tests.rs) 比较常驻查询与每次重新取得查询的观察值、路线信息和输入。

| 回归位置 | 保留的依据 |
| --- | --- |
| [驾驶内核](../../crates/simulation/src/app_runtime/native_kernel.rs) | [参考数据](../../crates/simulation/src/app_runtime/driver_frame_bits.json) 来自提交 `1d0d95f` 的旧路径。五次推进覆盖正常、同时间戳和时间回退，第六次在规则回调中主动失败。按顺序从全零开始应用每组变更，每条记录依次为缓冲区序号、偏移和 f64 原始位。逐次比较 13 组完整缓冲区，另查回调顺序和失败后的状态 |
| [碰撞写入](../../crates/simulation/src/kart/substep/native.rs) | 两处比赛入口均直接调用 apply_pair_impulse。B4 移除操作 77 前用旧分派器核对预期值。现在逐位检查 512 个车辆数值与 35 个标记，包括冲量暂存区、负零和碰撞强度 |
| [同场接触](../../crates/race-host/src/world_session/m4b_contact.rs) | 检查正碰、追尾、侧碰、多车同时接触、复位、完赛与检查点恢复。累计冲量后将本车最终速度写回本帧 |

## B4　车辆物理数字命令退役

提交 `b8e8efc` 的 `crates/simulation/src/kart/commands.rs` 包含全部 90 个旧操作（0–91，缺 25、29）。旧的 C 入口、内核转发和分派表已删除。[模拟批处理](../../crates/simulation/src/app_runtime/mod.rs) 的外层编号 23 原来转发这些操作，现保留空位。包含该编号的批次在执行前整批拒绝。[主机名称表](../../crates/race-host/src/host/engine.rs) 按原下标读取，跳过空位。车辆缓冲区布局、后续操作编号和按键协议均未改变。

### 比赛入口

| 旧编号 | 当前调用与规则 |
| --- | --- |
| 26 | [多人磁铁](../../crates/race-engine/src/race/multiplayer/mod.rs) 在允许操作、按下且尚未瞄准或使用时调用 [apply_magnet_press](../../crates/simulation/src/kart/substep/native.rs)。首槽必须是 5，槽位禁用、运动锁或物理旁路都会阻止消耗。成功后槽位与禁用标记一起前移并重算氮气数量 |
| 30 | [比赛按键](../../crates/simulation/src/race_driver/reset_and_coordinator.rs) 与 [SimSession](../../crates/simulation/src/session.rs) 共用 [set_drift_pressed、set_forward_pressed](../../crates/simulation/src/kart/boost_and_gauge.rs)。独立模拟仅在漂移按键变化时传入原始方向，小喷请求走油门按下。比赛键 9 直接调用 try_instant_acceleration，键 4 仍表示倒车按下 |
| 81 | 随机能力与巨人补偿（包括[碰撞补偿](../../crates/race-engine/src/race/multiplayer/pairs/mod.rs)）调用 [grant_booster](../../crates/simulation/src/kart/rail_and_ground.rs)。依次尝试第一个可用空槽，按模式填 5 或 6。满槽时本次不发放，保留原有补偿次数与顺序 |
| 82、83 | 随机能力的正增量走 add_gauge，按原单精度顺序计算并封顶。[外层帧](../../crates/simulation/src/kart/substep/outer_frame.rs) 和库存刷新共用 publish_gauge。保留物理旁路下的提前发布及帧尾再次发布 |

**异常输入。** 槽数只允许 1、2、3。原操作 26 在槽数无效时返回无符号最大值，磁铁调用方用非零判定，仍向按键逻辑传入真且库存不变。81 在这种情况下不写入，82 不依赖槽数。该差异已在旧分派器上实测并由[回归测试](../../crates/simulation/src/kart/substep/native.rs)固定，不能据此推断原版允许无效槽数。

### 旧算法去向与保留依据

| 旧编号 | 现有权威实现和历史差异 |
| --- | --- |
| 0–12、21、24、68–74、85–89 | [子步](../../crates/simulation/src/kart/substep/mod.rs) 组织车轮、地面、空气、碰撞与积分。87–89 曾组合接触、速度集气和姿态收尾，正式顺序由 begin_in、resume_in 决定。9 的显示速度换算由 [finish_frame](../../crates/simulation/src/kart/mod.rs) 负责 |
| 13–20、22–23、27–28、31–51、79–80、90 | [加速与集气](../../crates/simulation/src/kart/boost_and_gauge.rs)、[动力学](../../crates/simulation/src/kart/dynamics.rs)、[换序](../../crates/simulation/src/kart/rail_and_ground.rs) 和帧尾仍使用底层算法。22、23、42、43 曾批量推进计时、集气和撞墙事件。39、40 的低位、高位和障碍复位计时由子步使用实际接触结果更新 |
| 52–67、75 | 轨道、特殊接触、地面加速由子步和外层帧驱动。55 判断轨道返回计时严格小于零。67 是地面类型 13 的临时加速度 6000 与阻力 0.5。75 沿前向施加地面加速，剩余毫秒减去子步秒数乘 1000 后最低为零。正式路径使用 Step 的 GROUND_BOOST_MS，旧车辆偏移 419 不再写入 |
| 76–78、84 | 76 的障碍压制到期由外层帧处理，恢复缩放看当前模式，旧入口读车辆偏移 420。77 的正式调用均写入线冲量与角冲量，旧的仅线冲量选项无消费者。78 的事件缩放仍将线速度除以 4、角速度除以 5 并设置重力除数。84 单独写车辆偏移 415 的集气投影没有消费者 |
| 91 | 超级盾牌与警灯的旧加速判定只在该入口可达，详见[道具清单中的 B4 记录](item-authority.zh-CN.md#b4-超级盾牌与警灯的加速依据)。未改动正式比赛的道具效果 |

[能力测试](../../crates/simulation/src/kart/capability_tests.rs)直接调用计时、集气、充能和双加速算法。[按键测试](../../crates/simulation/src/race_driver/observation_tests.rs)覆盖抓地模式、漂移方向、松油门保护区间和瞬间加速阈值。[受击测试](../../crates/simulation/src/race_driver/reactions/tests.rs)继续核对磁铁力与雪人阻力。[尾流测试](../../crates/race-engine/src/race/slipstream.rs)使用仅在测试夹具中启用的纵向力探针。

## B5.1　独立 AI 车队模式退役

[剧情加载](../../crates/race-host/src/story.rs)通过 `story_fleet_create` 创建剧情车队。普通剧情 NPC 和 Ex 共用 [ScenarioFleet](../../crates/rules/src/scenario_ai/mod.rs)。桌面和无窗口比赛由 `Mission::update` 发出 [ScenarioRequest::story_tick](../../crates/rules/src/scenario_ai/mod.rs)。Ex 继续复用 [Driver](../../crates/rules/src/ai/mod.rs) 的路面检测、距离计算和路径推进。

- [模式注册表](../../crates/race-engine/src/race/modes/mod.rs)已移除 `ai-fleet`。剧情车队创建已改用类型化配置，见 B7.3。直接调用和[帧内调用](../../crates/race-engine/src/race/modes/context.rs)均已删除独立车队的 `schedule`、`hook`、`observe`、`finishes` 分发。
- 当时另有赛事实例绑定入口 `race_ai_bind`，已在 B5.3 移除。
- [resident_owner_stats](../../crates/race-engine/src/session_api/diagnostics.rs) 的模式统计删除独立 AI 车队计数，依次返回总数、比赛绑定数、独立模式数。后续诊断字段前移一位。

模式测试覆盖旧入口拒绝注册、Ex 类型化路线创建、初始化、观测和释放，以及帧内直接读取剧情车队状态。

## B5.2.1　普通 AI 车队退役准备

[普通路径 AI 车队退役清单](../archive/ai-fleet-retirement.zh-CN.md)以 `ef50d10` 为源码基准，记录资源参数、发车与选路、排名追赶、逆行与脱困、碰撞公式和五项直接测试的去向。这些记录只说明旧实现，尚未核实 P3563 的原版行为。

未找到起跑状态 1 的激活路径，不把 1.8 倍上限当作已生效的玩法。周期追赶、随机选路、分阶段脱困和玩家碰撞响应均随旧车队归档。

## B5.3　普通 AI 独立车队退役

仓库内没有生产调用方绑定普通车队。已删除 `race_ai_bind`、`bind_ai`、`Fleet`、`AiParams`、`AiAccess` 和车队专属规则。资源参数的解析与历史算法见[退役清单](../archive/ai-fleet-retirement.zh-CN.md)。

| 比赛路径 | 当前行为 |
| --- | --- |
| [计时与同场车手](../../crates/race-engine/src/race/lifecycle/orchestrator/resident.rs) | `resident::advance` 直接推进，保留倒计时、起跑解锁、传送与完赛逻辑。训练与检查点不再检查已删除的车队字段 |
| [正式剧情](../../crates/race-host/src/story.rs) | `Mission::update` 驱动车队。桌面表现用同一车队 ID 读取姿态和表现输入 |
| [课程规则](../../crates/rules/src/scenario_ai/course.rs) | 保留课程目标、停车条件和完赛登记。普通剧情按关卡目标独立判胜 |
| [多人](../../crates/race-engine/src/race/multiplayer/mod.rs) | 保留远端车辆配对、起跑前锁定时钟和[回放车队磁铁候选](../../crates/race-engine/src/replay/fleet.rs)。多人快照移除原本为空的 `mode.ai`，[诊断](../../crates/race-engine/src/session_api/diagnostics.rs)移除 `aiActors`，保留 `scenarioActors` |

路线测试已迁至 [KAP 解析](../../crates/resources/src/ai.rs)和[车队校验](../../crates/rules/src/scenario_ai/context_tests.rs)。路面与[两项存储测试](../../crates/rules/src/ai/storage.rs)保留，周期追赶测试归档。[新增回归](../../crates/rules/src/scenario_ai/context_tests.rs)固定了移动道路低于静态道路时的道具落点和车辆路面选择。

## B5.4–B5.6.3　剧情驾驶与环境查询

[剧情车队](../../crates/rules/src/scenario_ai/mod.rs)按车位和路径编号构造 `Driver`。比赛依次推进行驶、路线和接触。车手状态保存在当前模拟世界，车辆与道具共用 [Environment](../../crates/rules/src/ai/environment.rs)。

### 路面与接触

- 普通与 Ex 初始落地、普通行驶贴地、Ex 路面法线、香蕉皮和地雷只选道路。Ex 地面状态和复位候选额外比较障碍物。移动道路内部等距时允许替换，障碍物与道路等距时保留道路。
- [刚体响应](../../crates/rules/src/scenario_ai/collision.rs)共用接触点、惯量和冲量计算。普通剧情在盒体重叠时求解，即使正在分离，角响应倍率为 0.02。Ex 要求相向，角响应倍率为 0.05，只在与玩家检测重叠时放大 Ex 的水平半尺寸至 1.1 倍。接触臂仍按原尺寸计算。多人保留旋转项绝对值和角响应长度上限。
- [剧情接触](../../crates/rules/src/scenario_ai/contact.rs)管理对手、推移方向、强度和时间。碰撞回调先更新玩家冲量，再以写回的速度计算推移强度。重复接触同一对手不重置推移，玩家仍可再次收到冲量。开始时间在后续有效更新登记，超过期限才解除。
- [普通车](../../crates/rules/src/scenario_ai/actor.rs)不互推。接触持续 500 ms，内部车速继续更新，正常行驶距离与输出速度向量减半。减速停车时仅速度向量减半。推移在贴地前按抛物线逐步施加，250 ms 达到峰值，不再乘步长。
- Ex 车互碰时要求双方速度长度都严格在 0 与 100 之间。换对手可重新开始推移。最长持续 1000 ms，迎面墙体或障碍碰撞可提前清除。方向对齐度调节路线距离，影响在 500 ms 最大，到 1000 ms 归零。直接推移在路径更新后按时间步长计算，独立于道具减速。

### Ex 路径与观测

[转向](../../crates/rules/src/ai/path.rs)的 1–4 类弯道锁存起点和左右方向。偏移从零增长至 1000 ms 的 0.6，再于 3000 ms 回零。持续转向中弯道降速量乘 1.2，速度系数下限维持 0.7。3000 至 3700 ms 允许进入状态 2，保留状态 15。结束时只清除状态 2。该状态本身不触发玩家漂移、集气或额外加速。

[路径推进](../../crates/rules/src/ai/mod.rs)保存路线方向供下一步使用。转向和碰撞可以改变车身朝向，路线方向仍取自路径采样。[观测](../../crates/rules/src/scenario_ai/view.rs)中的 `turnOffset` 取代旧常量 `turnCounter`，`turning` 和 Ex 接触信息读取实时状态。路径位置在直接推移前采样，外层车手位置包含推移。接触时 `contactAt` 为 0 表示尚未开始计时。

[规则回归](../../crates/rules/src/scenario_ai/context_tests.rs)检查冷却内重复冲量、行驶和停车距离、Ex 同类接触、计时、朝向和落地。[几何测试](../../crates/rules/src/scenario_ai/collision.rs)区分三种求解策略。[道路](../../crates/rules/src/ai/environment.rs)和[路径](../../crates/rules/src/ai/path.rs)测试覆盖等距、遮挡、连续分类和时间边界。这里记录项目行为与回归范围，未进行原客户端逐帧对照。

### B5.6.1　Ex 坡度与行驶距离

[剧情行驶](../../crates/rules/src/scenario_ai/actor.rs)先更新车速和地面检测结果，再由 [Driver::distance](../../crates/rules/src/ai/mod.rs) 计算正常行驶距离。坡度只改变沿路线走多远，不写回车速。普通剧情车不经过此计算。

- 取上一步保存的路线方向的竖直分量 `z`，时间步长 `dt` 以秒计。基础距离为车速乘步长，再乘弯道、路面和道具倍率。
- 方向向量为零时直接用基础距离，保留坡度系数。水平行驶有有效方向，仍计算接触倍率。
- 坡度系数 `K` 初值为 6。本步距离为 `max(基础距离 × 0.2, 基础距离 × 接触倍率 − z × dt × K)`。上坡缩短距离，下坡增加距离。
- 下步系数按本步的 `z` 和地面检测结果更新。`abs(z) < 0.1` 时重置为 6。达到阈值后，未检测到地面且 `z < 0` 时乘 `1.3^dt`，其余情况乘 `1.05^dt`。系数不设上下限。
- 强制停车沿用独立的减速距离，跳过坡度计算和系数更新。

[距离测试](../../crates/rules/src/ai/mod.rs)覆盖水平、缓坡、连续坡道、正负阈值、离地、道具与接触叠加及距离下限。[比赛回归](../../crates/rules/src/scenario_ai/context_tests.rs)检查路线采样时序、转向后方向保留与坡道停车。

### B5.6.3　Ex 起步、加速器与停车

每辆车在达到自己的发车时间后，第一次更新时登记起步时刻，时间步长为零。状态 1 从当步开始计时。满 2000 毫秒时，先清除仍在生效的状态 1，再计算本步车速。期间若被其他状态覆盖，起步加成不会重新出现。

[车速计算](../../crates/rules/src/scenario_ai/actor.rs)以关卡配置的基础车速和加速度为准。下表按顺序匹配，弯道系数参与距离计算，车速上限单独计算。

| 本步加速前的状态 | 加速度倍率 | 车速上限倍率 | 已达或超过上限 |
| --- | ---: | ---: | --- |
| 起步状态 1，含同时开启加速器 | 2 | 1.8 | 保持车速 |
| 加速器生效且处于转向状态 2 | 1.3 | 1.2 | 保持车速 |
| 其他加速器生效期间 | 1.3 | 1.5 | 保持车速 |
| 常规行驶 | 1 | 1 | 收回至基础车速 |

1. [路面判定](../../crates/rules/src/ai/mod.rs)先处理新触发的 JM、BS、DJ，触发当步取消加速器。路面计时期间再次开启加速器不会被同一触发反复取消。轨道标记 `rail` 单独影响距离。
2. 按表更新车速，再计入外力并计算距离。[导弹波及](item-authority.zh-CN.md)暂停加速时，起步和加速器都不能提高车速。解除后能否提速仍取决于当前上限。
3. 正常行驶即使车速或步长为零也采样路径，更新方向、转向和接触。零车速时仍可能有下坡位移。步长为零、距离为零或位置未变时，路径速度向量为零。
4. 路径推进后，仍有加速器时写入状态 3 并将路面倍率置为 1。严格超过期限才清除加速器并回到状态 0，因此刚越过期限的那一步仍使用加速器。观测中的 `boosting` 取自当前加速器记录。
5. 强制停车单独按基础加速度减速至零，以减速后的车速乘步长推进，跳过坡度、接触、弯道、道具和路面的距离倍率。停车减至零时不再推进路径。

[比赛回归](../../crates/rules/src/scenario_ai/context_tests.rs)覆盖错开发车、起步和加速器重叠、转向限速、超速保持、到期边界、路面取消、零车速下坡和带道具减速的停车。范围限于剧情 Ex，未引入其他比赛模式的跟随或追赶倍率。

## B5.7.3　剧情车车接触

[桌面](../../crates/race-host/src/desktop.rs)和[无窗口比赛](../../crates/race-host/src/lib.rs)先推进玩家，再调用 [Mission::update](../../crates/race-host/src/story.rs)。每个模拟修订只处理一次。剧情时间以发车为零点。[`StoryTick`](../../crates/rules/src/scenario_ai/command.rs) 依次调用 [drive_all、update_courses、finish_step](../../crates/rules/src/scenario_ai/mod.rs)，先更新所有车辆，再更新路线，最后处理车辆接触并登记赛道障碍。已移除剧情车队的 `diagnostic-hook` 命令。

| 对象 | 规则 |
| --- | --- |
| 玩家与普通 NPC | 车身盒重叠即可进入响应。普通 NPC 之间不互推 |
| 玩家与 Ex | Ex 已发车，速度长度严格在 0 与 100 之间，并且双方相向。仅此组合扩大 Ex 的水平检测范围 |
| 两辆 Ex | 两车都满足 Ex 资格，原尺寸车身盒重叠即可。玩家受保护期间仍配对。没有普通与 Ex 混合推移 |

[接触算法](../../crates/rules/src/scenario_ai/contact.rs)当步更新玩家物理速度，NPC 从下一次有效行驶更新开始计时。相同比赛毫秒重复投递只读取结果。玩家道具资格和碰撞资格共用 [Driver::story_interaction](../../crates/simulation/src/race_driver/reactions.rs) 的重置检查。玩家受击动画只暂停车辆碰撞，保留既有道具资格。NPC 受控停车、动作播放或脱困保护期间跳过配对，单纯减速仍可参与。道具 `contact-drag` 独立处理。

[Ex 脱困](../../crates/rules/src/scenario_ai/actor.rs)从第一次有效恢复更新计时。超过 500 ms 重新定位，超过 1000 ms 恢复行驶，超过 3000 ms 恢复车车接触。三个边界取严格大于，使用同一起点。普通剧情沿用原有重定位流程。

**证据范围**　P3563 常规车辆组合、行驶与接触顺序、Ex 恢复分段依据静态核查。正式剧情仅在比赛进行中、时间为正且玩家未完赛时检测接触，另排除未到发车时间和已过终点的 NPC。倒计时、完赛和特殊道具的资格映射采用项目现有阶段与受控状态，未逐帧核实全部原版例外。

**回归**　[规则测试](../../crates/rules/src/scenario_ai/context_tests.rs)覆盖重复投递、发车、受控、完赛、Ex 互撞和恢复边界。[实包测试](../../crates/race-host/src/story/outcomes.rs)在普通和 Ex 关卡中设置玩家接近 NPC 的初态，经正式比赛入口检查玩家速度、重复更新与下一步 NPC 推移。测试使用项目模拟，未进行原客户端逐帧对照。

## B5.7.4　剧情车辆状态与观测

[车队](../../crates/rules/src/scenario_ai/mod.rs)只在请求观测时生成独立快照。Ex 行驶时单独保留推移前的路径位置，重新定位时一并更新。取消加速、眩晕或重定位后，下一次观测直接读取当前驾驶状态，已经交出的快照保持不变。

| 数据 | 权威来源与边界 |
| --- | --- |
| 位置 | `state.position` 是最近的 Ex 路径采样，外层 `position` 包含车辆推移或道具动作。赛道过线、路径推进和画面插值使用不同坐标或采样时刻，各自保留上一位置 |
| 车速、速度向量、转向和状态码 | [Driver 的 State](../../crates/rules/src/ai/mod.rs) 保存实时数值。观测不再读取另一份常驻 Ex 状态 |
| 道具减速 | [update_speed_effects](../../crates/rules/src/scenario_ai/actor.rs) 直接更新 `acceleration_eased_factor`。距离计算和观测共用该值。普通车仍按路线限速行驶 |
| 加速 | 一次加速同时记录起点与持续时间。表现按含截止时刻的时间窗判断，Ex 行驶保留先消耗本步、再检查到期的顺序 |
| 车身姿态与表现输入 | 相机和场景共用 `Actor::pose`。测试与正式场景共用 `ScenarioParams::actor_input`，道具动作矩阵和插值历史仍由表现路径处理 |

剧情车队移除仅供测试使用的 `pose`、`observe-pose`、`sample`、`route-tag` 命令，以及固定输出的 `lateral`、`suppressTurnStatus`、`easedFactor`。保留实际参与运算的 `lateralDecay` 和 `accelerationEasedFactor`。其他模式的同名接口不受影响。

[车辆存储](../../crates/rules/src/ai/storage.rs)移除仅由测试读取的逐车修订计数和整队写回。保留世界、实体有效性、重复借用检查及关卡指定顺序。[回归](../../crates/rules/src/scenario_ai/context_tests.rs)覆盖碰撞前后位置、加速到期、取消加速、停车状态、朝向、道具减速恢复和路线标签。

## B5.7.5　剧情比赛直接传递车辆数据

[Mission::update](../../crates/race-host/src/story.rs) 每步只取一次车队观测。桌面和无窗口比赛通过 [story_fleet_command](../../crates/race-host/src/host/engine.rs) 传递 `ScenarioRequest`。[引擎](../../crates/race-engine/src/race/modes/mod.rs) 调用同一车队的 `apply_in_world`，即使命令失败也会把车队放回原处。

- 过线、领先距离和[道具判定](../../crates/race-host/src/story/items.rs)共用本步的 [ScenarioObservation](../../crates/rules/src/scenario_ai/view.rs)。车辆位置、朝向、路线和 Ex 标记直接来自观测。道具定位和受击动作共用 `kart_anchor`，保留各自的直立处理。
- NPC 加速、磁铁拉力和[命中反应](../../crates/race-host/src/story/items/motion.rs)在取完观测后送回同一车队。NPC 使用发车后的比赛时间，玩家继续走本地驾驶接口。道具不触发额外的车队推进。
- 车队创建时仍读取关卡配置。车队推进和 NPC 道具反应统一由[规则核心](../../crates/rules/src/scenario_ai/command.rs)处理。正式比赛不再逐帧编码、解析整队数据或 NPC 道具指令。

[引擎回归](../../crates/race-engine/src/race/modes/mod.rs)检查重复时间、无效车位、加速和类型化观测的一致性。[剧情实包回归](../../crates/race-host/src/story/outcomes.rs)检查比赛结果和车辆接触。[道具测试](../../crates/race-host/src/story/items/stage_tests.rs)和[受击测试](../../crates/race-host/src/story/items/motion.rs)直接使用比赛返回的车辆数据。

## B5.7.6.1　驾驶和道具测试使用正式接口

[剧情比赛](../../crates/race-host/src/story.rs)和[规则测试](../../crates/rules/src/scenario_ai/context_tests.rs)都通过 [ScenarioRequest](../../crates/rules/src/scenario_ai/mod.rs) 传递驾驶和道具指令。引擎已拒绝下表中的旧车队 JSON 命令。其他模式的同名命令不受影响。

| 行为 | 正式入口 | 已删除的 JSON 命令 |
| --- | --- | --- |
| 推进车队并取得本步观测 | `story_tick` | `story-tick` |
| 加速、磁铁拉力、强制移动 | `boost`、`pull`、`force_zone` | `boost`、`pull`、`force-zone` |
| 接触减速、停车、受击动作 | `contact_drag`、`stop`、`affect` | `contact-drag`、`stop`、`affect` |
| 施加和清除道具速度效果 | `item`、`clear_item` | `item`、`clear-item` |

[规则分发](../../crates/rules/src/scenario_ai/command.rs)仍检查车位、磁铁拉力、强制移动时长和受击时间。回归覆盖旧命令拒绝、无效输入不打断加速、同一时刻重复推进、接触、受击和恢复。完整比赛帧测试比较车辆观测、课程结果和表现输入的逐位值。

## B5.7.6.2　课程判胜、陷阱和投放

[课程规则](../../crates/rules/src/scenario_ai/course.rs)集中处理驾照和驾校目标。课程测试通过 `record_course_finishes` 登记过线车辆，通过 `info_in_world` 读取目标与结果。[Mission::update](../../crates/race-host/src/story.rs) 仍独立判定普通剧情胜负。

圈数严格超过目标圈数才算过线。同一时刻先登记玩家，再按车队顺序登记 NPC。每人只记录一次，首位确定后不再更改。`ai-0` 指车队中的第一辆 NPC。

| 课程 | 达标条件 | 失败条件 |
| --- | --- | --- |
| 驾照 33 | 道具编号 0、7 或 13 命中 `ai-0` | `ai-0` 已完赛且没有上述命中记录 |
| 驾照 34 | 为 `ai-0` 挡下编号 13 的道具，并记录飞碟解除 | 任一 NPC 过线。即使已达标也独立检查 |
| 驾照 42 | 首位属于 0 队，玩家算 0 队 | 首位属于其他队 |
| 驾校 15、26 | `ai-0` 第一 | 其他人第一 |
| 驾校 22 | 玩家第一 | `ai-0` 第一 |

- `assign_traps` 首次分配四个陷阱，只允许 1 队的 NPC 索引 1、2。`claim_trap` 只让比赛中尚未过线的指定车辆触发一次。标签 `trap1` 至 `trap3` 返回 3 个选项，`trap4` 返回 4 个。重开课程会清除分配、命中、保护、解除和完赛记录。
- `item_placements` 从实际车辆读取位置和朝向，通过[路面查询](../../crates/rules/src/ai/environment.rs)复用[道具几何](../../crates/rules/src/race_items/geometry.rs)。地雷沿横向偏移 +6、0、−6 分别向下投影，单侧落空不影响其他点。地面道具和地雷均返回 Z 轴朝上的坐标。
- 命中、格挡、解除飞碟、陷阱和投放的类型化接口由[回归用例](../../crates/rules/src/scenario_ai/context_tests.rs)直接调用，未新增正式比赛事件来源。旧车位 JSON 数字拼写用例随协议退役，通用数字校验仍由 [json_number](../../crates/rules/src/json_number.rs) 覆盖。

本次移除 `receive`、`cleared-ufo`、`finish`、`mine-placements`、`ground-item-placement`、`trap-assignments`、`trap`。

## B5.7.6.3　剧情车队 JSON 命令退役

[引擎模式测试](../../crates/race-engine/src/race/modes/mod.rs)验证剧情车队拒绝 JSON 命令。帧内测试分发已在 B7.1 删除。原有 21 个命令全部退役。[规则核心](../../crates/rules/src/scenario_ai/mod.rs)直接接收 `ScenarioRequest`，返回 `ScenarioResponse`。关卡加载仍解析一次配置，车辆观测和课程结果仍可序列化。

| 退役命令 | 现有职责和入口 |
| --- | --- |
| `configure` | [剧情加载](../../crates/race-host/src/story.rs)在创建车队时一次传入车辆、路线和赛道配置。删除无人调用的二次配置补丁 |
| `initialize` | `apply_in_world` 按需调用 `initialize_in_world`。单独观测和强制移动都不会创建车辆 |
| `reset` | [会话重开](../../crates/race-host/src/host/session.rs)释放上一局的车队，下一局由任务重新创建。B5.8.4 已删除旧课程的原地重开入口 |
| `info` | `ScenarioParams::info` 和 `info_in_world` 读取同一套课程结果 |
| `observe` | 正式比赛直接使用 `story_tick` 返回的观测。单独查询可用 `ScenarioRequest::observe` 或 `ScenarioParams::observe`，均不推进比赛 |

引擎回归逐一拒绝旧命令，随后核对车队观测保持不变。[规则回归](../../crates/rules/src/scenario_ai/context_tests.rs)覆盖首次初始化、非法车位、跨世界释放保护、重开后车辆状态及陷阱分配的恢复。

## B5.8　旧课程车队调度已退役

B5.8.1 以 `3741e72` 为基线，B5.8.2 迁移驾驶测试，B5.8.3 核对表现和回放，B5.8.4 删除旧绑定、查询和调度。**[Mission::update](../../crates/race-host/src/story.rs) 通过 [story_tick](../../crates/rules/src/scenario_ai/command.rs) 统一推进剧情车队。** 已移除玩家车辆协调器中的旧 NPC 分阶段推进。

### 车队创建、表现与重开

| 环节 | 当前来源及边界 |
| --- | --- |
| 创建和首帧 | `AiKart` 任务在首次更新时创建车队并将 ID 存入 `session.story_fleet`。首帧可以在发车前初始化车辆。[桌面](../../crates/race-host/src/desktop.rs)先更新任务，再通过 [WorldScene::update_story](../../crates/race-host/src/host/world.rs) 设置场景绑定，最后绘制 |
| 参与者和小窗 | 绑定值最高位标记剧情 NPC，低位是从 1 开始的车位。[map_story_fleet_result](../../crates/race-engine/src/session_api/map_and_actors.rs)写入车队 ID 和表现时间。[参与者](../../crates/race-engine/src/world/scene/participants.rs)只读该车队的姿态和表现输入，缺少绑定时拒绝读取。[小窗](../../crates/race-host/src/host/world/insets.rs)直接按 ID 查询 |
| 重开 | [会话](../../crates/race-host/src/host/session.rs)释放旧车队。[场景重置](../../crates/race-engine/src/world/scene/commands_and_actors.rs)保留车位，清除 `participants.story` 和待发布结果。[引擎测试](../../crates/race-engine/src/race/modes/mod.rs)覆盖旧 ID 失效、新车队首帧前无姿态、首帧后姿态可用 |
| 镜头、旗帜和小地图 | [镜头](../../crates/race-engine/src/camera_owner.rs)、[旗帜](../../crates/race-engine/src/world/scene/flag.rs)和 [HUD 标记](../../crates/race-engine/src/hud/scene/mod.rs)已移除按比赛会话反查车队的路径。[剧情排名](../../crates/race-host/src/host/hud.rs)仍使用 NPC 距离，小地图仍不提供 NPC 位置 |
| 多人和回放 | [发送端](../../crates/race-engine/src/replay/sender.rs)删除未使用的 AI 列表。[网络查询](../../crates/race-engine/src/replay/io.rs)保留远端车手位置和发送频率判断。[多人配对](../../crates/race-engine/src/race/multiplayer/mod.rs)和[驾照金币](../../crates/race-engine/src/race/license_coins.rs)继续使用[车辆协调器](../../crates/simulation/src/race_driver/reset_and_coordinator.rs) |

### 课程边界

- B5.8 已移除 `aiHandle` 和 `aiState`。B6.4 退役旧动作协议后，课程核心仍区分失败输入 `ai_failed` 和目标输入 `goals_met`。
- 原课程在玩家提交路线前行驶，玩家路线事件后更新 NPC 路线，障碍配对后登记完赛。旧发车基准来自 `life.word(2)`。共享[行驶](../../crates/rules/src/scenario_ai/actor.rs)和[接触](../../crates/rules/src/scenario_ai/contact.rs)仍按 `now >= base - start_tick` 检查资格，普通剧情基准为 0。
- 玩家路面不再检查旧车队句柄。普通路线车仍精确匹配 `boostAI{index}`。驾校 15、26 的第一辆 NPC 在倒计时跨越 `boostAI` 前缀标签时也能获得 3000 ms 加速，允许 `event:` 前缀。

### 回归去向

[车队测试](../../crates/rules/src/scenario_ai/context_tests.rs)共 54 项。原有 19 项依赖旧调度，B5.8.2 后剩 4 项（含新增的两项阶段测试），B5.8.4 后为 0。下表列出原有 19 项的去向。

| 数量 | 原有测试函数 | 当前入口和断言 |
| --- | --- | --- |
| 2 | `player_impulses_repeat_but_do_not_refresh_the_route_push`、`route_contact_halves_motion_but_not_cruising_speed_or_stop_distance` | 正式帧下，静止 NPC 连续三次受撞，玩家速度依次为 3、0.9、0.27。推移在第二帧开始，第三帧不刷新。另测位移减半、巡航速度及停车距离 |
| 1 | `fleet_only_pairs_moving_ex_cars_and_does_not_restart_same_contact` | 直接调用 `finish_step`，避免行驶覆盖预设的速度边界。用已有 `story_tick_pairs_only_moving_ex_cars_while_player_is_protected` 验证整帧配对 |
| 1 | `ex_start_uses_the_first_eligible_tick_and_ends_before_the_two_second_step` | 用 `drive_all` 的课程时钟（基准 1000，偏移 100）与正式帧（基准 0，偏移 −900）分别验证 899/900 ms 发车和 2899/2900 ms 起步切换 |
| 3 | `ex_boost_uses_the_incoming_turn_status_and_expires_after_motion`、`ex_boost_preserves_overspeed_until_normal_driving_resumes`、`ex_surface_cancels_boost_only_on_activation_before_accelerating` | 用 `ScenarioRequest::boost` 和正式帧检查入弯状态、先行驶后到期、超速保持和路面取消时机 |
| 2 | `ex_coasting_at_zero_speed_still_advances_downhill_and_zero_dt_clears_velocity`、`ex_uses_the_previous_route_slope_until_forced_to_stop` | 保留下坡、上一帧坡度和停车断言。零时间差行驶会清空速度向量，同一毫秒的已处理比赛帧则只读观测，两者分开测 |
| 1 | `ex_path_observation_precedes_scenario_contact_offset` | 同时检查路径采样、接触后位置和观测字段，避免用最终位置覆盖路径状态 |
| 2 | `items_and_drivers_prefer_the_lower_moving_road`、`npc_route_crossing_does_not_dispatch_or_reject_local_rider_item_callbacks` | 正式帧验证移动道路选择和落地限幅。预设跨段位置后直接调用 `update_courses`，保留移动前的位置，验证 NPC 不触发玩家道具事件 |
| 3 | `license_33_requires_an_eligible_hit_on_the_first_rival`、`license_34_requires_protection_and_ufo_clear_in_the_same_attempt`、`license_42_latches_the_winning_team_and_orders_simultaneous_finishes` | `course_result` 直接调用 `record_course_finishes`。验证目标、重开、首位锁定及同刻过线顺序，阶段门槛单独测 |
| 3 | `team_school_only_accepts_the_teammate_first`、`school_route_boost_applies_only_to_the_teammate_during_countdown`、`school_rival_uses_authored_grid_and_first_finish` | 判胜直接检查课程结果。后两项分别直接调用 `update_courses` 和 `drive_all` 验证倒计时加速、发车格和提前发车 |
| 1 | `scheduled_scenario_queries_match_cold_actor_route_and_input_bits` | 两种访问方式都提交完整帧，比较观测、课程结果和 64 个表现输入的位值。时间序列为 100、200、200、199、400 ms |

新增的两项测试直接覆盖[课程规则](../../crates/rules/src/scenario_ai/course.rs)，不经调度器。

- `course_stop_requires_an_explicit_failure_in_the_result_phase` 检查 `CoursePhase::requests_stop`，只有结算阶段明确失败才请求停车，同时检查速度。倒计时或比赛中收到失败标记、结算成功或未判定都不会触发。
- `course_finishes_are_registered_only_while_racing` 验证倒计时不登记、比赛中登记、结算后不追加完赛车手。

## B6.1　课程规则与测试归属

[课程规则与测试保留清单](course-rules.zh-CN.md)记录驾照目标、教学时序、靶标、引导箭头、金币、车队判胜、结果发布及各自的输入和测试去向。

- 正式剧情由 [Mission::update](../../crates/race-host/src/story.rs)判胜。B6.1 时旧课程绑定仅由测试建立，B6.4 已移除。
- 驾照按 `objective.criterion` 选择目标。旧测试轮换 11 个未生效的 `examId`，实际只覆盖无目标时离开赛道。车队课程仍按 `config.exam` 选择规则。
- [驾照判胜测试](../../crates/rules/src/lesson/course/tests.rs)将 10 种目标与 10 组输入交叉验证，只有匹配的 10 组成功。每种目标再测达标、过线和离开赛道同帧时失败。无目标、碰撞上限和连续导弹提前完成另测。这些是判定用例，未验证每门课程的自然事件采集。
- P3563 [实包回归](../../crates/race-host/src/story/outcomes.rs)在 B6.1 抽测 7 个剧情关卡，B6.2 跑完 42 个默认关卡。两轮均另测同帧完赛，不计入驾照覆盖。[结果发布测试](../../crates/race-engine/src/race/lifecycle/orchestrator/sideband_tests.rs)保留重开、单次事件和多人结果。

## B6.2　课程判胜移入规则核心

- [LicenseObjective::completed](../../crates/rules/src/lesson.rs)判断单项目标。[CourseFrame::decide](../../crates/rules/src/lesson/course.rs)统一处理离开赛道、教学优先、提前成功、碰撞、超时、关联阶段和过线。判定只使用当前帧，返回继续、推进教学或完赛。
- 发车时刻、比赛计时起点、教学动作和结算边界见[课程保留清单](course-rules.zh-CN.md)。正式剧情仍由 `Mission::update` 判胜。
- [规则测试](../../crates/rules/src/lesson/course/tests.rs)直接验证目标解码、同帧优先级、偏移计时、路线提示和结果发布时间。

## B6.3.1　正式剧情淘汰赛排名

[Mission::update](../../crates/race-host/src/story.rs)按车位采集圈数和连续距离，本车为 0，录像对手从 1 开始。[Knockout::update_from_progress](../../crates/rules/src/lifecycle_rules/knockout.rs)依据规则自身的淘汰名单计算名次，沿用既有判胜逻辑。`report.retired` 只接收结果。重开直接调用 `Knockout::reset`，清空淘汰名单和胜负标志，淘汰圈数恢复为 1。

| 模式 | 判定顺序 |
| --- | --- |
| 共同 | 已有结果不再改变。本车圈数超过总圈数时先判完成，所以本车和对手同帧过线时本车完成 |
| `rank` | 连续距离从大到小排，沿用 `f64::total_cmp`。相等时车位编号大的在前。已淘汰车辆仍在名单内，不占名次。仍在比赛的对手过线则本车失败。否则按排名顺序淘汰落后于本车的对手，本车第一时完成 |
| `lap` | 无需排序。未淘汰的车中，只有一辆圈数不超过当前阈值时，淘汰该车并推进一次阈值。本车被淘汰即失败。即使只剩本车，也要过线才完成 |

[规则测试](../../crates/rules/src/lifecycle_rules/knockout/tests.rs)覆盖同距、淘汰顺序、名次连续性、已淘汰对手过线、逐圈淘汰、重开和无效输入。[实包测试](../../crates/race-host/src/story/outcomes.rs)用 `chapter1:11:0` 加载录像并模拟本车完赛，重开后比较完整报告。此项只验证关卡接入和结算。

旧课程按输入顺序处理同距的路径已随 B6.4 退役。[回放榜单](../../crates/race-hud/src/rank.rs)的完赛时间排序和[车队课程](../../crates/rules/src/scenario_ai/course.rs)的同帧过线登记继续独立。

## B6.3.3.3　正式剧情追逐与逃脱

**[Pursuit](../../crates/rules/src/lifecycle_rules/pursuit.rs) 是正式剧情 Tracing 和 Escape 的唯一判胜入口。** [Mission::update](../../crates/race-host/src/story.rs) 每个模拟修订只处理一次，由 [StoryPursuit](../../crates/race-host/src/story/pursuit.rs) 采样并记录核心返回的原因、胜负和本车用时。这两类关卡跳过通用超时与过线判定。Shadow 和 KnockOut 沿用各自规则。

### 本车名次从哪里来

- [路线资源](../../crates/resources/src/track_summary/route.rs)生成路段顺序号。[加载入口](../../crates/race-host/src/host/bootstrap.rs)保留每段的 `sequenceIndex`，按本车和录像所在的段分别查询。岔路可能同序，不能直接比较数组下标。
- [比赛观测](../../crates/race-host/src/host/session.rs)保留路线原始圈数，起跑线上可以是 0。HUD 仍从第 1 圈开始显示。录像使用同一时刻的路线采样。两车仍在赛道上时，依次比较有符号圈数、无符号路段顺序、单精度段内距离，大者在前。单录像剧情的两车排序身份相同，完全相等时本车仍为第一。连续距离差只供报告和显示。
- 关卡加载要求有效录像，第一位录像车手占用对手槽。桌面将录像交给表现层后，任务仍持有采样器。对手晚出发、尚未移动或未绘制都不会清空该槽。采样错误上报。规则核心也支持空槽，此时跳过本步对手检查。

### 每步判定顺序

| 顺序 | 判定 |
| --- | --- |
| 倒计时和发车 | 倒计时不判胜负。以首次进入比赛阶段识别发车，允许本车用时恰好为 0 或已经为正。该步只执行更新后的检查并保存首份排名 |
| 正常比赛前置 | 追逐读取上一步保存的名次，第一即可成功，无需曾经落后。两种模式均允许本车过线成功。超时或此前留下的失败优先于这两项成功 |
| 仍在比赛且对手存在 | 单精度计算两车三维距离并除以 8。严格超过配置上限时，追逐记下失败，逃脱直接判胜 |
| 逃脱刷新排名后 | 严格晚于公共起跑时刻且刷新后失去第一时记下失败。只有仍在比赛才会在下次判定消费该标志，不能翻转已成立的逃脱成功 |
| 结算和重开 | 宿主收到一次 `Finish` 即锁定报告。桌面沿用现有展示流程，无窗口比赛沿用提前结束流程。宿主不再推进已判定的核心，也不重复消费独立规则测试中的延迟 `Publish`。重开清空名次、失败标志、结果、录像采样和会话路线 |

起跑偏移为正表示本车晚出发。公共起跑后的经过时间等于本车用时加偏移。录像时长非零时，追逐将公共经过时间与录像时长比较，逃脱将本车用时与录像时长加偏移绝对值比较，均以严格超过为超时。核心不推进时钟或录像。

[自动化测试](../../crates/rules/src/lifecycle_rules/pursuit/tests.rs)覆盖 14 组边界，包括距离和对象存在性 4 组、追逐 3 组、逃脱 3 组、过线冲突 1 组、时限与发布 3 组。另测发车切换、重开和排名比较。

[P3563 实包回归](../../crates/race-host/src/story/outcomes.rs)用真实关卡和录像加载比赛，脚本控制本车观测。`story_p3563_outcomes` 包含 4 个追逐和 4 个逃脱关卡，桌面特性开启时重开比对完整报告。`story_p3563_pursuit_launch_and_delayed_failure` 专测倒计时、零毫秒发车、同一步去重、发车即领先、追逐失联、提前逃脱和公共起跑后的延迟失败。原版依据为 P3563 静态核对。实包回归验证 OpenKart 接入，不代表原客户端实测。

## B6.3.4.2　旧课程 Challenger 已退役

以 `ddd34a5` 为删除前基线。仓库内没有正式比赛创建或绑定旧 `challenger-lifecycle`。已删除该模式、回调状态机、追逐句柄、追逐专属回放采样和课程判胜中的追逐标志。正式剧情保持以下分工。

| 行为 | 现有入口与边界 |
| --- | --- |
| Tracing、Escape | 上节的 [Pursuit](../../crates/rules/src/lifecycle_rules/pursuit.rs) 负责判胜。对手先过线本身不直接判负。将来若支持独立挑战者模式，需单独处理本车未过线时对手先过线的情况 |
| Shadow | [关卡装载和判胜](../../crates/race-host/src/story.rs)让本车和录像同时起跑，以录像成绩为时限。详见 B6.3.4.3 |
| 录像与淘汰赛 | [回放路线](../../crates/race-engine/src/replay/routes.rs)仍推进录像。正式剧情淘汰赛见 B6.3.1 |

[赛道准入](../../crates/resources/src/track_admission/mod.rs)中的 `challenger` 是资源分类，继续保留。旧协议测试去向和剩余课程覆盖见[课程规则清单](course-rules.zh-CN.md)。

## B6.3.4.3　Shadow 起跑与时限

- [关卡装载](../../crates/race-host/src/story.rs)忽略 Shadow 的 `startOffset`，时限直接取 KSV 的 `bestTimeMs`。Tracing、Escape 和 KnockOut 仍按关卡配置读取偏移。
- [录像播放](../../crates/race-host/src/host/ghost.rs)仍调用 `story_offset(0)` 对齐发车时刻。零表示不额外提前或延后对手，录像本身的倒计时仍要跳过。
- [通用判胜](../../crates/race-host/src/story.rs)允许压线过关。用时等于时限且尚未过线时继续比赛，超过时限即使同帧过线也判超时。

[实包测试](../../crates/race-host/src/story/outcomes.rs)用奥林匹斯第 9 关（`chapter_olympos:9:0`）和第一章第 3 关做对照。前者不再因 `-3000` 多出 3 秒，时限从 195.240 秒修正为 192.240 秒，后者保持 113.550 秒。`story_p3563_shadow_clock` 检查两关发车时均从录像第 7 秒采样，并在时限前 1 毫秒、恰好到时、超出 1 毫秒分别验证过线和未过线。`story_p3563_outcomes` 将奥林匹斯第 9 关纳入开赛、判胜和重开回归，默认共 43 关，其中 Shadow 6 关。

## B6.4　旧课程运行框架已退役

基线 `9419bc9`。桌面与无窗口剧情都先走普通车辆推进，再由 [Mission::update](../../crates/race-host/src/story.rs)判胜。引擎已移除 `race_rule_configure`、`race_rule_command`、五个旧规则模式、独立课程时钟及其逐帧复制、专用回放查询、旧观察缓存和动作发布。单人比赛不再生成课程附加数据。多人结果、帧确认与重开仍由[正式帧发布](../../crates/race-engine/src/race/frame/mod.rs)处理。

- [普通驾驶](../../crates/race-engine/src/race/lifecycle/orchestrator/resident.rs)保持原有推进顺序。车辆反馈在录像采样前读取，启用传送时继续在传送更新后读取最终观测。普通比赛完赛需要过线记录。单人内嵌传送和多人传送各自保留。
- [正式剧情](../../crates/race-host/src/story.rs)直接持有检查点和淘汰赛对象。B6.4 删除引擎旧模式封装，B6.5 移除两种目标的 JSON 命令和状态补丁。
- [课程保留清单](course-rules.zh-CN.md)记录未接入正式比赛的驾照目标、教学、金币、靶标和引导规则，以及相关测试的去向。独立课程规则不会写入正式比赛时钟。

## B6.5　车辆推进和剧情目标直接调用

- **车辆推进**　[原生比赛和同场车队](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)以本车输入时间调用一次 `WorldStep::sample`，同一步所有车辆共享时钟和倒计时动作。[单车入口](../../crates/race-engine/src/race/lifecycle/orchestrator/resident.rs)也用同一采样函数。两条路径直接调用 `resident::advance`，不再传入只有一个实现的 `RaceRules`。
- **帧内顺序**　先读取推进前的圈数，应用倒计时和发车解锁，再按时间处理输入、移动路面、复位和传送。圈数改变后立即检查过线，再更新库存和自动复位。录像采样和传送更新仍按 B6.4 的顺序执行。
- **关卡装载**　[RacePack::story_mission](../../crates/race-host/src/story.rs)解析一次圈数。计时门和道具攻击计时门使用 `CheckpointKind::TimeAttack`，测速门用 `MaxSpeed`。淘汰模式缺省为 `KnockoutMode::Lap`。关卡原始数据、车队配置和比赛报告仍按各自格式读写。
- **检查点**　[Checkpoint](../../crates/rules/src/lifecycle_rules/checkpoint.rs)持有每圈门数，首次判定从赛道标签绑定，重开清空进度和绑定。有效门编号从 1 连续排列，重复标签只计一次。只有最后一个计时门允许零奖励。累计奖励和时限相加均按毫秒饱和，提示、音效和漏门判定继续由实际过门进度触发。
- **淘汰赛**　[Knockout](../../crates/rules/src/lifecycle_rules/knockout.rs)只接收按车位排列的圈数和连续距离。排名模式按 B6.3.1 的规则为仍在比赛的车手排序，直接淘汰本车之后的车手。逐圈模式只检查剩余车手是否越过阈值。比赛报告直接读取淘汰名单。旧版外部名次输入、名次校验和状态快照已移除。

[检查点测试](../../crates/rules/src/lifecycle_rules/checkpoint.rs)覆盖未绑定、非法编号、重复标签、重开重绑、跨圈奖励和速度边界。[淘汰赛测试](../../crates/rules/src/lifecycle_rules/knockout/tests.rs)覆盖 2 至 8 人的配置边界、满员同距、淘汰顺序和重开。[剧情实包测试](../../crates/race-host/src/story/outcomes.rs)检查关卡装载、结果和重开。

## B7.1–B7.2　模式入口与回归测试

- **独立多人碰撞**　配置远端配对后，[多人推进](../../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs)通过 [ModeFrame::with_peer_modes](../../crates/race-engine/src/race/modes/context.rs) 借用碰撞历史和远端巨人状态。查找失败或回调返回错误时都要归还借用，回调已经写入的状态仍然有效。测试在同一帧内依次触发重复编号、回调失败和再次借用，检查碰撞倍率与巨人状态。
- **多人计时**　[生命周期测试](../../crates/race-engine/src/race/modes/entity_tests.rs)直接检查 [Lifecycle::apply](../../crates/rules/src/race_lifecycle.rs) 的起跑偏移、倒计时边界、权威完赛与切换镜头的先后顺序、重开后的初值。已移除测试专用的 `invoke_with_kernel`、`ModeKernel`、车辆身份查询和金币借用辅助函数。
- **旧模式入口**　[cold_runtime](../../crates/race-engine/src/cold_runtime.rs) 已移除仓内无人调用的 `race_mode_create`、`race_mode_command`、`race_mode_drop`，同时移除只为旧命令收发 JSON 字符串的包装。[模式模块](../../crates/race-engine/src/race/modes/mod.rs)通过 `create_scenario`、`scenario_command` 和 `drop_owner` 管理剧情车队。内部 `invoke` 目前仅供仓内回归测试使用，包括驾照靶标、金币和磁铁表现。尾流已在 C2.2 迁出。
- **错误后的状态**　金币测试在拾取后送入非法阶段，再通过原编号读取拾取标记。剧情车队测试逐项拒绝旧命令（含 `info`），随后用类型化请求确认原车队仍可观测，重开后旧编号失效。

## B7.3　剧情车队创建

- **关卡输入**　[story_mission](../../crates/race-host/src/story.rs) 直接读取车手速度、加速度、起步偏移和车位。普通 NPC 无需 KAP。Ex 从第 1 条路线连续读到首个缺号，缺少第 1 条或存在第 32 条时仍拒绝加载。[decode_path](../../crates/resources/src/ai.rs) 校验轨道标识、数据长度、坐标和圈标，按原单精度顺序求方向。资源查询仍可输出 JSON。
- **赛道输入**　[初始化](../../crates/race-host/src/host/bootstrap.rs)生成 `StoryTrack`。关卡、检查点和幽灵共用区段标签，追逐判定读取区段顺序。首次更新创建车队时，`StoryFleet::configuration` 合并车手、圈数、起点、路面、移动道路和障碍。重开复用只读路线，重新创建车队和可变驾驶状态。
- **引擎与规则**　[桌面](../../crates/race-engine/src/desktop_api.rs)和[无窗口](../../crates/race-engine/src/session_api/race_and_replay.rs)直接传递 `Configuration`。[create_scenario](../../crates/race-engine/src/race/modes/mod.rs) 先调用 [ScenarioFleet::new](../../crates/rules/src/scenario_ai/mod.rs)，成功后才分配编号。规则层接受至多 32 条路线，每条 19–65536 点，圈标必须小于点数，坐标和方向必须有限。车队人数、起步车位、圈数及注册表容量限制保留。
- **回归**　KAP 测试覆盖负零、单精度方向、末点和非法数据。规则测试覆盖空路线、点数及路线数上下界和非有限向量。模式测试验证错误输入不占用编号、两种旧字符串名称都无法注册、重开生成新编号且旧编号失效。原先每点六个数的中间数组及其长度协议已删除。

## B7.4　收尾复查

以 `2add070` 为核对基线。正式入口见 B0，以下边界保留。

- **车辆与加速**　[比赛内核](../../crates/simulation/src/app_runtime/native_kernel.rs)和[独立模拟](../../crates/simulation/src/session.rs)共用 `outer_frame::advance_in`。起步窗口由 `in_start_boost_window` 判断，手动和无缝氮气共用 `normal_booster_with_charger`。同场多车共享时间采样，各车独立更新物理状态。
- **剧情与自动驾驶**　桌面和无窗口主机共用 B7.3 的车队创建路径，逐帧由 `Mission::update` 发出 `story_tick`。普通 NPC 按赛道行驶，Ex 沿 KAP 路线行驶。[Pilot](../../crates/race-host/src/story/pilot.rs) 只为无窗口玩家生成按键。[课程保留清单](course-rules.zh-CN.md)中的独立教学规则不接管正式比赛。
- **独立多人接口**　[比赛主机](../../crates/race-host/src/host/session.rs)通过 `race_attach_drivers` 添加同场车辆，通过 `race_engine_advance_binary` 推进。[会话接口](../../crates/race-engine/src/session_api/race_and_replay.rs)另有 `race_multiplayer_configure`、`race_multiplayer_command`、`race_multiplayer_advance`、`race_engine_multiplayer_advance` 和 `race_engine_multiplayer_advance_binary`。仓内未找到这些接口的调用者。B7.1 的配对借用测试只验证错误恢复，不能据此认定房间使用该路径。
- **测试边界**　[模式模块](../../crates/race-engine/src/race/modes/mod.rs)只在测试中按字符串注册独立模式。`ai-fleet`、`scenario-fleet` 和五个已退役课程模式名仅用于拒绝注册的断言。尾流的规则与受力测试见 C2.2。

## C2.2　多人尾流规则与接入边界

个人竞速、组队竞速、个人道具、组队道具共用[尾流规则](../../crates/rules/src/slipstream.rs)。四种模式已在 C2.3 接入。比赛负责选择同场车辆、排除自身并提供同一时钟下的位置、前向、速度和驾驶锁。规则不按队伍过滤。每步先采样所有车，再为每位跟车者调用一次 `Slipstream::advance`，换前车不打断连续命中。重开或换车时清空相应轨迹和计时，恢复倍率 1。

- **轨迹**　每车一个 `Trail`，位移严格超过 6 才追加，保留最近 5 点。至少 2 点且车距不超过 50，从新到旧找距离小于 6 的点。首个命中是最新点时，再用前车当前朝向排除已经超车的情况。
- **计时**　常规规则采用三维速度至少 100 km/h、双方驾驶锁解除、持续时间非零。冷却起点初值为 0，传入时钟满 3000 ms 才允许蓄力。同场推进使用比赛有效时钟，起点见 C2.3。持续跟车超过 2500 ms 触发，断开后重新蓄力。加速持续到车辆配置的截止时间，下一次观察到超时才开始冷却。每车的持续时间和倍率取自车辆参数，倍率为 1 时仍可计时。
- **输出**　`Output::scale` 用于纵向力，`charging` 和 `hud_active` 用于表现。触发当步倍率已生效，爆发显示位下一步亮。超时当步倍率恢复，显示位下一步熄灭。三项输出随车辆帧同步，仪表、车身和声音的消费路径见 C2.5。
- **移除的入口**　独立 `slipstream` 模式及其绑定、更新、快照和复位命令已删除。无调用的 `driving-scales` 直接写倍率命令一并删除。旧夹具自定义蓄力时间和零等待特例不进入常规规则。[落后追赶](../../crates/rules/src/catch_up.rs)的接入范围见 C3。
- **验证边界**　[规则测试](../../crates/rules/src/slipstream/tests.rs)覆盖三维距离、双车驾驶锁、独立计时、换车跟随、跳帧和冷却。[引擎测试](../../crates/race-engine/src/race/slipstream.rs)把合成前车和车辆参数送入核心，写回倍率后探测纵向力。[比赛实体测试](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)检查仪表、声音的归属与比赛销毁。正式入口的回归范围见 C2.3。

## C2.3　多人比赛尾流

[房间创建](../../crates/direct/src/room.rs)用队伍分配和道具配置区分个人竞速、组队竞速、个人道具和组队道具。四种组合沿 [WorldSession](../../crates/race-host/src/world_session.rs) 进入 [RaceField::advance](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)。本地多人也使用这次推进。单车没有尾流状态。直连竞速另按 C3 计算追赶。

1. [同场尾流](../../crates/race-engine/src/race/lifecycle/orchestrator/grid/draft.rs)使用共享有效时钟。常规比赛的首个有效时间为 10000 ms，初始冷却不在发车后重复计算。每个物理步先冻结全场位置、速度、朝向与驾驶锁，再分别检查其余车辆。退出、完赛、复位中的车不提供轨迹。没有尾流能力的车仍可以被跟随。
2. 跟车者读取自己的持续时间和倍率。[物理阶段](../../crates/simulation/src/kart/substep/native.rs)在本步行驶前应用结果。未触发时写回 1。轨迹与计时归 FieldProgress，随检查点恢复。个人复位只清对应车位，整场重开清全场。
3. [比赛约定](../../crates/race-host/src/match_rules.rs)的物理修订 3 引入主车能力字段 `kart_draft`。C3 起全部多人直连房间走[全场同步](../../crates/race-host/src/world_session/authority.rs)。客户端预测和同步见 C2.4。表现路径见 C2.5。

[实包房间测试](../../crates/race-host/src/world_session/authority/m2_authority.rs)用受控位置和速度触发四种组合，验证跟随队友与对手、不同车型倍率、同一检查点远近两种车距的实际速度差、加速到期、冷却和再次触发。[本地多人测试](../../crates/race-host/src/world_session/m1_world.rs)在加速时重开，核对第二局触发时点。运行时设置 `OPENKART_TEST_P3563_DATA` 和独立的 `OPENKART_GHOST_DIR`。

```sh
cargo test --locked -p openkart-race-host --lib grid_slipstream -- --ignored
```

## C2.4　尾流预测和同步

- [同场推进](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)每步只计算一次尾流。物理读取倍率，[车辆帧](../../crates/race-engine/src/desktop_api/rollout.rs)保留同一步的倍率、蓄力位和爆发显示位。个人复位清除该车输出，停止推进的车即使冻结原姿态也清除尾流。
- [预测](../../crates/direct/src/room/display.rs)从发车起重放全场已接受的输入，再用本车待确认输入和其他车保持的按键做[临时推演](../../crates/race-host/src/world_session/authority.rs)。推演结束恢复检查点，包括轨迹和计时。只有本车画面使用预测车速和尾流，其他车的尾流以服务器为准。
- [同步](../../crates/direct/src/lib.rs)的焦点状态和原生窗口逐车帧使用相同的输出类型。空闲时省略字段。客户端不传轨迹和计时器。输入历史缺步或已重放的状态与快照不符时，[原生窗口](../../crates/direct/src/room/native.rs)撤销预测。重连和观战直接使用服务器快照，本局不补播历史来恢复预测。
- [实包测试](../../crates/race-host/src/world_session/authority/m2_authority.rs)在 C2.3 四种组合中跨触发和到期边界向前预测五步，核对回滚和正式提交帧。[客户端测试](../../crates/direct/src/room/native/tests.rs)用构造帧检查预测撤销、快照纠正、重连和观战、两类边界以及非法状态。HUD、车身特效和声音见 C2.5。

```sh
cargo test --locked -p openkart-race-host --lib grid_slipstream -- --ignored
cargo test --locked -p openkart-direct --lib draft_prediction_rebases
```

## C2.5　仪表、车身和声音

四种多人模式共用 C2.4 的输出。各显示端只选择车辆和样本，不另起尾流计时器。旧的测试专用表现组件和按名字匹配车辆的接口已移除。

| 消费者 | 取值与边界 |
| --- | --- |
| [本地仪表](../../crates/race-engine/src/race/frame/hud_values.rs)与[投影仪表](../../crates/race-host/src/session/feed.rs) | 本地首车直接读[已提交车辆帧](../../crates/race-engine/src/race/slipstream.rs)，分屏另一侧和直连读对应车帧。仪表只看 `hud_active`。同一步纠正图标时，不重播仪表动画。 |
| [车身装配](../../crates/race-engine/src/race_vehicle/driving.rs)与[场景](../../crates/race-engine/src/world/scene/participants.rs) | 资源包中的蓄力和爆发模型按参赛车各自装配。模型和贴图共用，每辆车有独立挂点和场景时钟。按实际绑定映射焦点和其余车辆，排除幽灵和剧情角色。蓄力看 `charging`，爆发看 `hud_active`。隐藏时不显示，复位、完赛或退出后不沿用旧状态。 |
| [声音](../../crates/race-host/src/host/audio.rs) | 本地监听首车。[直连](../../crates/direct/src/room/native.rs)用服务器确认的焦点车状态，预测纠正不触发音效。蓄力循环，爆发开始时播放一次，允许正常尾音。暂停停止发声，恢复时不重放同一次爆发。 |
| [个人复位](../../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs) | 成功后立即清本车轨迹、计时、倍率与帧输出。另一辆车的计时及显示保持独立。 |

实包回归用受控跟车检验触发、到期、复位和重开。装配测试检查主车不具备尾流时的八车资源及独立场景。混音测试使用无设备输出，直连测试使用本机回环。实机画面、实际听感和跨设备延迟需单独验收。开放包没有提供的模型或音效不会从其他资源包补入。

## C3　多人驾驶与组队规则

[房间](../../crates/direct/src/room.rs)在解析逐车装备前用道具配置和队伍分配选择 [RaceMode](../../crates/race-host/src/options.rs)。房主、客户端、观战、重连和录像验证遵循相同选择。单机计时、剧情和训练保留原入口。

| 房间 | 赛道和车辆 | 落后追赶 | 氮气及胜负 |
|---|---|---|---|
| 个人竞速 | 共用竞速赛道配置，按车启用双加速 | 有 | 个人氮气，按个人名次 |
| 组队竞速 | 同个人竞速 | 有 | 队伍共享集气，按总分，平分看最佳名次 |
| 个人道具 | 道具赛道、起步与受击恢复，禁用双加速 | 无 | 道具库存，按个人名次 |
| 组队道具 | 同个人道具，按队伍选择抽取和奖励表 | 无 | 道具库存，第一名所在队胜出 |

- **追赶**　[同场推进](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)按上一步已提交的连续路线距离取在赛领跑车，排除未发车、停止推进和已完赛车。逐车调用[追赶公式](../../crates/rules/src/catch_up.rs)，驾驶之前写入空气阻力和转向衰减倍率。领跑、并列或无参照时回到 1。差距达到 300 时切换阻力分段。该机制不依赖尾流能力。充能时长曲线缺少适用依据，未接入。
- **团队氮气**　[比赛](../../crates/race-engine/src/race/lifecycle/orchestrator/grid/team_nitro.rs)在本步各车推进后按队汇总收漂原始贡献。个人气槽溢出不扣贡献。每队每步至多发布一个新目标，使用项目约定的 8000 单位满条、满后清零、不结转。队伍池和[车端队列](../../crates/simulation/src/kart/boost_and_gauge.rs)随检查点一起恢复。车辆平滑推进，严格超过目标才出队。满条时已有普通氮气转成团队氮气，按转换锁限制使用，空槽和已转换槽保持不变。时长读本车配置，未提供团队时长时沿用普通氮气时长。
- **验收**　[四模式实包测试](../../crates/race-host/src/world_session/authority/m2_authority.rs)检查实际倍率、预测回滚和尾流边界。[直连测试](../../crates/direct/src/room/native/tests.rs)覆盖两队各两车、重连、观战、无完赛与录像复算。队伍池换算、溢出和结算是项目采用的服务端策略，尚缺原服实测。

## C4　四模式实战验收与左侧排名

P3563 原生窗口的四种直连比赛和有剧情对手的比赛共用[车手名单模板](../../crates/race-hud/src/document.rs)、[名次计算](../../crates/race-host/src/host/hud.rs)和[名单更新](../../crates/race-host/src/host/hud/ui.rs)。剧情动作仍由任务单独开启。单人计时和只带幽灵的 P3563 计时赛不加整张名单。

- [场景加载](../../crates/race-host/src/host/world.rs)按镜头车在前、其余车按发车位排列的顺序绑定名字和车漆。剧情 AI 优先使用任务指定的名字。本地玩家使用单局 `--nickname` 或档案 `nickname`，缺省为 `openkart`。直连由房主设置 `riders[].nickname` 或提供席位档案，随邀请交给车手和观战端。两者均缺失或空白时按固定席位显示 `Player 1`、`Player 2` 等，超车和重连不改编号。同名车手仍按发车位区分，个人赛颜色沿用车辆涂装，组队赛名次底图使用队色。名单绘制在后视镜之上，八人时缩小行距。
- 名单与大号名次使用同一份排名。车距相同时按发车位排，切换到非首位驾驶席不会改变先后。[原生客户端](../../crates/direct/src/room/native.rs)从现有快照读取退赛标志，按发车位传给 HUD。已退赛车手不再占用名次，已完赛车手保留。最终以服务器回执为准。
- [四车脚本](../../crates/direct/README.zh-CN.md#四模式实包验收)在 `desert_I01` 用四个独立自动驾驶进程和一个观战进程跑一圈。两轮四模式共八局，32 个驾驶席全部完赛。每局都有接触，车手与观战共有快照、结算、录像重演和日志恢复一致。两种道具赛均观测到水苍蝇从拾取到命中，首轮预警早于命中 992 毫秒。
- [竞速实包用例](../../crates/race-host/src/world_session/authority/m2_authority.rs)按路线观测转向，用发车、漂移和加速输入检查追赶、尾流、接触和氮气转换。[道具实包用例](../../crates/race-host/src/world_session/authority/m4c_tests.rs)预置库存和车位，用实际按键检查导弹瞄准、普通盾、队友天使和水炸弹范围伤害。

原生窗口验收覆盖八车个人竞速观战、四车组队竞速第二席驾驶和两种四车道具赛观战。24 份邀请中的昵称一致，四场的服务器日志、客户端结果与窗口标题一致。第二席停车到超时，核对了未完赛和队伍结算。八车实验中，缺省名 `Player 6` 从第七升到第一，后视镜收起和恢复时仍能看到八行。剧情赛另测了档案名、单局改名与 AI 名称。

以上是 OpenKart 本机回环、虚拟显示器和脚本操作的结果。C4 验收时队伍分数仅显示在窗口标题。调试构建未达到服务器 16 毫秒时限要求。停止并发构建与窗口测试后，单独复测四车组队道具赛，3083 步中有 57 步工作耗时超过 16 毫秒，281 步调度超期。跨机真人手感、真实扬声器听感和发布构建容量仍需单独验证。

### 直连结算计时与后续复测

[比赛时钟](../../crates/race-engine/src/race/lifecycle/mod.rs)分别记录发车信号以来的全程用时和相邻两次有效过线之间的最短圈时。直连的[比赛 HUD](../../crates/race-host/src/host/world.rs)沿用镜头所跟车手的 `best_lap_ms`，没有完整圈时为零。单人赛保留本地个人纪录和破纪录提示。名次仍由服务器按过线事件决定。

- 双车直连观战实测中，第一席在第 192 步首次过线，第 2888 步完赛。比赛时间为 43208 毫秒，最佳单圈为 43136 毫秒。C4 验收时单人计时框显示 `00:43:20` 和 `00:43:13`。D 系列接入多人模板后，成绩页改为逐人列出全程用时。
- [两圈实包回归](../../crates/race-host/src/world_session/m2_checkpoint.rs)让两名车手错时起跑，分别核对每人的最快圈、全程时间和结算显示。
- [四车 release 实测](multiplayer.zh-CN.md#c4-四车直连整步耗时)中四种模式均完成比赛与重演，工作超过 16 毫秒的比例均高于 0.1%。

## D1–D10　直连房间与成绩显示

- [直连房间](../../crates/direct/src/room.rs)在发邀请前按席位解析昵称。显式规则优先，其次是房主用 `--seat-profile` 指定的本地档案，最后按起跑位显示 `Player N`。档案只用于取名。准备人数按当前已连接的驾驶席统计，观战和重连替换不会增加人数。每局独用比赛 ID、邀请、指纹、录像和结算日志。[连续开房](../../crates/direct/README.zh-CN.md#准备状态与连续比赛)复用主机地址和规则。
- [订阅](../../crates/race-host/src/session/feed.rs)校验完整名单和服务器回执。名次、退赛和队伍都按起跑位关联。驾驶席只在显示帧把本车移到首位。观战切车不重排名单。[名次底色](../../crates/race-host/src/host/hud.rs)与[成绩行](../../crates/race-host/src/desktop/room.rs)共用视角到起跑位的映射。比赛中移除的退赛车手仍出现在结算板。驾驶席只高亮本人，观战席没有本人。
- 显示端沿用各车比赛时钟的 `finish_ms`、`best_lap_ms` 和回执名次，直接使用服务端队伍表和 `TeamScore::winner`。同分、首名决胜和全员退赛均由[既有规则](../../crates/race-host/src/world_session/teams.rs)决定。最佳单圈仍用于比赛 HUD，成绩页按模板只显示比赛时间。不按显示时间重排名次，不保存联机个人纪录。
- [比赛 HUD](../../crates/race-hud/src/document.rs)按 P3563 直连模式选取 `speedIndiGame`、`speedTeamGame`、`itemIndiGame` 或 `itemTeamGame` 的 `mq_window`。由客户端识别 P3563，布局族名 `p3553` 不能用作版本判断。计时赛仍用自己的根窗口。共用组件只挂一次，房间通知和结算可以在行驶仪表隐藏时单独显示。
- [冲线动作](../../crates/race-host/src/desktop/room.rs)和赛果分开处理。自然完赛播放动作 12。收到回执时仍未完成的车通常播放 13。组队道具取回执前最近一次实时排名首车的队伍，同队未完成者播放 12，名次仍为未完成。只收到末帧的观众用可恢复的实时排名补取。实时排名沿用项目的同进度排序，原版同时间时的车辆身份键没有单独同步。过线音效跟随本车，胜队和结果音乐按回执决定。
- 直连用最终回执启动表现时钟，比赛模拟停在权威末帧。P3563 先用原包的 `raceover` 显示比赛结束。3 秒后，[领奖台](../../crates/race-host/src/host/world/podium.rs)在本场赛道上挂载原包台座、特效和完整车辆。个人按前三名安排，组队按成绩行顺序安排胜队，包括未完成队员。普通两队四个台位，四队使用双人台。角色使用[领奖待机动作](../../crates/race-hud/src/character_motion.rs)。两页共用镜头和名牌，翻页不重启动画。
- [定位](../../crates/race-host/src/host/bootstrap.rs)从行驶方向处理后的路线第一帧取地面基点。`reversePodium` 只翻转方向。镜头独立于台座偏移，前半秒从 21 推至 14，随后 1.5 秒推至 11。比赛视图和结算视图共用资源，分别管理时钟和场景实例。
- [P3563 成绩页](../../crates/race-host/src/host/hud/ui/results.rs)复用 NativeUI 和本地资源包的 `mqGameFinal`。组队竞速首屏使用 `speedTeam_page1` 和 `speedTeam_RightPage1`，保留单人积分。红蓝两队用原包 `TpBoard` 的字形和速度，左蓝右红，按百、十、个顺序制动。慢帧只补算数字位置，翻页时钟独立。其余三种模式用 `default_page1`，按席位显示本地化车型名，缺名时只显示成绩。未完赛显示 `x` 和本地化退赛文本。
- 第二页个人使用 `default_page2`，红蓝两队各一至四人时使用 `team_page2`，四队各一至两人时使用其 `_duo` 分组。其他分组用个人列表，标题栏仍列出队分。组队按服务器胜队在 `team_RightPage2` 显示胜队图，无胜队时隐藏。完胜图需要回执明确标记且有胜队，当前直连服务端不推断完胜。每页按模板宽度滑入 250 毫秒、停留 7 秒、滑出 250 毫秒。每帧最多推进一个阶段，超过阶段时长才切换。第二页结束后返回启动方，下一局仍需新邀请。
- [房间提示](../../crates/race-host/src/host/hud/ui/room_notice.rs)使用 P3563 准备状态、离房确认和断线弹窗。[窗口](../../crates/race-host/src/desktop.rs)标题保留准备人数和快捷键说明。确认期间清空输入并继续读取房间，收到回执时优先显示赛果。断线不会生成本地名次。判退、重连期限与邀请轮换仍由直连层控制。

### D10 结算画布与领奖台

- [成绩页](../../crates/race-host/src/host/hud/ui/results.rs)从第一页滑入到第二页滑出使用同一套全屏布局。比赛中和“比赛结束”提示仍使用驾驶 HUD 的坐标。每帧读取实际渲染尺寸，改变窗口大小不重启翻页或滚分。
- P3563 原生画布有 1600×900、1920×1080 和 1400×1050 三档。对应分辨率下每个模板单位占一个像素。左右位置、垂直居中、行距、标题与右侧组队得分均由原包控件决定。第一页列表宽 702，第二页列表宽 900，滑动距离取各自的宽度。两页可见底图宽度相同，左边距 10，行宽 664。
- 其他窗口采用项目适配规则。宽高比不超过 4∶3 时用 1400×1050。宽屏同时达到 1920×1080 时用该档，其余宽屏用 1600×900。复用 [DisplayLayout](../../crates/race-hud/src/display.rs) 等比缩放，超宽窗口横向扩展，系统显示缩放不再乘第二次。
- [领奖台相机](../../crates/race-host/src/host/world/podium.rs)按实际宽高比复用基础驾驶视场角换算，再应用结算镜头补偿。16∶9 水平视场约 74.26°，4∶3 约 57.95°。台面位置、镜头距离曲线与翻页互相独立。[名牌](../../crates/race-host/src/host/hud/ui/podium_names.rs)按同一相机的投影和本帧画布定位。
- 实包测试检查四个模式的原始控件和三档画布上的两页锚点。八车窗口按画面内容区分两页，检查榜单、台上车辆、名牌、比分和胜队。1600×900 下，榜单右缘由约 790 像素回到 674 像素。1920×1080 的组队道具两页右缘同为 674 像素。两档宽屏都能看清胜队四名车手。1400×1050 的组队道具画面中，左榜仍会遮住最左一名车手的一部分，尚无同场原版画面确认这一点。

### D9 冲线倒计时和观战

- [直连帧](../../crates/direct/src/room/native.rs)从第一名过线后的首个已确认步开始计时。未完赛车手与观众共用经过的毫秒数，预测帧不能开启或延长倒数。本车过线、退赛、全场回执或到达期限即清除相应显示。服务器仍按 600 步、每步 16 毫秒判定截止。
- [原包 HUD](../../crates/race-host/src/host/hud/ui.rs)保留四个模式和观战窗口的倒计时动画。音效按同一时钟取整秒，跳帧只播当前一拍。原包从 10 倒数到 1，最后一秒受现行 9.6 秒期限截断。实包测试检查控件、图集和换秒边界。
- [观战视角](../../crates/race-hud/src/presentation.rs)区分目标席位、固定镜头和全场是否结算。画面和声音共用比赛阶段，单车完赛或退赛不结束观战。[声音](../../crates/race-host/src/host/audio_frame.rs)按选中车辆取车速、漂移、尾流和加速，磁铁按同一席位过滤。发动机按车型加载，固定镜头也沿用选中车的环境声位置。后者是当前项目选择。
- [结算](../../crates/race-host/src/desktop/room.rs)收到回执后仍按发车位生成全员动作和名单。只有驾驶席取得个人结果。观战不会代领第一席的过线提示、胜负音乐或本人高亮。

四场双车回环比赛均使用 P3563 资源、原生驾驶窗口和自动按键，另一席通过正式客户端驾驶。两车均过线，按实际画面检查两页成绩并等待窗口自动关闭，再用独立进程验证录像和服务器回执。以下为 960×540 的窗口观察，不能替代原版客户端实测。

| 模式 | 窗口车手 | 两页核对 |
| --- | --- | --- |
| 个人竞速 | 第 2 | 首车过线后显示倒计时，两页均高亮第二行 |
| 组队竞速 | 红队第 2 | 蓝队 10 分、红队 8 分，第二页蓝队胜利 |
| 个人道具 | 第 1 | 车型与时间切换为名单，未配置奖励留空 |
| 组队道具 | 红队第 1 | 胜方上台，第二页按队分组并显示红队胜利 |

### D8 比赛 HUD 与结算数据

- [房间协议](../../crates/direct/src/lib.rs) v4 传递准备期限的剩余毫秒。等待超过 9 秒才显示剩余秒数，向上取整。准备中的观战席可直接退出，驾驶席及比赛中离开使用原包确认框，断线使用单按钮提示。已收到回执后只用 Esc 提前结束结算。
- [名牌](../../crates/race-host/src/host/hud/ui/podium_names.rs)在行驶时按车手位置投影，驾驶席跳过本人。反引号键切换昵称，保留队色。组队竞速优先用仪表内置队伍槽，缺少内置槽的仪表按类型加载[原包独立队伍槽](../../crates/race-host/src/host/hud/ui/team_boost.rs)。满槽按结算时钟显示一秒。
- [冲线提示](../../crates/race-host/src/desktop/room.rs)按本车过线前是否收到房间倒计时区分 `winner` 和 `finish`，合并帧还检查同帧其他车更早的完赛时间。它不参与服务器排名或胜队计算。
- 观战加载 `observerGame/stage_window`、观战小地图和排名行，排除隐藏的驾驶仪表。数字键按发车位选择车辆，镜头、圈数、小地图和选中标记跟随切换。退格键固定或恢复跟车视角。切换视角不改服务器排序、领奖台或结算高亮。
- [房间规则](../../crates/direct/src/room.rs)按发车位取可选的车队名，按回执名次取房主配置的 RP 和金币，转成按发车位索引的成绩明细。第二页按席位显示，个人名次和组队分栏共用同一份数据。未提供的项目不填充，不写账号。重演核对明细，重复结算要与原日志一致。
- 实包测试用 `Client::resource_version()` 真实返回值加载四个驾驶窗口及观战窗口。检查模式控件、观战标记、冲线动作、结算高亮、分组、奖励、完胜标记和空数据。原包模板测试与带窗口的回环比赛分开验收。
- [观战权限测试](../../crates/direct/src/room.rs)按正式房间规则独立准备客户端。无论服务器发送完整快照还是数据报，都检查观众没有驾驶输入历史，尝试代发的操作没有被采纳，所有席位收到一致赛果。

本轮用 P3563 中文资源、1024×768 虚拟显示和回环网络，四种模式各开一场四车驾驶窗口，另测个人竞速观战。五场均经过两页结算、自动退出和独立进程重演。四个驾驶席均故意未完赛，观战场四车完赛。组队竞速由红队获胜，组队道具由蓝队获胜。首席车队名、前两名奖励用不同名次组合核对。另测等待倒计时、键盘取消和确认、断线提示，以及组队道具发车后用鼠标取消再确认离开。调试构建在并行编译期间，从窗口报告结果到退出约 21–28 秒，此记录只验收流程。没有对原版客户端做同步录像比对。

### D6 直连窗口验收

使用 P3563 中文资源、回环网络和 960×600 虚拟显示器。下表记录一次 OpenKart 窗口实测，名次与分数随比赛变化。四场均检查比赛结束提示、两页内容和自动退出。

| 模式 | 观察位置 | 核对内容 |
| --- | --- | --- |
| 个人竞速 | 八车观战 | 八个名次完整，同名车手分行，无本人标记 |
| 组队竞速 | 四车第二席 | 本车未完成且保留高亮，左蓝 6 分、右红 18 分，第二页红队胜利 |
| 个人道具 | 双车观战 | 一人完赛，一人未完成，两页顺序一致 |
| 组队道具 | 四车观战 | 第一名属于蓝队，第二页按队分组并显示蓝队胜利 |

全屏另测双车等待，分别用键盘、鼠标取消和确认离房。中止主机后确认断线提示，客户端报告连接错误，无本地赛果。这些检查只验证项目的直连流程。

### D7 领奖台与界面回归

- 实包用例 `p3563_direct_hud_loads_each_authored_room_stage` 检查四个比赛根和各自的控件。`room_receipt_binds_original_results_in_all_four_modes` 检查本车名次、车型名、未完成、队分和翻页。两项 `p3563_podium_` 用例分别检查三种台座的锚点和[名牌](../../crates/race-host/src/host/hud/ui/podium_names.rs)的固定席位、移动与隐藏。
- 无需实包的回归覆盖切换镜头、台座反向、上台顺序、胜队未完成成员、无胜队、普通和特殊车型特效选择。滚分用例检查 300 毫秒和 1000 毫秒的严格边界、连字符、慢帧和停稳后的整字形。
- 窗口复查时同时保留首屏滚动中、停稳后和第二页画面。比较原始回执、左栏个人得分和右栏队伍总分。复核四车混合车型、非首席驾驶员、个人未完成和胜队未完成。退出确认在准备状态另测，不能据此推断原版比赛中途退出逻辑。
- 直连尚未提供公会、昵称道具配色或升级奖励，不向空栏写入示例值。结算视图加载车身、角色及其关联模型，未单独挂载跟随宠物或比赛中的动态特效。非标准画幅的叠层位置仍需同画幅原版实测对照。
