# B5.2.1　普通路径 AI 车队退役清单

**范围。** B5.1 已删除独立模式 `ai-fleet`。B5.3 已退役普通车队 `Fleet` 和赛事实例绑定，见[驾驶权威清单](../engine/driving-authority.zh-CN.md)。下文按退役前的版本记录。剧情的普通 NPC 和 Ex 由 `ScenarioFleet` 驱动，保留其现有行为。以下参数与时序来自 OpenKart 源码，尚未逐条核对 P3563 原版。不要据此给剧情 NPC 增加追赶加速或替换碰撞规则。

## 找回完整实现

基准提交为 `ef50d105b6e3df9903ce5018471aac24fd8b0136`。后续即使文件改名或删除，也可在仓库根目录只读查看当时的实现和测试。

```sh
rev=ef50d105b6e3df9903ce5018471aac24fd8b0136
git show "$rev:crates/rules/src/ai/mod.rs"
git show "$rev:crates/rules/src/ai/path.rs"
git show "$rev:crates/rules/src/ai/storage.rs"
git show "$rev:crates/resources/src/ai.rs"
git grep -nE 'race_ai_bind|bind_ai\(|AiAccess|race_ai::Fleet' "$rev" -- crates/race-engine/src
```

源码定位按该提交。下文时间单位为毫秒。普通 AI 的 `f` 把中间值转为 f32 再转回 f64，时钟与种子使用 u32。公式用来说明行为，恢复时以源码的舍入顺序和回绕运算为准。

## 参数从哪里来

[资源解析](../../crates/resources/src/ai.rs)提供三步计算。仓库中未找到串起这些步骤并调用 `race_ai_bind` 的生产入口。资源侧的限制和车队反序列化的限制需分别核对。

| 来源 | 旧实现的输入、输出与边界 |
| --- | --- |
| `parameters` | XML 根为 `basicAi`，只有一个 `setting`。正有限数按 f32 取值。`accel → acceleration`、`speedVal → speedFactor`、`conerLow → cornerLow`，注意原字段拼法。另读 `collideFactor`、`collideSpeedDown`、`collideMass`、`boosterCheckGap`、频道 S4 和 S7。弯速系数和碰撞减速系数均不超过 1。检查间隔为整数，XML 上限为 2⁵³−1，驾驶侧为 u32 |
| `target_ranks` | 总人数 N 为 2–8。在首个 `targetRank` 的首个 `item` 下取下标 N−2 的 `rankSet`，恰好 N−1 个 `rank`。每个 `lv` 为 0 至 N−1 的整数，第一名对应 0 |
| `freeze` | 包内所有值均检查正值与浮点范围，至少 4 项。基础速度为 `f(f(f(f(p[0]) × f(p[1])) × speedFactor) × 频道系数)`，结果须为正且有限。`f(p[2])` 截去小数后在 1 至 u32 最大值之间，作为加速时长。`f(p[3])` 为加速度倍率。此处单独校验目标名次为 0–7 的整数 |
| `decode_configuration → Fleet::configure` | 赛事实例绑定限制配置文本最多 2,000,000 字节。至少一条路径，圈数大于 0，1–7 名 AI。车辆编号为 1–7，编号和玩家标识分别要求唯一，路径下标有效，半宽和半长为正。可直接提供初始车辆，或由 `source` 生成，两者互斥 |

## 值得保存的车队规则

### 发车、选路和排名

- `Fleet::configure` 按 `source` 的发车位排序，车位为 0–7 且不重复。沿右向偏移依次为 0、−2、2、−4、4、−6、6、−8。从上方 10 向下探测 100，命中则贴地。按排序后的序号加一分配车辆编号。每车随机选路，直接提供初始车辆时使用指定路径。剧情 Ex 初始路径按序号取模。
- `schedule_start` 只接受一次排期。未排期或早于起跑时间时清零车速，刷新上一帧时间、卡住检测基准和加速检查时间。到点即可推进。起跑后满 2000 时清除状态 1。初始状态为 0，未找到进入状态 1 的赋值，不能断言实际触发了起跑加速。
- `Fleet::hook_rows` 的阶段 0 逐车计算排名并推进。阶段 1 推进路线、判断逆行和完赛。阶段 2 处理玩家碰撞并登记障碍物。普通车队的 `course_with` 只接受路线任务直接完成，其他结果取消并报错。剧情另有路段事件，须保留。
- `Fleet::rank` 先放入本地玩家，再按车队顺序放入 AI。完赛者优先，用时短者在前，随后按路线进度 `route[4]` 降序，平局保持原顺序。起跑后首次满足 `route[1] > total_laps` 时记下用时并入队。B5.1 后未见 `finish_events` 的消费者，但排名仍读每车完赛时间。

