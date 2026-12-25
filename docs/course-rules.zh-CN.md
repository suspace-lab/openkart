# B6.1　课程规则与测试保留清单

基线为 `55d2ad9`。本文整理 OpenKart 已实现的规则、代码注释中保留的原版研究结论和已退役的课程脚本。测试断言描述项目行为。本次没有重新核对原版程序分支或实测录像。

## 一场比赛由谁判胜

| 路径 | 输入和结果 | 迁移边界 |
| --- | --- | --- |
| 正式剧情 | [桌面](../crates/race-host/src/desktop.rs)和[无窗口比赛](../crates/race-host/src/lib.rs)调用 [Mission::update](../crates/race-host/src/story.rs)。每个模拟修订只处理一次，`resolve` 锁定首个结果及原因 | 保留正式入口。先检查原时限再处理检查点奖励。普通完赛仍须检查漏过的门和未清除的靶标 |
| 旧课程 | [configure_rule](../crates/race-engine/src/race/lifecycle/orchestrator/rule_driver/mod.rs)写入 `life.rule`。[比赛推进](../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs)有此绑定才选 `Rules`。仓库内仅找到测试建立绑定 | [Story](../crates/race-engine/src/race/lifecycle_rules/story.rs)另持一份生命周期，[规则驱动](../crates/race-engine/src/race/lifecycle/orchestrator/rule_driver/native.rs)将时钟复制回比赛。后续提取目标和阶段判断，避免把第二份时钟带入正式剧情 |
| 车队课程 | [ScenarioFleet](../crates/rules/src/scenario_ai/course.rs)按 `config.exam`、车位、队伍、圈数和命中记录给出 `goals_met` 和 `failed`。目前由[车队测试](../crates/rules/src/scenario_ai/context_tests.rs)直接验证 | 保留驾照 33、34、42 和驾校 15、22、26 的条件，详见[驾驶权威清单的 B5.7.6.2 判胜表](driving-authority.zh-CN.md)。普通剧情没有自动转发这两个标志 |

## 驾照目标和输入

[StoryInit::read](../crates/race-engine/src/race/lifecycle_rules/story.rs)从 `objective` 读取考核条件。[StoryFlags::from_wire](../crates/race-engine/src/race/lifecycle_rules/story.rs)解码下列输入，[LicenseObjective::completed](../crates/rules/src/lesson.rs)判定是否达标。`examId` 不选择目标。车队的 `config.exam` 另有真实消费者，不能据此删掉。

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

**输入缺口。** 上表列的是判定所需输入。[旧规则驱动](../crates/race-engine/src/race/lifecycle/orchestrator/rule_driver/native.rs)直接采集路线圈数、碰撞次数、离开赛道、驾驶输入和加速器使用记录。`step_resident` 在上表十项中仅直接填入 `speed_booster_used`，还可读取关联的检查点、淘汰、追逐和金币结果。测试传入其他目标标志只能验证判定，不能证明自然事件已经产生或传递到课程。

