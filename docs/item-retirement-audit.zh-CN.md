# 旧剧情道具服务退役核对与删除清单

**结论**　房间和剧情 AI 赛已经共用 [ItemState](../crates/rules/src/race_items/mod.rs)。可以把旧服务当作一个整体退役。删除前最值得单独保存的是附魔、拾取转换顺序、金币金额和课程脚本。仓库内只有测试显式创建旧服务。旧服务仍包含正式比赛没有接入的规则。

[A9.3 整体删除清单](#a93-旧服务整体删除清单)按实际依赖安排删除顺序。[96 条用例索引](item-retirement-cases.zh-CN.md)可按 ID 查询。

A9.1 基准为 OpenKart 提交 `3f461a4d861db3c5d078513e48c5b380ec963434`。本次对照正式入口、旧代码、合成输入和现有测试。正式玩法统一以 P3563 为准。旧实现能证明项目写过什么，不能单独证明原版 P3563 应当怎么做。外部调用兼容性不影响退役决定。

**A9.2.3 进度**　下表保留 A9.1 基准计数。“提取”类的 50 条用例已有独立核心测试，包含 [19 条附魔](item-authority.zh-CN.md#a921-道具附魔)、[17 条拾取转换和 4 条拾取事件](item-authority.zh-CN.md#a922-拾取转换)、[10 条金币奖励](item-authority.zh-CN.md#a923-金币奖励)。其中 4 条拾取、5 条陷阱和 3 条飞碟仍由旧服务验证完整流程。旧服务独测剩 96 条，分别属于复用 50 条和归档 46 条。正式比赛沿用现有奖励判定，未接入旧金额表。

## 146 条独有用例如何处理

[合成用例](../crates/rules/tests/fixtures/classic-item-authority-vectors.json)共 178 个唯一 ID。[权威清单](item-authority.zh-CN.md#a84-合成向量去向清单)记录了测试归属。先排除正式核心独测 5 条和两边共测 27 条，再按下表分配剩余用例。每个 ID 只计一次，按最需要保留的内容分类。

| 去向 | 条数 | 退役时的动作 |
| --- | ---: | --- |
| 复用 | 50 | 正式核心已有主要行为。以正式比赛的结果为准，缺边界测试时补到核心 |
| 提取 | 50 | 先保留可复用的算法、输入和随机数顺序。确认 P3563 有对应输入后再接入比赛 |
| 归档 | 46 | 保存未接入的玩法片段和差异反例，不为旧结果新增比赛分支 |
| 淘汰 | 0 | 仅针对服务协议、重复状态和失去对象的测试代码。全部 146 条输入都有对照价值 |

这些数字统计的是用例。一个算法可能对应多条用例，课程脚本也可能完全没有合成用例。**复用不代表已经把这 50 条输入逐条送入正式核心跑过**。测试读取范围和行为覆盖是两个不同问题。

### 复用现有行为

| 分组与筛选条件 | 条数 | 对照结果 |
| --- | ---: | --- |
| `equipment` 中 `operation=cubeWeight` | 24 | [Draws::choose](../crates/rules/src/race_items/draw.rs)已有分档、选池和抽取。旧表只分高、中、低，正式比赛另给领跑者一档。可复用边界输入，不照搬旧概率表 |
| `equipment` 中 `defend` 且 `item` 为 2、4、8、38 | 7 | [装备装配](../crates/race-host/src/item_tables.rs)和 [blocked、hit](../crates/rules/src/race_items/mod.rs)处理冰香蕉取高值、水苍蝇宠物与水天使。[恶魔](../crates/rules/src/race_items/devil.rs)保留赛车、宠物、特殊盾顺序 |
| `cubeCollect` 中 ID 含 `-at-gap-` 或以 `collect-full-` 开头 | 5 | 非领跑者在距离差 300、500 换档。满槽碰箱消箱且不抽道具。见 [rank_groups](../crates/rules/src/race_items/draw.rs) 和 [full_winner_does_not_pass_box_to_another_car_in_range](../crates/rules/src/race_items/tests/inventory.rs) |
| `timedCast` 中 10、18、36、11，以及 2、38 且 `protections` 不含 40 | 9 | [防护](../crates/rules/src/race_items/tests/protection.rs)已有单次盾、持续盾、队友保护和重复施放。大魔王与新大魔王都有预生效判定。保留正式接收者和时间轴 |
| `magnetAim` 全组 | 5 | [库存](../crates/rules/src/race_items/tests/inventory.rs)和[磁铁牵引](../crates/rules/src/race_items/tests/projectiles.rs)已有持有、释放、取消和失去目标。瞄准时取出首槽，保留后续道具。旧请求自带目标 ID，正式比赛自行选敌 |

### 删除前提取的算法

以下文件名均相对基准提交的 `crates/rules/src/story_item_authority/`。先在现有[合成参数](../crates/rules/tests/fixtures/synthetic-item-rules.json)上保留输入、结果和抽取次数。避免为尚无调用方的玩法再建一套常驻服务。

| 分组与筛选条件 | 条数 | 提取内容 |
| --- | ---: | --- |
| `equipment` 中 `acquire` | 17 | `rules.rs` 的 `acquisition` 和 `equipment_rules.rs` 的转换表。普通云先试主题与等级，未命中再试赛车云。之后依次尝试赛道转换、动物加速器转换和赛车转换，后一步读取前一步的结果。普通概率缺项或非正值跳过抽取 |
| `cubeCollect` 中以 `collect-rolled-`、`collect-grove-` 或 `collect-kart-` 开头 | 4 | `modern.rs` 的 `collect_step`。选中基础道具后执行转换，固定道具跳过普通转换但仍检查附魔。先写库存、消箱，再抽金币。正式 [conversions](../crates/race-host/src/item_tables.rs) 和 `Bonus::convert` 已做赛车转换，未见整条旧转换流程 |
| `enchant` 全组 | 19 | `equipment_rules.rs`、`enchant_rules.rs` 及 `configuration.rs`。分别覆盖防御 7、盾 4、水系挣脱 1、拾取与两种获赠 3、金币 1、双发 3。保留效果顺序和模式条件，见下文 |
| `equipment` 中 `mine`、`forceZone`、`coin` | 7 | `rules.rs` 的 `mitigation`、`coins`、`cube_coins`。有奖励卡时，角色概率和卡概率共用一个 0–99 的抽值，任一成功只发一次。地图力场跳过吃道具的金币机会。拾取金币可以和附魔金币相加 |
| `timedCast` 中 `item=3` | 3 | `modern/flight.rs` 的 `AwardCoins`。旧头饰成功后跳过奖励卡抽取。正式 `ItemState::hit` 对普通飞碟分别判定头饰和角色奖励。提取奖励条件和金额表，保持正式抽取顺序 |

**附魔的可复用部分**　取前 3 个合法的组别、等级组合，组号 101–120，等级 1–3。按槽位和表内顺序检查模式、来源道具和等级，首次成功就停止。旧服务打开 `itemGame`，驾照或 AI 队伍特殊模式还打开 `aiGame`，关闭首领模式。水系挣脱沿用旧编号集合 `4, 9, 13, 19, 20, 21, 22, 27, 28, 29, 34, 35`。双发只查效果是否存在。发射时赛车和附魔可分别获赠，受击时赛车未抽中才轮到附魔。附魔金币为等级乘 10。不能从[车辆调校](../crates/race-host/src/host/tuning.rs)的同名字段推断比赛已接入这些效果。

**金额和显示**　正式核心的 `awards` 是计数，[飞碟提示](../crates/race-host/src/item_media/visuals.rs)的 10 是显示值。旧 `rules.rs` 的气球破裂金额已移入 [balloon_amount](../crates/rules/src/race_items/coins.rs)。效果 0、1、2、3、4 依次为 5、随机 0–5、随机 1–5、10、88。效果 1 即使防御未成功也会破裂并抽取金额。正式比赛的气球减伤与恢复继续由核心处理，金额不据此写入玩家账户。

### 保留差异和独有玩法

| 分组与筛选条件 | 条数 | 旧服务留存内容和正式边界 |
| --- | ---: | --- |
| `specialSlot` | 8 | `Owner::cast_special_kit` 按名单顺序选未完赛对手，无目标或无库存不扣次数。盾对自己立即登记 40，其他技能在 `Use + Set` 后处理。`Press` 不允许用套件施放。[独立技能编号](../crates/rules/src/special_slot.rs)和剧情 [AttackSlot](../crates/race-host/src/story/items.rs)各有用途。核心会读 `special_shield_until`，未找到正式套件施放写入点 |
| `equipment.defend` 中 `item` 为 29、37 | 2 | `water-angel-self-bomb-affect` 对应 29，旧水天使仍进入 `Affect`。`pet-rolling-bomb` 实际输入是 37 水地雷，旧逻辑查宠物水炸弹抵抗。正式 `blocked` 的宠物分支没有水地雷，水天使另判。以输入编号为准 |
| `protection` | 4 | `State::protect/defend` 用玩家和事件号去重，重复登记保留原期限，到期当刻失效，10、18 消耗一次，特殊模式只看 40。正式核心已有叠盾和登记顺序，不需要旧事件编号体系 |
| `siren`、`sirenContact` | 3 + 3 | 旧警笛按车维护开关，较早实例到期可关闭重叠实例。旧接触可先消耗普通盾，再同刻命中。正式 [警笛测试](../crates/rules/src/race_items/tests/defense.rs)按车辆接触、打转恢复和防御状态验证，警笛自身不消费普通盾 |
| `inventoryLock` | 6 | `State::lock` 按事件保存至 `now + life - 2000 ms`，早挣脱会重算。旧编号 27、28、29、44 触发，普通 9 不触发。正式 `apply_hit` 对感染类、南瓜等按受击和后续时长取最晚解锁步，29 缺正式弹种。保留重叠与提前挣脱样例，不照搬减时常数 |
| `ufoCancel` | 4 | 旧 `cancel_ufo` 按接收者从待命中列表、区域源和子效果中清除 3、26。正式 [ClearUfo](../crates/simulation/src/race_driver/reactions.rs) 解除普通飞碟减速，[区域飞碟](../crates/rules/src/race_items/tests/area_effects.rs)继续生效。保留空目标、多接收者和施放者不同的反例 |
| `timedCast` 中 `item=23` 或 `protections` 含 40，取并集 | 5 | 23 为 `drmad`，只有[图标编号](../crates/rules/src/race_items/icons.rs)与[配色](../crates/race-host/src/host/item_outline.rs)，正式 `Item::parse` 不接收它。40 的独立盾由旧技能施放。正式恶魔已有特殊盾判定，缺完整来源 |
| `mapContact` | 7 | 旧 25 力场 4 条、17 地雷 3 条。保留地图序号、场景当前位置、各阶段冷却和发奖先后。[地图模拟](../crates/simulation/src/race_driver/maps.rs)按自身姿态与接触编号处理，力场只量水平距离。旧服务量三维距离，见[接触对照](item-authority.zh-CN.md#a88-投射物陷阱与地图接触) |
| `blastWindows` 中 `item` 为 19、22、29 | 4 | 保存起终姿态校验、爆炸窗口、迟入和同车去重。以下说明已有实现能恢复到哪一步 |

**滚动弹体只找到了部分实现。** `rules.rs` 的 `RollingSource::read` 读取 13 个数，依次为起点 3、姿态 9、速度 1。速度范围 0–300，起点各轴绝对值不超过 10⁷。起终姿态均要求正向、各轴长度平方与 1 的差小于 0.01，轴间点积绝对值小于 0.01。`modern.rs` 的 `request_modern` 校验起点距施放者至多 25。设 `t` 为 `Use` 的毫秒数，起终距离上限为 `4 + (speed + 55) × t / 1000 + 3 × ceil(t / 2)`。

终点和采样数据由调用方提供。`modern/flight.rs` 在终点按 `Set` 半径处理，生效时刻包含在内，到期时刻排除，同车命中或被挡后均记为已接触。`rolling-water-late-contacts` 在 3000 ms 开始检查，3050 ms 和 3150 ms 两车分别进入，4000 ms 结束。正式核心可复用爆炸范围和去重思路。仓库中未找到这三种弹体沿道路连续滚动的完整采样算法，未来仍需要补这部分。

## 合成用例之外的课程和库存规则

课程入口可通过 `itemAuthorityHandle` 关联旧服务。正式比赛没有创建它。下列内容按课程保存，日后有实际课程入口时由课程产生施放指令和考核条件，命中结算复用正式道具核心。

| 条件 | 应保留的行为 | 基准提交中的定位点 |
| --- | --- | --- |
| 考试 12，`school-9` | 只在课程发出的 4 号水苍蝇被本车 10 号盾挡住时记录成功。仅使用护盾还不算成功。重试清除标志 | `modern/flight.rs` 的 `ReportBlocked`，`p3563_shield_lesson_latches_only_the_defense_receipt_and_resets` |
| 考试 21，`school-14`、`school-25` | `devil` 或 `devil0` 为首个事件，接着处理 `devil1`、`devil2`。跳号和重复事件不推进。首次有效事件后有遇敌标志 | `license.rs` 的 `license_surface`，`p3563_school_devil_uses_authored_sequence_and_resets` |
| 考试 23，`school-13` | 先遇到 `waterbomb`，以起跑位置沿路线前取 100、120、140、160、180 米，时间相对事件为 −400、−300、−200、−100、0 ms。随后 `waterfly` 施放才记录目标完成。关卡发射者不计为本车用道具 | `license.rs` 的 `school_water_surface`，`p3563_water_school_uses_five_start_route_landings_and_latches_the_ordered_fly` |
| 考试 16，`school-19` | 单槽换道具，消耗一次卡，换入课程指定道具。用例为 13 换 5。重试恢复初始槽与当次额度。另有无限道具课程不扣槽 | `modern.rs` 的 `ChangeSchoolItem`、`consume_slot`，`p3563_school_item_change_uses_one_card_and_restores_the_single_slot` |
| 考试 34（`school-15`）、42（`school-26`） | 道具箱按原始序号选物品。前者 0–5 为天使，其余 EMP。后者 2 为天使、3 为水炸弹，其余导弹。倒计时已允许队友过路线触发点，保留过点时间、姿态和投放者 | `slots.rs` 的 `weights`、`modern/scenario.rs` 的 `roads_step`，`p3563_school_team_cube_weights_follow_the_authored_box_ordinals` |
| 未匹配上述学校记录的考试 | 31 的 5 号箱为磁铁，34 的 0–5 号为天使，42 的 2 号为天使、3 号为导弹、其余为水炸弹。42 的四处陷阱分别抽取两个敌手之一。41 的恶魔、黑云触发点每次尝试分别去重 | `slots.rs`、`license.rs`、`modern/scenario.rs`，`license_traps_draw_four_owners_and_use_projected_item_states` |
| 靶标、库存与重试 | 靶标缺失保留原位，关卡施放与本人使用分开。换位时期限随道具移动，同一笔换位请求重发不能重复扣费。当次发放的卡可随考试重置，持久库存不补充 | `apply_license_event`、`license_flags`、`LicenseReset`，`reorder_receipt_reentry_and_retry_never_swap_or_charge_twice` |
| 剧情车辆拾取 | 旧倒计时只让活动、移动、未完赛且绑定演员的非靶标 NPC 碰箱。排除仅表现模式、考试类型 4 和未绑定车队。另保留本车固定箱、AI 陷阱队伍限制和施放者身份 | `collect_scenario_cubes`，`l2_countdown_collects_with_stay_radius_only_for_moving_ai`、`license_mines_arm_separately_and_keep_player_team_contact_scope` |

**队友路线脚本**　[SchoolRoadAction::from_surface](../crates/rules/src/scenario_ai/mod.rs)允许省略 `event:` 前缀。`swaterbomb` 是定时水炸弹，`ufo` 是飞碟，`trap1` 是地雷，其他 `trap*` 和 `banana*` 是香蕉。`boostAI*` 直接触发队友加速 3000 ms。普通考试 34 的队友施放另按路线标签去重。不要将这些脚本变成普通 NPC 的随机选物规则。

## A9.3 旧服务整体删除清单

**范围**　基准 `88970ac9979c768a7eb4c8744078886c3433a6b4`。本轮完成核对，未删服务。仓库内显式创建 `story-item-authority` 的调用只见于引擎测试。仍有可执行的通用模式入口和按句柄启用的课程分支。可以整体移除旧服务，调用它的引擎分支需同步清理。房间和剧情 AI 赛继续使用 [ItemState](../crates/rules/src/race_items/mod.rs)。

**用例核对**　[96 条逐项索引](item-retirement-cases.zh-CN.md)列出 ID、旧预期、正式对照和差异。按下面两套口径计数，不能相加。

| 口径 | 核对结果 |
| --- | --- |
| 基准当前由谁断言 | 核心独测 43，双测 39，旧服务独测 96。合计 178 |
| A9.1 的 146 条旧独测 | 50 条已提取，其中 38 条改为核心独测、12 条双测。另 50 条可复用正式行为、46 条保留差异，合计 146 |

### 删除前保存

- [ ] 保留[全部向量](../crates/rules/tests/fixtures/classic-item-authority-vectors.json)、[合成参数](../crates/rules/tests/fixtures/synthetic-item-rules.json)、[测试读取与抽值校验](../crates/rules/src/item_vectors.rs)。保留 16 组、178 个 ID 的完整性检查。删除服务后仍有 82 条由核心直接验证，另外 96 条作为可追溯的资料。同步更新测试归属，不能把 178 当作通过的玩法测试数。
- [ ] **先移出服务内的分类表。** [classic-item-classification.json](../crates/rules/src/story_item_authority/classic-item-classification.json)在待删目录内，另存于规则测试资料目录，核对与基准内容相同。表中还有 12 条 `protectionCases`，不计入 178 条。须连同 [classification.rs](../crates/rules/src/story_item_authority/classification.rs) 的防护优先级一起留证。该表不作为正式装备配置加载。
- [ ] 保留[附魔](../crates/rules/src/race_items/enchant.rs)、[拾取转换](../crates/rules/src/race_items/acquisition.rs)、[金币](../crates/rules/src/race_items/coins.rs)和各自的独立测试。旧服务删后重新查调用方，若只剩测试，就用测试编译条件保留实现。禁止据此给正式车辆增加效果。共享的几何、恢复、区域飞碟、导弹和拾取时间规则继续正常编译。
- [ ] 对照[课程表](#合成用例之外的课程和库存规则)和[归档索引](item-retirement-cases.zh-CN.md#归档差异与独有规则的-46-条)保留触发顺序、重试条件、特殊技能、事件号、滚动弹终点和缺失项。下方基准能直接取回测试驱动与完整代码。将两份清单中指向已删文件的链接改为基准路径，保留仍有效的正式代码链接。

**向量外的优先级证据。** 基准 `classification::mode` 先将恶魔与 3、26 判为只查特殊盾。其余独立攻击在有盾标志时只查特殊盾，否则不查。余下情况有盾标志或属于 24、46 才查全部防护。保存这条顺序可解释同一件道具因标志不同产生的反例。

[旧服务单测](../crates/rules/src/story_item_authority/tests.rs)还保存了没有单独向量 ID 的顺序约束。保留以下基准测试名，便于恢复场景。

| 要查的边界 | 测试定位 |
| --- | --- |
| 陷阱批次校验先于扣槽，部分射线落空时保留有效落点 | `trap_placement_rejects_the_whole_batch_before_consumption`、`multiple_mine_placements_skip_only_missed_rays` |
| 被动抵抗仍可能获赠，地图响应在获赠前发出 | `passive_resistance_still_gives_received_gift`、`native_map_response_precedes_received_gift` |
| 滚动弹获赠恢复后保留已命中集合，定时弹冻结载体姿态 | `rolling_gift_resumes_before_the_next_shot_and_keeps_contact_history`、`timer_bomb_freezes_carrier_pose_and_hits_new_entrants_once_until_expiry` |
| 关卡攻击不计作玩家用道具，重试时仅补当次额度 | `stage_script_source_survives_cast_and_hit_without_becoming_local_item_use`、`attempt_cards_reset_to_five_but_persistent_stock_does_not_refill` |

### 分步删除和保留边界

按顺序先解除引用，再删实现。每步编译相关包。方框只在实际删除并完成验证后勾选。

1. [ ] **课程与引擎事件。** 在 [story_types.rs](../crates/race-engine/src/race/lifecycle_rules/story_types.rs) 清理 `itemAuthorityHandle`、两处 `item_authority` 和 `ItemAuthority` 绑定更新。在 [story.rs](../crates/race-engine/src/race/lifecycle_rules/story.rs) 清理 `refresh_links` 和 `linked_flags` 对 `linked_modes.items` 的读写。保留靶标原位置、磁铁使用码 5、盾挡、恶魔、水系、换位与换物的目标判定。把 `school_slot_change_requires_confirmed_reorder_and_timely_finish` 改为直接提供课程标志。旧创建测试 `linked_story_item_flags_preserve_missing_targets_and_used_item_codes` 的缺靶与物品码断言单独留在目标层。
2. [ ] **赛道回调与事件输出。** 在 [rule_driver/mod.rs](../crates/race-engine/src/race/lifecycle/orchestrator/rule_driver/mod.rs) 清理两处 `license-accepts-surface` 和 `service_events` 的存储、取出、序列化、一次性发送条件。在 [native.rs](../crates/race-engine/src/race/lifecycle/orchestrator/rule_driver/native.rs) 删 `LicenseSurfaceInput` 组装及 `license_item_surface` 调用，保留普通事件、检查点及 AI。同步修改 [sideband_tests.rs](../crates/race-engine/src/race/lifecycle/orchestrator/rule_driver/sideband_tests.rs) 的 `rule_wire`、字段数和两处旧事件注入，保留状态、动作、AI、重置、缓存和单次投递测试。
3. [ ] **模式入口。** 清理 [modes/mod.rs](../crates/race-engine/src/race/modes/mod.rs) 中的 `Mode::StoryItem`、构造、命令、快照和清理分支，以及 [context.rs](../crates/race-engine/src/race/modes/context.rs) 的 `license_item_flags`、`license_item_surface`、两套 `ItemContext` 实现和模式分派。再删 [race/mod.rs](../crates/race-engine/src/race/mod.rs) 与 [lib.rs](../crates/race-engine/src/lib.rs) 的旧服务导入。保留通用 `ModeContext`、`race_mode_create`、`ModeBuffer` 和独立比赛模式。
4. [ ] **规则目录。** 在 [规则入口](../crates/rules/src/lib.rs) 移除 `story_item_authority` 与 `special_slot` 导出。分类表移出后整删 `crates/rules/src/story_item_authority/`（基准共 19 个文件，含服务专属测试），以及仅此服务使用的 [special_slot.rs](../crates/rules/src/special_slot.rs)。保留剧情 [AttackSlot](../crates/race-host/src/story/items.rs)、车辆库存、[lesson](../crates/rules/src/lesson.rs) 与真正的课程目标。对 `LicenseFlags` 等仅用于旧传输的类型按剩余引用单独处理。
5. [ ] **队友事件与车队桥接。** [actor.rs](../crates/rules/src/scenario_ai/actor.rs) 的 `school_roads` 入队和 [scenario_ai/mod.rs](../crates/rules/src/scenario_ai/mod.rs) 的队列、读取方法、`SchoolRoadCast` 等一起清理，避免只删 `roads_step` 留下无人消费的队列。保留 `boostAI*` 原地加速及路线准入检查。核对 `ScenarioItems`、`with_items`、`with_items_in_world` 及 [context_tests.rs](../crates/rules/src/scenario_ai/context_tests.rs) 中直接走桥接的断言。将仍有效的覆盖移至命令或车队层。[command.rs](../crates/rules/src/scenario_ai/command.rs) 也会调用力场、放置、陷阱分配与认领、支援逻辑，不能随桥接删除。
6. [ ] **独立路径复查。** [回放客户端](../crates/race-engine/src/replay/client.rs) 另有 `p872-item` 分类，按删除后的生产者与回放输入单独核对。保留 [地图接触](../crates/simulation/src/race_driver/maps.rs)、[多人接触回执](../crates/race-engine/src/race/multiplayer/mod.rs)、[剧情反应与落点](../crates/race-engine/src/session_api/race_and_replay.rs) 和 [正式剧情道具](../crates/race-host/src/story/items.rs)。名称包含 item 或 authority 不能作为整块删除的依据。

### 验收

- [ ] 从仓库根执行下面的搜索。旧服务、句柄、事件类型和队列在生产代码中应无残留。单独复查传输标签、课程目标与测试，确认没有残留的旧驱动依赖。测试不能因为筛选后运行 0 项而算通过。
- [ ] 核心与宿主、课程与引擎、地图接触分别通过。P3563 实包核对宠物、香蕉、磁铁、持续盾、恶魔和 EMP。对照删除前后的正式路径结果，单列随服务退役的测试。重试、回放和多人事件仍须覆盖。
- [ ] 运行[用例 ID 核对](item-retirement-cases.zh-CN.md#复核方式)，再检查分类表、合成输入、基准路径和文档链接。`git show` 仅用于取回历史实现，不能代替核心回归。

```sh
rg -n 'story_item_authority|story-item-authority|Mode::StoryItem|itemAuthorityHandle|item_authority\b|license_item_(flags|surface)|NativeItemEvent|serviceEvents|service_events|take_school_road_cast|school_roads|special_slot\b' crates -g '*.rs'
rg -n 'p872-item|LicenseFlags|ScenarioItems|with_items_in_world' crates -g '*.rs'
cargo check --locked -p openkart-rules -p openkart-race-engine -p openkart-race-host
cargo test --locked -p openkart-rules --lib
cargo test --locked -p openkart-race-engine --lib
cargo test --locked -p openkart-race-host --lib
cargo test --locked -p openkart-simulation --features test-fixtures --lib -- race_driver::maps::
```

设置 `OPENKART_TEST_P3563_DATA` 指向国服 Data 目录，再执行实包测试。

```sh
cargo test --locked -q -p openkart-race-host --lib -- --ignored --test-threads=1 banana_resistance_uses_the_receivers_eat_effect_unless_protected pack_pet_contact_defenses magnet_recipient_gets_one_reward_per_attack full_magnet_recipient_cannot_defer_the_reward_to_impact pack_persistent_protection_keeps_the_original_recipient_clock pack_team_angel_filters_converted_devil_at_launch ufo_headband_shortens_drag_then_plays_once
```

**A9.3 删除前验证**　规则库 236 项、引擎 `linked_story_item_flags` 和 `sideband_tests` 7 项、地图 10 项、上述实包 7 项通过。未执行删除操作或删除后验收。

### 找回当时的实现

A9.3 记录最后一次核对时的完整实现和断言，A9.1 保留提取前的原函数。在仓库根目录运行以下只读命令，前提是本地保留该提交历史。课程测试位于 `tests.rs`，服务规则向量位于 `golden_vectors.rs`，事件向量位于 `tests/authority_vectors.rs`。

```sh
base=3f461a4d861db3c5d078513e48c5b380ec963434
service=crates/rules/src/story_item_authority
audit=88970ac9979c768a7eb4c8744078886c3433a6b4
git ls-tree -r --name-only "$audit" -- "$service"
git show "$audit:$service/classic-item-classification.json"
git show "$audit:$service/classification.rs"
git show "$audit:$service/tests.rs" | grep -n '^fn '
git show "$audit:$service/golden_vectors.rs"
git show "$audit:$service/tests/authority_vectors.rs"
git show "$audit:crates/rules/src/special_slot.rs"
git show "$base:$service/enchant_rules.rs"
git show "$base:$service/tests.rs" | grep -n 'p3563_'
git show "$base:$service/tests/authority_vectors.rs" | grep -n '^fn synthetic_'
```