### 追赶加速与随机数

`Driver::update` 先加速、算距离、移动，再处理加速到期并调用 `check_periodic_booster`。新触发的加速从后续推进生效。

1. 非道具队伍、未完赛、着地、未抑制转向状态、状态不在 13/14/15 内，且距上次检查 **大于等于** `boosterCheckGap`，才能进入检查。
2. 进入检查就刷新时间并消耗一次随机数。只有当前零基名次 **大于** `targetRank` 才开启或刷新加速。已在加速中也可刷新。到期要求当前时间晚于开始时间，且经过时间 **严格大于** `boosterDuration`。
3. `accelerate` 的基础上限为基础速度乘弯速系数。状态 1 的上限为 1.8 倍，加速且状态 2 为 1.2 倍，其他加速为 1.5 倍。加速分支只在低于上限时按倍率增加速度。普通分支超速时按基础加速度减速。退役前的 `distance` 随后仍可能因坡度改变速度。B5.6.1 起，[剧情 Ex](../engine/driving-authority.zh-CN.md) 的坡度只影响行驶距离。

`next_random` 在整支车队共用一份种子。更新为 `(seed × 214013 + 2531011) mod 2³²`，返回 `(seed >> 16) & 32767`。发车和脱困选路用返回值对路径数取模。可复核样例为种子 12345 连抽三次得到 7584、19164、25795。若有三条路线，发车抽一次，随后完成一次加速检查（即使名次已达标），脱困就选下标 1。跳过检查则选下标 0。

### 逆行与脱困

| 函数 | 判定和处理顺序 |
| --- | --- |
| `wrong_way_with` | 路线方向集合非空，速度平方至少 5，所有候选方向与车头、单位速度的点积均不超过 −0.5。持续超过 1000 才写入逆行时间。上次解除距今小于 5000 时可续计已警告时长。后续更新在逆行时间非零且当前时间超过该时间加 1000 时请求脱困。[玩家逆行](../../crates/simulation/src/wrong_way.rs)的持续判定另有 5000 阈值 |
| `update → request_recovery` | 移动前无地面且速度小于 3，或采样间隔超过 3000 且位移小于 2，也会请求脱困。清零车速和状态、隐藏车辆、进入阶段 1。无地面探测与卡住检查独立执行。请求当帧继续执行后续驾驶逻辑 |
| `update → relocate` | 旧代码额外要求**排定的起跑时间戳本身大于 3000**。阶段 1 首次计时后，超过 500 随机重选路径并调用共享的 `relocate_selected`，超过 1000 取消隐藏，超过 3000 写入 `eligible = true` 并结束。三个判断连续执行，长帧可跨阶段 |

未找到 `eligible` 被置为假的路径，也未找到按模 6 递增的 `recovery_count` 影响决策的证据。[剧情驾驶](../../crates/rules/src/scenario_ai/actor.rs)在移动后检查卡住，强制停车时跳过，超过 500 后复位。Ex 沿已选路径复位。不要把普通车队的时间戳条件或随机换路带入剧情。

### 与玩家碰撞

- `contact_with` 要求已起跑、本地车活跃、AI 有资格、可见且未超过总圈数。中心距须严格小于 AI 半宽加半长。再检查有向碰撞盒，AI 半宽乘 1.1、半长乘 2，双方半高为 1。
- `path.rs::collision_delta` 的速度增量为 `((100 − 0.1m) × v + 1.1m × u) / (100 + m) − v`。沿从对方向自身的单位向量投影，v 保留符号，u 取对方投影绝对值。计算 AI 受推强度时 m 为 100，计算玩家增量时 m 为 `collideMass`。直接写玩家线速度，AI 速度乘 `collideSpeedDown`。
- `move_path` 在速度处于 0–100 时处理推移。首次计时设 1500 的截止时间，位移按方向、强度、`collideFactor`、剩余毫秒 × 1.3 / 750 和帧秒数相乘。路面和障碍碰撞可中断推移。
- 全车队只记最近一辆发生碰撞的 AI 车和 300 的截止时间。未重叠或仍是同一对象时才检查清除，须严格晚于截止时间，清除当次也返回。距离初筛失败会更早返回，另一辆车可覆盖该记录。[剧情碰撞](../../crates/rules/src/scenario_ai/collision.rs)另算成对冲量。

障碍物另走 `register_with`。中心距严格小于 `4 × 半径 + 2` 时登记。普通 AI 在 `update` 中距上次清理超过 3000 时清空集合，阶段 2 再登记。剧情保留障碍物登记，B5.4 改为 `register_obstacles`，直接使用当前环境的障碍物列表。