**已归档的事件来源。** [道具退役清单](item-retirement-audit.zh-CN.md#合成用例之外的课程和库存规则)保存护盾回执、恶魔顺序、五个水炸弹落点及后续水苍蝇、换卡额度、队友路线脚本、道具箱序号和重试条件。若恢复这些课程，先测事件如何生成标志，再接目标判定。沿用正式道具的命中和消耗逻辑。

## 判胜和教学时序

[课程阶段](../crates/race-engine/src/race/lifecycle_rules/story/phases.rs)的先后顺序会改变同帧结果。

1. 驾照收到 `leftCourse` 立即失败，优先于教学、提前达标和过线。碰撞计数 `crashCount` 是另一项输入。
2. 绑定教学时由 `Lesson::advance` 处理输入，教学完成可直接判胜。其他目标只有配置 `finishEarly`、已达标且相对发车时间不超过时限时才提前成功。此分支早于普通碰撞次数检查。
3. 普通判断中，正数碰撞上限按 `crashCount >= collisionLimit` 失败。检查点、淘汰、追逐、AI 失败也会触发失败。无追逐且有正时限时严格超时才失败。计时检查点的奖励计入时限。阶段完成或 `progress > threshold` 时仍须达标。
4. `finish` 记录时间和结果，依次发出完赛、环绕镜头、结果音乐动作。[执行端](../crates/race-engine/src/race/lifecycle/orchestrator/rule_driver/native.rs)锁车并选择胜负动作。结算阶段严格超过 5000 ms 后只发布一次结果，驾照附带已收金币数。正式剧情保留自己的结果展示时钟。

[基础教学](../crates/rules/src/lesson.rs)保留 P3563 与 Classic 两种配置。P3563 依次要求前进、倒车、右转、左转。方向提示后严格超过 3000 ms 才解锁并重置计时，正确输入持续超过 2000 ms 才通过，中断重新计时。倒车要求负前向速度，转弯要求前进、正速度及相应转向符号。最后一步清提示、锁车、完成目标。Classic 保留第二次提示。路面提示另由 `Story::surface` 按配置名称处理，比赛中最多排队 8 条，完赛清空。

## 测试去向

| 行为 | 现有检查及后续归属 |
| --- | --- |
| 十项目标与优先级 | [驾照测试](../crates/race-engine/src/race/lifecycle_rules/story.rs)的 `license_crossing_requires_the_configured_objective_and_staying_on_course` 交叉输入十种目标，检查错误输入、正确输入和同时离开赛道。`target_objectives_require_a_nonempty_complete_set`、`license_without_an_objective_checks_course_and_crash_limit_separately` 检查空靶、部分命中、无目标和碰撞上限。提取判定时随规则迁移，保留一层字段解码检查 |
| 特殊完成条件 | 同文件 `continuous_rocket_exam_finishes_on_targets_without_magnet_or_finish_line` 覆盖提前完成、时限整点、晚 1 ms 和离开赛道。`school_drift_requires_inventory_boost_and_course_finish` 经过驻留帧，`school_slot_change_requires_confirmed_reorder_and_timely_finish` 直接验证换位与过线 |
| 教学 | [lesson](../crates/rules/src/lesson.rs)保留 `p3563_releases_each_direction_after_one_prompt_and_requires_sustained_input`。动作执行和相机切换留在引擎 |
| 靶标和引导 | [靶标](../crates/race-engine/src/race/license_targets.rs)的 `target_query_and_strike_preserve_pose_and_flags` 保留姿态、进度和命中标志。铁靶或保留靶只置 `struck`。[箭头](../crates/race-engine/src/race/license_arrow.rs)保留切向终点、100 ms 插值和指定路段隐藏至重试的两项测试 |
| 金币 | [驾照金币](../crates/race-engine/src/race/license_coins.rs)保留 `coins_follow_the_complete_driver_cycle_without_collecting_before_pairing` 和 `eaten_source_follows_the_collectors_basis_without_rebasing_the_clock`。阶段 4 配对、下一次阶段 3 才记入收集，阶段 5 不提前处理 |
| 车队和陷阱 | [车队测试](../crates/rules/src/scenario_ai/context_tests.rs)保留失败停车、比赛中才登记完赛、同刻过线顺序、首位锁定、队友倒计时加速、陷阱归属与单次消耗、重开清理 |
| 共享规则 | [检查点](../crates/rules/src/lifecycle_rules/checkpoint.rs)和[淘汰赛](../crates/rules/src/lifecycle_rules/knockout.rs)继续由正式剧情复用。保留 `linked_story_reads_checkpoint_knockout_and_coins_through_resident_owners` 和[实包重开测试](../crates/race-host/src/story/outcomes.rs)。同距离排名、[追逐旧规则](../crates/rules/src/lifecycle_rules/challenger.rs)的距离上下限与[正式剧情](../crates/race-host/src/story.rs)的超车条件留待 B6.3 核对 |
| 生命周期和发布 | 迁移前用 `resident_driver_frames_match_public_rule_actions_and_clock` 校验时钟和动作。[结果发布测试](../crates/race-engine/src/race/lifecycle/orchestrator/rule_driver/sideband_tests.rs)继续验证重开、状态变化、单次动作、失败后重试和多人结果。仅随旧协议删除专属格式断言 |

**B6.2 的迁移顺序。** 先将驾照判胜条件和上述测试移到规则层，保留事件采集、车辆操作和结果发布。再核对规则分支的调用者和重试状态。旧绑定退役时，逐项确认教学、靶标、金币、箭头和车队测试仍有归属。
