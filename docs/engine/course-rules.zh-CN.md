# B6.1–B6.4　课程规则与测试保留清单

B6.1 以 `55d2ad9` 为清点基线，B6.2 从 `209a14f` 提取判胜规则。本文整理 OpenKart 已实现的规则、代码注释中保留的原版研究结论和已退役的课程脚本。测试断言描述项目行为。B6.3.3.3 单独静态核对了 P3563 正式剧情的追逐和逃脱，旧课程其他条目沿用原有证据。

## 一场比赛由谁判胜

| 路径 | 输入和结果 | 迁移边界 |
| --- | --- | --- |
| 正式剧情 | [桌面](../../crates/race-host/src/desktop.rs)和[无窗口比赛](../../crates/race-host/src/lib.rs)调用 [Mission::update](../../crates/race-host/src/story.rs)。每个模拟修订只处理一次，`resolve` 锁定首个结果及原因 | 保留正式入口。先检查原时限再处理检查点奖励。普通完赛仍须检查漏过的门和未清除的靶标 |
| 独立课程规则 | [CourseFrame::decide](../../crates/rules/src/lesson/course.rs)接收目标、合法输入和时钟，输出继续比赛、推进教学或完赛 | B6.4 已移除引擎中的旧课程绑定。保留规则和测试，当前没有正式驾照赛将这些输入串起来 |
| 车队课程 | [ScenarioFleet](../../crates/rules/src/scenario_ai/course.rs)按 `config.exam`、车位、队伍、圈数和命中记录给出 `goals_met` 和 `failed`。目前由[车队测试](../../crates/rules/src/scenario_ai/context_tests.rs)直接验证 | 保留驾照 33、34、42 和驾校 15、22、26 的条件，详见[驾驶权威清单的 B5.7.6.2 判胜表](driving-authority.zh-CN.md)。普通剧情没有自动转发这两个标志 |

## 驾照目标和输入

[LicenseObjective::completed](../../crates/rules/src/lesson.rs)按 `objective.criterion` 选择目标，输入类型为 `LicenseObjectiveObservation`。下表保留退役前的字段名，供将来对接真实事件时查阅。旧 `examId` 不选择目标，车队的 `config.exam` 仍有独立用途。

| `objective.criterion` | 考核输入 | 需要保留的判定 |
| --- | --- | --- |
| `damage-targets` | `targets[].damage`、`hit` | 至少有一面可破坏靶，所有可破坏靶均已命中。其他靶不阻塞完成 |
| `struck-targets` | `targets[].struck` | 靶标非空且全部被击中，包括不可破坏靶。缺失项保留原序号，按未命中处理 |
| `magnet-use` | `itemUses` | 使用记录中有数字 5。关卡代为施放不能记为本人使用 |
| `shield-defense` | `shieldBlocked` | 读取成功防御回执。保留驾校 09 挡住指定攻击的条件，单纯用盾不能代替回执 |
| `devil-encounter` | `devilEncountered` | 保留首次有效遇敌标志及后续事件的顺序约束 |
| `water-sequence` | `waterSequenceEntered` | 保留水炸弹后接水苍蝇的事件顺序 |
| `speed-booster-use` | `speedBoosterUsed` | 驾校 06 读取已接受的库存加速器使用记录，普通提速不等价 |
| `slot-reorder` | `slotsReordered` | 驾校 08 读取已确认的槽位交换。换位请求和使用其他道具不能代替成功记录 |
| `item-change` | `itemChanged` | 单槽替换道具，与交换两槽分开 |
| `goals` | `goalsMet` | 外部课程目标达标。`aiFailed` 另计失败，两者可以同时为真 |

**输入缺口**　旧驱动采集圈数、碰撞次数、离开赛道和驾驶输入。十个目标中只有库存加速器使用记录直接来自车辆。检查点、淘汰与金币状态从关联对象读取。目标交叉测试能验证判定，不能证明对应事件会自然发生。恢复玩法时用正式道具和驾驶事件提供输入。