## B5.3 退役结果

| 已随独立车队退役 | 正式路径仍需保留 |
| --- | --- |
| `race_ai_bind → bind_ai`、单人和多人实例的普通 `Fleet`、专用排期、回调、排名、完赛队列、观测及磁铁候选分支 | [剧情加载](../../crates/race-host/src/story.rs)的 KAP 路径读取、`ScenarioFleet`、剧情回调、车手姿态及表现输入。回放车队、远端车手和剧情 NPC 的磁铁候选须分别核对 |
| 普通车队的配置包装、随机换路、追赶和玩家碰撞响应 | [KAP 读取](../../crates/resources/src/ai.rs)和类型化路线、`Driver::new`、`surface`、`distance`、`move_path`、`relocate_selected`、`register_obstacles`、`RenderView`、实体存储和环境查询。`resolve` 用于路面及障碍碰撞，`boxes_overlap` 还供[引擎碰撞查询](../../crates/race-engine/src/collision_queries.rs)使用 |

### 五项直接测试的去向

| 基准提交中的测试 | 后续处理 |
| --- | --- |
| `packed_routes_preserve_every_word_and_reject_malformed_packets` | B7.3 删除中间打包协议。[资源测试](../../crates/resources/src/ai.rs)覆盖负零、末点方向、圈标及容器长度。[规则测试](../../crates/rules/src/scenario_ai/context_tests.rs)覆盖非有限值、点数 18、19、65536、65537 和路线数 32、33。[模式测试](../../crates/race-engine/src/race/modes/mod.rs)验证圈标等于点数时注册失败。 |
| `kernel_preserves_static_moving_and_obstacle_surface_identity` | 保留静态 JM000、移动 DJ000、障碍空标签及命中比例 0.5、0.25、0.125。已迁入[环境测试](../../crates/rules/src/ai/environment.rs)。当前剧情车辆和落地道具都优先选移动道路，即使静态道路更近。需要比较障碍物时，只有严格更近的障碍物才能替换已选道路。等距时保留道路 |
| `scheduled_query_keeps_payload_resident_and_authored_order_on_failure` | 随 `storage` 保留，覆盖调度查询、顺序和错误返回后的状态 |
| `actual_component_phase_preserves_author_order_restores_and_retires` | 随 `storage` 保留，覆盖借用恢复、异常退出和实体释放 |
| `only_racing_uses_periodic_boost` | 已与普通追赶规则一起归档，原用例见基准提交的 `booster_tests`。种子 12345，时刻 11000，间隔 1000，当前名次 1、目标 0。道具队伍不开加速且种子不变，切到竞速后开启且种子改变 |

这五项没有直接验证完整排名、起跑状态 1、分阶段脱困或玩家碰撞。若要恢复普通 AI，先核对版本输入，再补名次相等时的随机消耗、计时等号、连续碰撞与换车覆盖等边界用例。

后续修改共享算法时复跑[剧情测试](../../crates/rules/src/scenario_ai/context_tests.rs)和[引擎模式测试](../../crates/race-engine/src/race/modes/mod.rs)，核对 Ex 打包路径、初始化、观测、释放、帧内查询和旧入口拒绝注册。共享测试若迁移，按新位置核对，不能只看通过总数。

## B5.4　旧路径状态的去向

可用 `git show 9117b5f:crates/rules/src/ai/mod.rs` 和 `git show 9117b5f:crates/rules/src/ai/path.rs` 查看本次清理前的实现。以下记录对应 B5.4 当时的生产调用。B5.5 已按剧情模式分开接触计时，并恢复 Ex 持续转向。当前行为与回归入口见[驾驶权威清单](../engine/driving-authority.zh-CN.md)。

- `contact_with` 退役后，路径状态的 `contacting` 初始为假，也没有置真的来源。因此 `move_path` 中的 1500 毫秒推移、二次朝向计算和受推时的硬碰撞回退均不可达。剧情接触独立使用 500 毫秒的车手推移，仍在运行。
- `steer` 对 1–4 类弯道写入当前时间后立即计算经过时间，结果为 0，当次便清除 `turning`。没有其他置真入口。旧代码中大于 3000 且小于 3700 毫秒的状态 2 分支及转向时的 1.2 系数无法触发。保留弯道分类、左右方向和最后采样时间。B5.5 改为仅在进入持续转向时锁存时间与方向。
- 路径状态移除 10 个恒定字段。原有 Ex 观测仍按相同类型输出这些值。路径偏移计算保留每段几何求出的横向距离，速度乘积保留弯道、路面和实际道具系数。