**已归档的事件来源。** [道具退役清单](../archive/item-retirement-audit.zh-CN.md#合成用例之外的课程和库存规则)保存护盾回执、恶魔顺序、五个水炸弹落点及后续水苍蝇、换卡额度、队友路线脚本、道具箱序号和重试条件。若恢复这些课程，先测事件如何生成标志，再接目标判定。沿用正式道具的命中和消耗逻辑。

## 判胜和教学时序

[课程规则](../../crates/rules/src/lesson/course.rs)只读当前帧，不保存比赛状态。以下时序来自删除前的 OpenKart 实现，区分课程判胜和已退役的动作执行，未做新的原版实测。

同帧冲突按以下顺序处理。

1. 驾照收到 `leftCourse` 立即失败，优先于教学、提前达标和过线。碰撞计数 `crashCount` 是另一项输入。
2. 绑定教学时由 `Lesson::advance` 处理输入，教学完成可直接判胜。其他目标只有配置 `finishEarly`、已达标且相对发车时间不超过时限时才提前成功。此分支早于普通碰撞次数检查，不能提前要求提供碰撞计数。
3. 普通判断中，正数碰撞上限按 `crashCount >= collisionLimit` 失败。检查点、淘汰或 AI 失败也会触发失败。时限为正时，严格超过时限才失败。计时检查点的奖励计入时限。阶段完成或 `progress > threshold` 时仍须达标。
4. 旧执行顺序为记录时间和结果、完赛锁车并选择胜负动作、环绕镜头、结果音乐。`take_result` 保留严格超过 5000 ms 才取出一次待发结果的条件。驾照在发布时附带金币数量。正式剧情沿用自己的结果展示时钟。

**计时口径**　离开赛道、教学完成和提前成功都从发车时刻计算成绩。提前成功的时限比较保留带符号时间差。普通判胜按比赛计时起点计算，可能包含回放偏移。举例来说，发车后 1000 ms 完成、回放偏移 350 ms 时，提前完成记录 1000 ms，普通过线记录 1350 ms。

[基础教学](../../crates/rules/src/lesson.rs)保留 P3563 与 Classic 两种配置。P3563 依次要求前进、倒车、右转、左转。方向提示后严格超过 3000 ms 才解锁并重置计时，正确输入持续超过 2000 ms 才通过，中断重新计时。倒车要求负前向速度，转弯要求前进、正速度及相应转向符号。最后一步清提示、锁车、完成目标。Classic 保留第二次提示。旧课程有教学时直接进入比赛，以本帧时间为起点。驾驶相机和运动锁指令由车辆执行，每个完成动作只触发一次完赛。

## 测试去向

| 行为 | 现有检查及后续归属 |
| --- | --- |
| 十项目标与优先级 | [规则核心测试](../../crates/rules/src/lesson/course/tests.rs)的 `license_crossing_requires_the_configured_objective_and_staying_on_course` 直接交叉验证十种目标和十组输入，再逐项检查同时离开赛道。`target_objectives_require_a_nonempty_complete_set`、`license_without_an_objective_checks_course_and_crash_limit_separately` 检查空靶、部分命中、无目标、碰撞上限及缺失和无效计数 |
| 特殊完成条件 | 同一组规则测试中，`continuous_rocket_exam_finishes_on_targets_without_magnet_or_finish_line` 覆盖提前完成、时限整点、晚 1 ms 和离开赛道。`school_slot_change_requires_confirmed_reorder_and_timely_finish` 验证换位和过线 |
| 同帧冲突 | `departure_then_lesson_then_early_win_precede_ordinary_failures` 检查离开赛道、教学、提前成功和普通失败的优先级。`linked_completion_still_requires_the_objective_and_no_failure` 检查检查点或淘汰完成时的目标、时限等值、超时及 AI 失败 |
| 课程输入和输出 | 十种目标名称直接解码为 `LicenseObjective` 后交叉验证。`accepted_inventory_boost_only_counts_at_the_course_finish` 检查真实使用标志、未过线和带偏移的过线。离开赛道和教学优先级另测 |
| 教学 | [lesson](../../crates/rules/src/lesson.rs)保留 `p3563_releases_each_direction_after_one_prompt_and_requires_sustained_input`。相机、运动锁和完成动作的执行顺序见上文 |
| 靶标和引导 | [靶标](../../crates/race-engine/src/race/license_targets.rs)的 `target_query_and_strike_preserve_pose_and_flags` 保留姿态、进度和命中标志。铁靶或保留靶只置 `struck`。[箭头](../../crates/race-engine/src/race/license_arrow.rs)保留切向终点、100 ms 插值和指定路段隐藏至重试的两项测试 |
| 金币 | [驾照金币](../../crates/race-engine/src/race/license_coins.rs)保留 `coins_follow_the_complete_driver_cycle_without_collecting_before_pairing` 和 `eaten_source_follows_the_collectors_basis_without_rebasing_the_clock`。阶段 4 配对、下一次阶段 3 才记入收集，阶段 5 不提前处理 |
| 车队和陷阱 | [车队测试](../../crates/rules/src/scenario_ai/context_tests.rs)保留失败停车、比赛中才登记完赛、同刻过线顺序、首位锁定、队友倒计时加速、陷阱归属与单次消耗、重开清理 |
| 共享规则 | [检查点](../../crates/rules/src/lifecycle_rules/checkpoint.rs)的 `ordered_contacts_award_each_time_gate_once_across_laps` 保留十组路面输入。[淘汰赛](../../crates/rules/src/lifecycle_rules/knockout/tests.rs)验证正式排名，另有[实包重开测试](../../crates/race-host/src/story/outcomes.rs) |
| 追逐和逃脱 | [正式剧情](../../crates/race-host/src/story/pursuit.rs)已接入[判定核心](../../crates/rules/src/lifecycle_rules/pursuit.rs)。旧课程绑定已删除。排名采样、发车和结算边界见[驾驶权威清单](driving-authority.zh-CN.md)的 B6.3.3.3 与 B6.3.4.2 |
| 生命周期和发布 | [驾驶测试](../../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs)覆盖普通车辆复位、换位与加速。[发布测试](../../crates/race-engine/src/race/lifecycle/orchestrator/sideband_tests.rs)覆盖单人重开、观察失败、确认和多人结果 |

### B6.3.4.2　旧追逐测试去向

- 随旧模块删除四项直接测试，分别验证旧配置数字格式、回调观测快照、两种命令推进方式的一致性和观测转换。公共数字校验仍由 [json_number](../../crates/rules/src/json_number.rs) 测试覆盖。追逐与逃脱玩法由[正式规则测试](../../crates/rules/src/lifecycle_rules/pursuit/tests.rs)和[实包剧情测试](../../crates/race-host/src/story/outcomes.rs)覆盖。
- [判胜测试](../../crates/rules/src/lesson/course/tests.rs)保留检查点、淘汰赛和目标组合。两种关联完成都要遵守时限。

## B6.4　课程运行框架已退役

删除前基线为 `9419bc9`。只有 `configured_rule` 和 `rule_fixture` 两个测试辅助函数建立比赛绑定。旧引擎的 `Story`、`RuleBinding`、独立时钟、动作队列及缓存均已删除。未给正式比赛添加驾照入口。

### 保留的输入和时序

- **发车和计时**　旧偏移同时作用于发车时刻和起跑特效。普通完赛用 `elapsed_origin` 从发车时刻减去有符号偏移，零起点保持零。时间戳按 u32 回绕。计时检查点才叠加已获奖励。旧计时赛无历史成绩或严格快于历史成绩时才算刷新纪录。以上偏移不适用于正式 Shadow。
- **车辆输入**　驾照专用的离开赛道标志取自物理帧，复位不得先抹掉它。旧驱动在推进前读取教学输入，比赛中在处理路面后采样本帧。检测库存加速器用 `ResultBoosterCount > 0`。缺失靶位保留原下标并按空标志处理，磁铁对应使用码 5，金币只计已收集项。
- **路面事件**　按车辆经过路面时的圈数、速度和相对时间处理检查点。非比赛阶段用无效圈数，完赛后用固定的完成用时。旧淘汰赛排除已淘汰者，同距按输入顺序，不把该顺序带入正式排名。
- **方向提示**　`route_hint` 只接受 `event:名称:in或out:next或prev` 四段格式，名称必须为已配置的 ASCII 字母串。进入显示，离开清空。旧执行端只在比赛中排队，容量为 8，完赛优先清队列。普通换圈从第 2 圈提示，最后一圈只提示一次。
- **金币**　阶段 4 配对，下一次阶段 3 才收集。阶段 3 有待收集或已收集金币时取车身锚点矩阵，其他情况用位置平移。传入本帧时间、比赛阶段和车辆复位阶段。保留 [金币变换与时序测试](../../crates/race-engine/src/race/license_coins.rs)，移除依赖旧绑定的车辆采样和场景挂接。
- **重开与复位**　车辆复位只产生复位动作。重新比赛还清空胜负、路线提示和教学显示，重置时钟。原来重置主时钟不能证明关联对象也已重置。正式剧情由 [Mission::restart](../../crates/race-host/src/story.rs)逐项重置目标和录像。

### 17 项直接依赖的去向

| 删除前的位置 | 数量 | 处理 |
| --- | ---: | --- |
| `lifecycle_rules/story.rs` | 6 | 关联读取改查检查点、淘汰、金币各自测试。缺失靶位和磁铁码见上文。删除两条旧执行路径的自比。目标解码、两种计时和库存加速移交课程测试 |
| `lifecycle_rules/story_types.rs` | 2 | 句柄双转换、补丁和诊断字段随协议删除 |
| `modes/context.rs` | 1 | 检查点接触改用核心直接验证非法标签、方向、出入、顺序、重复、跨圈与累计奖励 |
| `native_phase.rs` | 3 | 用普通驾驶验证油门松开和按下时的换位、消耗差异及倒计时和发车后的复位。多人入口仍拒绝废弃道具命令 |
| `rule_driver/sideband_tests.rs` | 5 | 删除三项旧缓存协议测试。观察失败后只确认一次改用普通比赛。旧课程无门结算由课程核心验证，普通比赛单独验证无过线记录不得登记完赛及重开清场 |

`retired_course_modes_cannot_register_a_second_race_clock_or_rule_owner` 逐项验证五个旧模式均无法创建对象。另保留两项多人发布测试。三项[绑定生命周期测试](../../crates/race-engine/src/race/modes/entity_tests.rs)改用 `bind_driving_aliases`，仍验证共享对象存活、代际归属和提前销毁后的释放。
