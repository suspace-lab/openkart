# 道具行为权威清单

从实际比赛入口定位判定和状态写入点。下表记录当前实现，原版还原程度需要单独验证。道具来源和资源检查见[道具赛核对说明](item-mode.zh-CN.md)。

**正式比赛统一采用 P3563 规则。** 房间和剧情共用道具判定，各资源包提供自己的关卡、道具表、装备数值和模型。资源格式和文件名差异在装配层处理。原版考证仍标明来源版本，已知差异留作后续扩展依据。当前没有按版本切换玩法的选项。

## 一局比赛由谁推进

| 入口 | 创建与推进 | 状态归属 |
| --- | --- | --- |
| 直连个人赛、组队赛 | [configure_grid](../crates/direct/src/room.rs) → [Authority::enable_items](../crates/race-host/src/world_session/authority.rs) → [WorldSession](../crates/race-host/src/world_session.rs) → [items::advance](../crates/race-host/src/world_session/items.rs) → `tick_on_course` | 房间持有一个 `ItemState`，随比赛检查点保存和恢复 |
| 剧情 AiKart 道具赛 | [Mission::update](../crates/race-host/src/story.rs) → [StoryItems::step](../crates/race-host/src/story/items.rs) → `tick` | 剧情持有一个 `ItemState`，重试时重建 |
| 剧情 ItemAttack 系列 | [StoryItems::attack_step](../crates/race-host/src/story/items.rs) | `AttackSlot` 管弹药和扳机，任务维护靶标、拾取冷却和命中进度，复用飞行状态 |

前两条路径都进入 [ItemState::tick_items](../crates/rules/src/race_items/mod.rs)。宿主提供车辆、输入、时间和赛道采样，接收动作并驱动车辆。直连端从 [World 快照](../crates/direct/src/world.rs) 和 [feed](../crates/race-host/src/session/feed.rs) 读取显示状态。

## 按行为查找实现

下表中未标路径的函数均位于 [rules/src/race_items/mod.rs](../crates/rules/src/race_items/mod.rs)。

| 行为 | 比赛判定或写入点 | 输入、差异与消费者 |
| --- | --- | --- |
| [道具定义与资源](#道具定义与资源) | [definition](../crates/race-host/src/item_tables/definition.rs) 选择变体、合并阶段并构建 `Definition`，由 [Definition::validate](../crates/rules/src/race_items/validation.rs) 校验 | 房间、剧情和桌面显示使用同一份状态选择逻辑。模型和音效绑定不能修改规则 |
| [装备](#装备表与比赛参数)、道具池、开局赠送 | [item_tables](../crates/race-host/src/item_tables.rs) 装配规则，`grant_opening_items` 发放 | 房间在倒计时触发。玩法输入摘要由 [item_digest](../crates/race-host/src/item_digest.rs) 生成 |
| 抢箱、满槽、刷新 | `tick_items` 选择接触者，更新 `ready` | 距离相同按座位裁决。满槽仍消耗箱子，不抽奖 |
| 抽取与转换 | [Draws::choose](../crates/rules/src/race_items/draw.rs) → `Bonus::convert` | 房间按排名和距离分档，剧情用关卡列表 |
| 入槽、递补与可用时间 | `Inventory::insert`、`pop`、`front_ready` | 入槽同时写道具和可用时间，递补时两者一起移动。见[库存时序](#库存时序) |
| 瞄准、释放、失手 | `aim_at`、`target`、`tick_items` | [MagnetBody](../crates/rules/src/magnet.rs) 计算瞄准分数，比赛选择符合条件的对象 |
| [剧情 NPC 施放](#剧情-npc-决策) | [StoryAi::decide](../crates/rules/src/race_items/story_ai.rs) → `tick_items` | 有对手的普通 AI 道具赛定时直接施放，跳过库存、瞄准和发射奖励。调度和拾取推进同一个 `rng` |
| 导弹双发与抵抗 | [race_items::rocket](../crates/rules/src/race_items/rocket.rs) 的 `double_launch`、`block` | [双发与抵抗独立判定](#导弹施放与命中)，每一发独立结算 |
| 施放与受击奖励 | `tick_items`、`ItemState::reward` | 发射者和受击者各自读取赛车能力。库存奖励从实际发奖时起等待 500 ms |
| 路线采样 | [race_items::geometry](../crates/rules/src/race_items/geometry.rs) 的 `route_ahead`、`stage_route`、`cloud_position` | [房间](../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)、[桌面剧情](../crates/race-engine/src/desktop_api.rs)和[无窗口剧情](../crates/race-engine/src/session_api/race_and_replay.rs)共用前方采样。[脚本](../crates/race-engine/src/race/modes/context.rs)还可从起点采样，云雾沿水平切线放置 |
| 地面投放与地雷 | [race_items::geometry](../crates/rules/src/race_items/geometry.rs) 的 `ground_item_point`、`room_mine_placements`、`mine_placements`、`school_mine_placements` | 房间保留落点法线和发射轨迹。[剧情 NPC](../crates/rules/src/scenario_ai/mod.rs) 和驾照各自使用对应的投放方式 |
| 飞行与接触 | `advance_cast`、`contact`、[ItemFlightState](../crates/rules/src/item_presentation/projectile.rs) | 赛道采样提供落点，比赛推进飞行与碰撞 |
| 区域飞碟 | [area_ufo_outside 与 ItemState::area_ufo_contacts](../crates/rules/src/race_items/area_ufo.rs) | 共享三维范围判定。正式比赛跟随主目标，每辆受影响的车只刷新一个子效果 |
| 护盾、赛车与宠物抵抗、气球 | `blocked`、`consume_shield`、`rocket_impact` | 防御优先级、随机数消耗和气球冷却会影响后续结果 |
| 命中与物理反应 | `hit`、`apply_hit` 产生动作，[item_motion](../crates/race-host/src/item_motion.rs) 转为 `ItemReaction` | [剧情 NPC](../crates/race-host/src/story/items/motion.rs) 接收车队命令 |
| 受击恢复与落地加速 | [race_items::recovery](../crates/rules/src/race_items/recovery.rs) 的 `hit_recovery_profile` 和 `landing_boost` | [装车](../crates/race-host/src/host/bootstrap.rs)时选定车辆恢复档位。`item_motion` 在 `hit` 阶段取得时长和门槛，[车辆模拟](../crates/simulation/src/race_driver/recovery.rs)按受击车辆判定并维护落地时间窗口 |
| 槽位显示、事件与快照 | `Inventory::hud`、[ItemState::presentation](../crates/rules/src/race_items/view.rs)、`ItemEvent` | 普通槽和取得提示按[显示时序](#显示时序)投影。扫描仍读取实际库存 |

## 库存时序

房间和剧情的玩家库存共用 [Inventory](../crates/rules/src/race_items/mod.rs)。`next_slot` 检查容量，`insert` 写入道具和绝对比赛时间 `usable_at`，0 表示无等待。检查点保存这些时间，恢复时不重新计时。

| 来源 | 写入时间 | 对本次输入的影响 |
| --- | --- | --- |
| 普通房间拾取 | `tick_on_course` 传入当前时间加 500 ms | `front_ready` 在到达期限时放行。空槽首次拾取需要新的按键，拾入备用槽或满槽碰箱不妨碍使用原有首槽 |
| 普通剧情拾取 | `tick` 传入 0 | 空槽首次拾取仍需下一次更新中的新按键 |
| `CrossoverIndi`、`DeathMatchTeam` 拾取 | 0 | 本次更新碰箱就阻止新按键使用库存，包括满槽接触 |
| 开局赠送 | 0 | 仅向空库存发放，使用后不会再次发放 |
| 施放、空发与受击获得的库存奖励 | `reward` 调用 `item_usable_at`，按发奖时的比赛时间加 500 ms | 所有使用玩家库存的模式都检查期限。同一步不能用新奖励，提前按键不排队。备用槽中的奖励不阻止使用原有首槽 |
| 递补与无目标轮转 | `pop` 保留后续道具各自的期限。可用道具轮到队尾时写 0 | 递补后仍按新首槽的时间判定。已取出瞄准的道具独立释放 |

拾取先查空位，满槽碰箱不抽奖。奖励在容量为零时跳过，有容量且配置了奖励时先抽取概率，再尝试入槽，即使已满也消耗这次随机数。更改顺序会影响后续抽取和回放。

`front_ready` 在比赛时间达到首槽期限时放行。受击、封锁、取消、碰箱和按键检查仍由 `tick_items` 处理。每步 16 ms 的房间中，发奖后 496 ms 仍不可用，512 ms 时可按键使用。等待期间不显示普通槽图标。

### 奖励时序与原版依据

P872 普通库存的原版指令分析显示，已核对的获赠和拾取共用入槽路径，默认等待 500 ms，达到期限时允许选择和移除。[旧服务的 fill_slot](../crates/rules/src/story_item_authority/modern.rs) 与正式核心共用此期限。P3563 资源测试能验证赛车奖励配置与当前比赛结果，尚无同等的原版计时证据。沿用这条期限及以下同一步结算顺序是 OpenKart 的规则选择。

1. 先处理碰箱和各车输入。已进入瞄准的道具可以独立释放。开局道具、剧情普通拾取、剧情 NPC 直接施放和独立弹药槽沿用各自规则。
2. 普通磁铁和超级磁铁锁定目标发射后，在所有车手处理完输入、推进弹道之前结算双方获赠。同一步用旧道具腾出的槽位可以收奖。多次发射按发射者座位升序处理，同一次先发射者后接收者。结算时满槽则丢弃，命中时不补发、不重复抽取。
3. 其他库存奖励仍在原触发点发放。例如香蕉接触时获赠从接触时计时。金币等非库存奖励不走入槽流程。

磁铁获赠概率改在本步输入结束后抽取，多车同时使用道具时可能改变随机数分配。这次变化从道具规则版本 39 起生效。

## 显示时序

[Inventory::hud](../crates/rules/src/race_items/mod.rs) 使用比赛时钟一次算出普通槽、禁用标记和取得提示。[ItemView](../crates/rules/src/race_items/view.rs) 的 `slots` 和 `pickups` 保存本次快照的显示结果。[房间](../crates/race-host/src/session/feed.rs)和[剧情](../crates/race-host/src/story/items.rs)共用投影。漏帧、回滚或重连时直接采用新快照，无需从碰箱音效、事件或本地收包时间推算。

| 入槽后的时间 | 使用时间条件 | 普通槽图标 | 取得提示 |
| --- | --- | --- | --- |
| 0 至 499 ms | 等待 | 隐藏 | 剩余毫秒数对 300 取余，小于 200 时显示。刚入槽时隐藏 |
| 恰好 500 ms | 放行 | 隐藏 | 仍显示，若已使用则随道具移除 |
| 超过 500 ms | 放行 | 显示 | 消失 |

上表适用于有 500 ms 期限的拾取和获赠。零期限的开局道具和剧情普通拾取直接显示槽图标。每个槽独立判断，最后一个仍在等待显示的槽决定唯一提示，包括闪烁的隐藏阶段。满槽碰箱不产生新提示，扫描、库存容量和输入判定不读显示结果。

[桌面取得提示](../crates/race-host/src/host/hud/item_screens/pickup.rs) 仅显示本地车手的图标，观战、结束和重置时清除。按 800 × 600 画布在水平中心、距顶 200 处绘制 64 × 64 图标，跟随 HUD 缩放。复用[已上传的贴图](../crates/race-host/src/host/hud/ui.rs) `itemd`，动物氮气只用本车的 `animald`，缺图时省略提示。普通槽的动物氮气回退规则不变。

时间边界、闪烁、覆盖顺序、贴图和位置参考 P872 普通库存与屏幕面板的原版指令分析。P3563 客户端资源用于核对素材，尚未用原版客户端逐帧核对显示时序。

## 道具定义与资源

[RaceItems::load_gear](../crates/race-host/src/item_media.rs) 根据道具池、赛车转换、开局赠送和奖励确定需要的道具。[剧情](../crates/race-host/src/story/items.rs)可另行加载 NPC 指定道具。两者都调用 `RaceItems::load_items`，跳过已加载的定义和由车辆推进系统处理的两种氮气。

1. [definition::Profile](../crates/race-host/src/item_tables/definition.rs) 按原始状态名分别计数，选中当前变体对应的行，保留文件顺序。选完才合并别名，例如 `Affect` 和 `StateAffect` 都映射为命中。
2. `definition::parse` 读取时间、半径和水苍蝇发射参数，调用规则核心校验。`waterbombFly` 的飞行时间取自本体，倒计时取自 `timeFlyBomb` 的 `Use`。路障导弹 `blockRocket` 只借用 `block` 的命中阶段。
3. [item_motion](../crates/race-host/src/item_motion.rs) 读取受击控制器 `firedkart` 和 `AfterBoost`。控制器存放在模型文件中，会改变车辆运动，其内容和节点编号进入[房间摘要](../crates/race-host/src/item_digest.rs)。`waterbombFly` 使用附着炸弹的受击动作，路障导弹使用导弹自己的动作。
4. [visuals](../crates/race-host/src/item_media/visuals.rs) 绑定模型和屏幕特效，[audio](../crates/race-host/src/item_media/audio.rs) 绑定音效及收听对象。音效还会读取瞄准、预警等专用状态，沿用可乐导弹的数字音效键。

| 装配用途 | 解析并校验道具定义 | 读取受击动作 | 绑定表现资源 |
| --- | --- | --- | --- |
| 房间模拟 `Grid` | 是 | 是 | 否 |
| 剧情 `Story` | 是 | 是 | 是 |
| 桌面显示 `Display` | 是 | 否 | 是 |

## 装备表与比赛参数

[房间](../crates/race-host/src/item_media.rs)和[剧情](../crates/race-host/src/story/items.rs)都调用 [ItemTables::load](../crates/race-host/src/item_tables.rs)。它先读转换和奖励表，再按基础表、地区表的顺序装配装备，最后处理赛道差异和房间开局赠送。正式比赛直接使用这些结果。

| 查什么 | 负责实现 | 保留的差异 |
| --- | --- | --- |
| 装备文件 | [Client::race_equipment_table](../crates/race-host/src/assets.rs) 复用解析缓存和训练车过滤 | 比赛先查 `etc_` 再查 `etc`，每处依次查 KML、XML、BML，取首个匹配。[资源目录](../crates/race-host/src/discovery.rs)会收集多张地区表，同目录下先读 XML |
| 玩家选装 | [equipment_row](../crates/race-host/src/host/race_equipment.rs) 查车和车牌，[resolve_rows](../crates/race-host/src/host/cosmetics.rs) 查角色和佩饰 | [ItemRow::attr](../crates/resources/src/equipment/catalog.rs) 在地区表将同一 ID 改绑到其他模型时禁止继承旧属性。查车和车牌时，单张表内重复的同类 ID 会报错 |
| 赛车和剧情对手 | [merge_equipment](../crates/race-host/src/item_tables/gear.rs) 每张表遍历一次，按类别和 ID 逐字段覆盖 | 赛车概率缺失时继承，非法值清除，显式 0 保留。逗号分隔的概率读取首值。冰雪赛道取普通香蕉和冰雪香蕉的较大值，仍只抽一次 |
| 角色与护目镜 | 同一文件的 `character_fields` 和 `lens` 供玩家与剧情对手共用 | 玩家选装的角色概率非法时报错，剧情对手沿用已有值。护目镜透明度和持续时间分别解析。玩家装备只写入分配给该玩家的席位 |

这些边界描述当前比赛行为。批量装配按 ID 合并，玩家选装还需核对模型身份。两条路径的错误处理不能互换。

### A8.6 旧服务的装备、附魔与防御

房间和剧情 AI 赛使用 [ItemState](../crates/rules/src/race_items/mod.rs)。旧服务从 [StoryRules](../crates/rules/src/story_item_authority/configuration.rs) 和逐车 [Equipment](../crates/rules/src/story_item_authority/equipment_rules.rs) 读取独立配置，由调用方逐次提供随机数。下表按 P3563 正式比赛定位行为。两边即使结果相同，也要单独核对下一次抽取的位置。

| 行为 | 正式核心已覆盖 | 旧服务退役时保留的依据 |
| --- | --- | --- |
| 道具箱、赛车转换 | [Draws::choose](../crates/rules/src/race_items/draw.rs) 区分领跑者和三个距离档，拾取时抽出道具及转换概率值，`Bonus::convert` 查已装配的表 | 旧 `CubeProfile` 有三个权重档。选中基础道具后的[拾取转换](#a922-拾取转换)已独立，旧服务保留消箱、入槽与发奖时机 |
| 发射、受击奖励 | [gains](../crates/race-host/src/item_tables.rs) 合并地区和模式覆盖，零概率移除条目。`ItemState::reward` 负责判定、入槽和期限，见[库存时序](#库存时序) | 旧发射奖励分别检查赛车和附魔，两者可同时触发。受击奖励先查赛车，未获赠才检查附魔。赛车抽中后即使槽满也不补抽 |
| 导弹、防护和佩饰 | [导弹规则](#导弹施放与命中)按 P3563 分开检查双发与抵抗。`blocked`、`rocket_impact` 和 `hit` 处理盾、宠物、气球、头饰及水天使 | 保留旧防护的玩家与事件编号、重复登记、到期边界和单次消耗。恶魔在防护前检查装备，后续跳过重复检查。[气球金额](#a923-金币奖励)和[附魔水系挣脱](#a921-道具附魔)已独立 |
| 地雷、力场与金币 | [陷阱测试](../crates/rules/src/race_items/tests/traps.rs)覆盖普通地雷与蛋类、角色奖励、独立抵抗抽取、已有护盾时的奖励 | [金币奖励](#a923-金币奖励)已保留角色与奖励卡共用抽值、地图力场例外和道具箱叠加条件。旧服务继续处理未获奖时的普通抵抗 |

**附魔算法已独立。** [A9.2.1 道具附魔](#a921-道具附魔)记录 P3563 资源、逐车输入和测试边界。旧服务保留效果触发时机、响应阶段与发奖顺序。

**已退役的重复路径。** [地图接触](../crates/rules/src/story_item_authority/modern.rs)和[飞行命中](../crates/rules/src/story_item_authority/modern/flight.rs)共用 [mitigation 和 fired_gift](../crates/rules/src/story_item_authority/rules.rs)。各入口仍决定何时消耗护盾、向谁发奖和发布什么事件。测试改用服务的装备解析及附魔防御判定，删除单独编码附魔和仅供测试的水系挣脱判定。以上依据来自代码、资源和合成用例，未据此为 P3563 增加新能力。

### A8.7 护盾、持续接触与命中结算

正式比赛沿用 P3563 统一规则。[ItemState::resolve_hit](../crates/rules/src/race_items/mod.rs) 负责普通直击、延迟雷击、超级磁铁和范围接触的共同步骤，先检查防御，未被挡下才结算命中。警笛成功命中后等打转恢复再响应，赛车抵抗则按本次施放去重。导弹的气球判定、雪人缩小和封锁发射者的 EMP 反馈仍由各自入口决定。

旧剧情服务只在 [State::protections](../crates/rules/src/story_item_authority/rules.rs) 登记防护实例。命中仍按登记顺序消耗。快照和统计改为按车汇总尚未到期的实例，`shields` 对应 10、18，`angels` 对应 11，同组取最晚到期时间。消耗一层后仍显示剩余层，到期当刻即移除，即使没有新命中也不会留下过期记录。见[叠盾回归](../crates/rules/src/story_item_authority/tests.rs)的 `protection_summary_follows_live_instances_after_hits_and_expiry`。

[正式接触测试](../crates/rules/src/race_items/tests/area_effects.rs)与[旧服务事件测试](../crates/rules/src/story_item_authority/tests/authority_vectors.rs)共用 14 条合成输入。下表记录两边的预期，不能据此推断原版之间存在版本差异。

| 场景 | 正式比赛 | 保留的旧服务依据 |
| --- | --- | --- |
| 定时炸弹、水地雷 | 定时炸弹引爆时固定位置，水地雷区分触发和爆炸半径。爆炸持续期间可命中晚到车辆，同车只计一次，到期当刻不再命中 | 4 条定时炸弹和 1 条水地雷对照逐步命中对象与存续数量，旧事件编号和回调仍由服务验证 |
| 路线炸弹 | 7 条用例覆盖半径边界和持续时间。`route-bomb-consumes-the-first-blast` 中 1050 ms 命中对手，1100 ms 仍能命中后来进入的施放者 | 首批命中后结束，1100 ms 已无爆炸 |
| 区域飞碟 | 2 条用例覆盖进出与到期。每个有效步续期，只在新建子效果时报告命中。首次接触后 99 ms 即可将截止时间从 2000 延到 2099 ms | 刷新间隔 100 ms，续期时再次报告命中。两边都允许子效果在区域消失后持续到自身到期 |

旧服务中 19、22、29 的 4 条滚动弹体用例继续保留，正式核心暂无对应弹道。旧服务的地图来源、脚本事件和逐次回调仍需单独验证。

### A8.8 投射物、陷阱与地图接触

按道具的来源选择入口。各资源包继续共用 P3563 正式比赛规则。

| 来源 | 判定位置 | 保留边界 |
| --- | --- | --- |
| 正式比赛的投射物 | [ItemState::advance_cast 和 contact](../crates/rules/src/race_items/mod.rs)推进阶段并决定接触对象。见[投射物测试](../crates/rules/src/race_items/tests/projectiles.rs) | 旧服务的滚动弹体保留起终点姿态、逐车去重、事件编号和回调期间可见的状态。正式比赛没有对应弹道 |
| 房间内投放的地雷 | [房间赛道查询](../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)调用 [room_mine_placements](../crates/rules/src/race_items/geometry.rs)确定落点，`ItemState::contact` 判定命中 | 普通雷和鸭子雷按车辆顺序只命中首辆符合条件的车。房间内布设完成后允许施放者触发，剧情单落点仍排除施放者。水地雷另有触发和爆炸两个范围 |
| 赛道自带道具 | [地图模拟](../crates/simulation/src/race_driver/maps.rs)读取场景姿态、判定重叠和推进阶段。启用外部判定时由[驱动](../crates/simulation/src/race_driver/interactions.rs)按接触编号接收一次回执 | 力场只量水平距离，隐藏地雷另检验放置轴。旧服务的 `map-contact` 按三维距离、地图序号和独立冷却处理。半径 8、水平距离 8、高差 1 时，地图力场接触，旧服务拒绝且不耗盾 |
| 旧课程和脚本请求 | [请求入口](../crates/rules/src/story_item_authority/modern.rs)校验落点，独立保留[课程脚本](../crates/rules/src/story_item_authority/modern/scenario.rs)的队伍限制与指定目标 | 编号 17、45 提交 3 个落点，37 提交 2 个，46 提交 1 个，距离上限依次为 162、104、101。非法落点整批拒绝且不扣槽。空落点表示投放落空，地雷跳过该点，油迹仍在施放者处报告失败 |

**已收拢的旧服务逻辑。** [投射物队列](../crates/rules/src/story_item_authority/modern/flight.rs)按顺序取出当前投射物，等受击奖励结算完再移回存续队列。发奖不再复制整份目标名单。地图、警笛和飞行命中共用 `received_gift`，先发布接触事件，再抽取本地奖励。主动防护挡下时跳过受击奖励，被动抵抗仍可获赠。旧服务拾取和获赠统一由 `fill_slot` 写入，与正式核心共用 `ITEM_DELAY_MS` 的 500 ms 值。正式剧情拾取例外见[库存时序](#库存时序)。

旧地图布局现在一次完成校验和读取。旧校验允许 `25.0`，随后按整数再次解析会失败。现在 `25` 和 `25.0` 均可读取，带非零小数部分的编号仍拒绝。见[旧服务测试](../crates/rules/src/story_item_authority/tests.rs)中的 `map_layout_decodes_integral_ids_and_checks_full_distance_before_defense`。

### A9.2.1 道具附魔

[附魔规则](../crates/rules/src/race_items/enchant.rs)独立负责护盾、水系挣脱、拾取转换、受击获赠、发射获赠、金币和双导弹。当前只有旧服务传入逐车附魔。房间与剧情 AI 赛均未启用这七类附魔，已有赛车、宠物和配饰效果照常生效。

- **输入与顺序**　[服务配置](../crates/rules/src/story_item_authority/configuration.rs)提供 `enchant.groups` 数值效果表和模式条件，[逐车装备](../crates/rules/src/story_item_authority/equipment_rules.rs)提供 `enchantAbilities`。保留前 3 个合法的 `groupId`（101–120）和 `tier`（1–3）组合，允许重复。按槽位和表内顺序检查，缺级、模式不符或来源道具不符时跳过。合格效果即使概率为 0 或 100 也抽一次 0–99，小于概率才成功，首次成功即停。双导弹只检查对应等级是否有该效果。
- **调用方的职责**　旧服务开启 `itemGame`，驾照或 AI 队伍特殊模式另开 `aiGame`，关闭首领模式。由[事件处理](../crates/rules/src/story_item_authority/modern.rs)决定拾取与发射顺序，[受击处理](../crates/rules/src/story_item_authority/rules.rs)将防御结果映射到响应阶段。正式[普通导弹](../crates/rules/src/race_items/rocket.rs)传入的附魔标志仍为 `false`。

**P3563 国服资源核对**　`zeta_/cn/enchant/enchant.xml` 的 101–120 组共 44 个等级，含上述七类效果。104、109、110、112、113、115、116、117 组只有第 1 级，其余各 3 级。`enchantProb.xml` 和 `desc.xml` 均引用这 20 组。106 限 `BossGame`，114、118 分别标记 `withoutBossFlag`、`withoutBoss`，119、120 限 `aiGame`。103 组效果给出概率，旧算法的金币金额仍按等级乘 10，未据此认定原版结算金额。

**正式比赛缺少的输入**　[车辆调校](../crates/race-host/src/host/tuning.rs)仅提供第 1–9 组。[车辆默认值和玩家选择](../crates/race-host/src/host/race_equipment.rs)经[比赛装配](../crates/race-host/src/host/bootstrap.rs)进入[物理能力计算](../crates/resources/src/parameters/race_equipment.rs)，按编号除以 100 取组、余数取等级，限 1–9 组、1–3 级。基础和地区车辆表的非零 `defaultEnchant` 均在此范围内。编号 `101` 代表第 1 组第 1 级，与道具附魔第 101 组无关。[调校目录](../crates/resources/src/parameters/enchant.rs)的 `group_tiers` 读取物理增量。正式道具装配还需要核实逐车实际装备的组与等级，并把资源里的道具名及效果转成规则输入，不能给全体车辆默认启用。

**回归**　[19 条合成用例](../crates/rules/src/race_items/enchant/tests.rs)验证旧算法与每一步随机数请求。合成表中 109、117 的第 3 级在实包中不存在，不能照搬。[实包测试](../crates/race-host/src/host/race_equipment.rs)独立核对组别、等级、效果种类和车辆默认值。设置 `OPENKART_TEST_P3563_DATA` 指向国服 Data 目录后运行。

```sh
cargo test --locked -p openkart-rules --lib -- race_items::enchant service_maps_enchant received_gift
cargo test --locked -p openkart-race-host --lib -- --ignored p3563_item_enchant_groups_are_separate_from_kart_defaults
```

### A9.2.2 拾取转换

**正式比赛**　[宿主](../crates/race-host/src/item_tables.rs)先读 `item/slot/transformByKart.bml`，再读地区覆盖表。普通转换接受缺省、空或 `no_flag` 的 `gitType`，概率为零时移除该赛车和来源道具的转换。[Draws::choose](../crates/rules/src/race_items/draw.rs) 在有空槽时抽道具索引和一个 0–99 的转换值，即使没有匹配的赛车转换也会抽第二次。[Bonus::convert](../crates/rules/src/race_items/mod.rs)只根据这个值转换一次。房间和剧情 AI 赛沿用此路径。

**旧服务提供的数值表**　[Acquisition::resolve](../crates/rules/src/race_items/acquisition.rs) 接受已选中的道具、赛车、主题、等级、固定标志与附魔输入。每一步都读取上一步的结果。只有旧服务使用这套顺序。

1. 普通云（0）先查 `cloudTransforms.themes` 的主题和等级。没有规则或抽取失败才试赛车云。
2. 按当前道具查 `transforms.themes`。只有缺行才查 `transforms.levels`，主题行未命中也不会补抽等级行。
3. 当前道具是加速器（6）时按 `animalBoosters` 检查赛车，命中改成动物加速器（31）。再按当前道具和赛车检查 `transforms.karts`。
4. 固定道具跳过前三步。两种来源最后都检查一次[拾取附魔](#a921-道具附魔)。普通转换缺少概率或概率非正时不抽，正概率每次抽 0–99，严格小于概率才成功。附魔沿用自己的抽取规则。

[collect_step](../crates/rules/src/story_item_authority/modern.rs) 仍负责选取基础道具，转换完成后写库存、消箱，再抽金币和发布事件。两种路径的表结构和抽取次数不同，直接把旧转换串到正式拾取会改变后续随机结果。旧算法与合成输入只用于保留已实现的行为，未据此推断 P3563 会执行全部步骤。

[核心测试](../crates/rules/src/race_items/acquisition/tests.rs) 独测 17 条 `acquire`，另从 4 条 `cubeCollect` 用例取已选中的基础道具和转换抽值，排除选取与金币抽值。[服务事件测试](../crates/rules/src/story_item_authority/tests/authority_vectors.rs) 仍按完整抽取顺序核对库存与事件。[正式拾取测试](../crates/rules/src/race_items/tests/inventory.rs)检查房间与剧情在无转换、概率边界和成功转换时的最终道具与随机数状态。另用 [P3563 实包拾取](../crates/race-host/src/item_media/sweep.rs) 验证。

```sh
cargo test --locked -p openkart-rules --lib -- race_items::acquisition synthetic_cube_collect equipment_conversions cube_inventory_is_committed pickup_always_draws
cargo test --locked -p openkart-race-host --lib -- --ignored unrestricted_conversions_reach_grid_pickups pack_reward_sources_keep_normal_grid_pickups
```

### A9.2.3 金币奖励

**正式比赛**　房间和剧情 AI 赛仍由 [ItemState](../crates/rules/src/race_items/mod.rs) 判定奖励。`awards` 记录次数，[飞碟提示](../crates/race-host/src/item_media/visuals.rs)的 10 是显示值。普通飞碟分别抽取角色奖励和头饰效果，两者可以同时生效。区域飞碟只为主目标抽角色奖励。正式比赛未接入下面的旧金额表，也未新增账户结算。

**旧服务的数值规则**　[金币规则](../crates/rules/src/race_items/coins.rs)读取 `coins.character`、`coins.amounts` 和赛车能力中的奖励字段。角色概率与已装备的奖励卡共用一次 0–99 抽值，小于任一概率就发一次。两者均非正时不抽。调用方提供随机数并处理事件。

| 入口 | 金币规则 | 旧服务仍处理 |
| --- | --- | --- |
| 地雷（17）与力场（25） | 先判定赛车 `eatMine` 或 `eatForceZone`，成功后才判角色。地图放置的力场跳过金币，地图地雷照常检查 | [mitigation](../crates/rules/src/story_item_authority/rules.rs) 仅在金额大于零时直接返回吃道具响应，否则接着判普通抵抗 |
| 普通和区域飞碟（3、26） | 头饰成功时跳过角色抽取。否则按飞碟概率和金额计算 | [飞行结算](../crates/rules/src/story_item_authority/modern/flight.rs) 先处理佩饰，再按命中顺序为每辆车记录正金额 |
| 道具箱 | 赛车 `lucciItemCube` 为正才抽。之后独立检查[附魔金币](#a921-道具附魔)，两笔可叠加 | [collect_step](../crates/rules/src/story_item_authority/modern.rs) 先写库存、消箱，再进入奖励阶段 |
| 气球 | 效果 0–4 分别给 5、随机 0–5、随机 1–5、10、88。效果 1 防御失败仍破裂，零金币与未破裂分开表示 | 佩饰成功判定、冷却与事件字段 |

[核心用例](../crates/rules/src/race_items/coins/tests.rs)独立验证抽取次数、每次上限和金额。5 条陷阱用例排除后续抵抗抽值，3 条飞碟用例从头饰结果开始。旧服务继续验证完整的防御或事件顺序。正式路径另有[陷阱](../crates/rules/src/race_items/tests/traps.rs)、[飞碟](../crates/rules/src/race_items/tests/area_effects.rs)与 [P3563 实包](../crates/race-host/src/item_media/sweep.rs)回归。

```sh
cargo test --locked -p openkart-rules --lib -- race_items::coins synthetic_equipment_vectors synthetic_timed_casts cube_inventory_is_committed balloon_and_received_gift
cargo test --locked -p openkart-race-host --lib -- --ignored pack_balloon_and_mode_rewards converted_force_zone_respects_protection_and_character_bonus area_ufo_can_be_loaded_without_adding_a_normal_pickup ufo_headband_shortens_drag_then_plays_once
```

## 导弹施放与命中

[导弹规则](../crates/rules/src/race_items/rocket.rs) 负责双发条件、抵抗来源与抽取顺序。`tick_items` 负责扣槽、创建弹道和发奖。`blocked` 处理已登记的防护和受击结果，`rocket_impact` 仅在未被挡下后处理气球与封锁倒计时。

### 原版依据与项目选择

- P872 个人赛和组队赛的普通导弹创建逻辑检查参数 21 是否缺失。普通导弹只消耗一个道具，参数存在时创建两枚独立弹体。受击方的同一参数还参与赛车抵抗。金导弹没有普通导弹的宠物与气球判定。
- 实测国服资源表中，P872 有 2 辆车配置 `useTwoRocket`，P3563 有 23 辆，值均为 100。P3563 另有 2 辆车配置 `useTwoGoldRocket`，并有独立的赛车 `rocket` 列。608 号车同时配置了双发和 `rocket=0,80`，沿用现有解析器读取首值 0。两种能力需分别判断。
- 普通导弹在两套表中都按有效参数是否存在判定双发，不额外抽取概率。缺失或 -1 表示无能力，0、30 和 100 均触发双发。0 和 30 是合成测试边界。金导弹继续单独按 `useTwoGoldRocket` 的概率判定。P3563 的装备表能确认字段，尚未独立验证原版可执行程序的抽取顺序。
- 双发只结算一次发射奖励，两发沿用现有的 150 ms 间隔，有各自的事件、目标接触和防护判定。剧情 NPC 的直接施放仍跳过玩家赛车加成。其他道具原有的施放抽取保持不变。

### 正式比赛的抵抗顺序

[道具规则版本](../crates/race-host/src/match_rules.rs)升至 41。移除了导弹、警灯的全表开关和水苍蝇的版本标志。[房间规则摘要](../crates/race-host/src/item_digest.rs)保留实际装备、计时、动作等输入。旧规则的随机数序列可能不同，联机各端需同步更新。

| 行为 | 判定与抽取顺序 |
| --- | --- |
| 普通、可乐和世界杯可乐导弹 | 先查有效目标的宠物，再查受击赛车的 `rocket`。宠物成功时跳过赛车。赛车行存在但该列缺失时仍抽一次，视为未抵抗。主动防护优先决定格挡与消耗，不取消以上抽取 |
| 双发与奖励 | `useTwoRocket` 只决定普通导弹双发。只有双发属性的车不会因此抵抗导弹。制导、随机和可乐导弹可复用普通导弹的受击奖励键，奖励键不决定防御。已被挡下的弹体不消耗气球 |
| 警灯 | 已有防护、`DeathMatchTeam` 模式或赛车编号为零时跳过赛车抵抗。其余接触抽一次，按受击赛车的 `siren` 判定。缺列不抵抗，其他车的配置不改变抽取次数 |
| 水苍蝇 | 普通水苍蝇按 P3563 抬高起飞。其他飞行变体保留各自起点，400 ms 后进入共用接近轨迹，命中时间仍由道具定义决定 |

**历史差异。** P872 原版的共享参数行为见上节。[旧课程服务](../crates/rules/src/story_item_authority/rules.rs)保留旧输入和回调语义，仍先检查赛车双发参数再查宠物。房间和剧情比赛不调用该服务。使用旧资源包也不会启用这条路径。

## 剧情 NPC 决策

### 关卡配置与装配

A8.5.1 按国服资源的 `scenario.bml`、`scenarioSteps.bml` 和 `aiKart.bml` 逐级核对类型 34、35 中 `gameType=item` 的关卡。下表的 130 个关卡均通过 [RacePack::story_mission](../crates/race-host/src/story.rs) 加载。末列仅统计非零等级中显式设置 `isAiItemFree=false` 的关卡。

| 资源 | AI 道具关卡 | 非零等级 | 零级 | 限定道具池 |
| --- | ---: | ---: | ---: | ---: |
| P872 CN | 39 | 32 | 7 | 3 |
| P3563 CN | 91 | 80 | 11 | 21 |

[关卡装配与输入](../crates/race-host/src/story/items.rs)为所有资源包中有对手的普通 AI 道具赛创建 `StoryAi`。创建后 NPC 槽容量为零，等级为零也不会退回普通库存。缺省等级为 0，缺省 `isAiItemFree` 为真。重试时恢复初始调度和比赛随机数状态。独立攻击关卡走 `AttackSlot`。

P872 的 32 个非零等级关卡现在也由 `StoryAi` 调度，另外 7 个零级关卡禁用施放。NPC 不再靠 `itemActive` 触发库存使用。自由池的云统一使用 `Cloud2`。如果资源包缺少 `item/cloud2/item.bml`，[装配层](../crates/race-host/src/item_tables/definition.rs)改读同包的 `cloud` 资源。已有文件损坏时仍报错。玩家道具池保持关卡原配置。

两版 `chapter_nymph:17:0` 均配置等级 2、限定列表，原文将 `Shield` 写成 `Shild`。玩家道具池通过 [canonical](../crates/race-host/src/item_tables.rs) 修正拼写，NPC 直接匹配原文，因此该关的 NPC 池不含护盾。该拼写差异与版本无关，保留现状。

### 原版决策依据

A8.5.3 静态核对了 P3563、P872 原客户端的普通和 Ex 两种 AI 关卡。P3563 快照记录的源文件哈希与本地原客户端一致。P872 仅有快照可供核对。以下结论限于决策代码，未做原客户端实机逐帧对照。

- 四个入口均要求等级大于零、计时间隔严格超过 3000 ms。施放概率、施放者名次权重、目标抽取和道具名次筛选与下节的公式一致。对领跑玩家的飞碟加权可达。
- **水炸弹不按距离加权。** 每个入口分别检查自由池和限定池，共八条路径。沿条件分支检查到权重求和，八处均无条件跳过距离计算，没有其他分支进入该段。名次仍影响道具能否入选。此结论只涉及抽取概率，投放位置另算。
- 两版抽取顺序和基础权重相同，首项云的编号不同，P3563 为 114，P872 为 0。旧服务限定池中的距离加权不迁入任一版本。

### 正式调度和施放

[StoryAi::decide](../crates/rules/src/race_items/story_ai.rs) 在 [ItemState::tick_items](../crates/rules/src/race_items/mod.rs) 处理碰箱前为全场决定至多一次施放。NPC 使用 CRT 随机数算法，和碰箱共用同一个 `rng`。调整抽取次数或先后顺序会影响玩家下一次拾取。

基础权重按抽取顺序为云 10、飞碟 3、恶魔 4、水苍蝇 7、导弹 13、香蕉 8、水炸弹 11、护盾 7、地雷 5、加速器 15。先按关卡筛选，再按本轮名次调整。列表中的重复名称不会增加权重。

1. 等级为零或没有对手时不抽取。以首个非零时间为起点，严格超过 3000 ms 才尝试。先重设起点，再抽 0 到 99，抽值不超过 `20 × 等级 + 20` 才继续。失败也要等到下一轮。
2. 按路线进度排名。施放者权重为 `8 − 与玩家的名次差`，相邻时再乘等级。目标抽值小于 `40 + 10 × 等级` 或仅有一辆 NPC 时选玩家，否则额外抽一辆 NPC，抽到自己则顺延一位并循环。
3. 按表序累计权重。目标落后于施放者时排除水苍蝇、水炸弹和导弹，否则排除云、香蕉和地雷。选中领先的玩家时，已启用的飞碟加权 `4 × 等级 + 4`。总权重为零时跳过道具抽取。
4. 导弹追踪选定目标，水苍蝇追踪施放者前一名，飞碟追踪第一名。施放者自己领先时飞碟已抽取但不发射。直接施放跳过库存、瞄准、赛车双发和发射奖励。水炸弹按施放车辆前方 200 的路线位置投放。

### 旧服务行为归档

A8.5.4 移除 `story_item_authority` 的独立决策与定时调度。仓库内直连和剧情比赛均未调用这两条路径。旧服务不再接受 `begin(kind=decision)`、命令顶层的 `ai` 或 `configure.settings.ai` 配置，快照不再输出 `lastAi`。外部调用方如有使用需调整。指定道具和车辆的 `begin(kind=npc)`、课程脚本、驾照判定、飞行与命中更新仍保留。

下表归档退役前的差异。可用 `git show 494cab0:crates/rules/src/story_item_authority/decision.rs` 复查旧决策，同一提交下的 `mod.rs`、`modern.rs` 和 `tests.rs` 分别记录调度、施放和旧协议用例。

| 核对点 | 旧服务 | 正式比赛 |
| --- | --- | --- |
| 随机数和道具池 | 逐次请求外部整数抽取，限定池按数字 ID 过滤 | 比赛种子驱动，限定池按名称匹配。云和地雷仅进入自由池，磁铁不在十项表内 |
| 选敌 | 组队时先剔除自己和已知同队车辆，再抽候选。无敌方时可以放弃 | 普通剧情车没有队伍，选车不走组队筛选 |
| 水炸弹 | 限定池、目标为玩家、水炸弹权重非零时，按单精度计算进度差的绝对值。大于 100 且不超过 150 时增加 `4 × 等级 + 4` | 名次不变时不按这段距离额外加权 |
| 实际目标与装备 | 水苍蝇和飞碟沿用决策目标，普通导弹检查赛车及附魔双发 | 按上节重新选取实际目标，直接导弹只发一枚 |

以 `chapter_tomb:10:0` 为例，等级 1、玩家领先唯一 NPC 120 时，正式权重总和为 46。只加入旧水炸弹加权会使总和变成 54。保持正式随机算法和抽取顺序，种子 19、23、22 的结果将从导弹、水苍蝇、加速器分别变成水炸弹、导弹、水炸弹。这些种子用于 OpenKart 回归，原版是否执行加权由上面的控制流核对确定。

[规则回归](../crates/rules/src/race_items/tests/story_npc.rs)覆盖阈值、名次、目标、距离、随机数顺序和直接发射。自由池和限定池均检查进度差 100、101、120、150、151，另用自由池相邻抽值核对水炸弹的权重边界及抽取后的种子。[关卡回归](../crates/race-host/src/story/items/stage_tests.rs)核对两版装配和 P3563 实际施放。[关卡遍历](../crates/race-host/src/item_media/sweep.rs)核对两包 130 个关卡的调度、重试和自由池云道具。第二条命令需要设置 `OPENKART_TEST_P872_DATA` 和 `OPENKART_TEST_P3563_DATA`。

```sh
cargo test --locked -p openkart-rules --lib -- story_npc legacy_service_rejects_npc team_rocket_rechecks_target_team
cargo test --locked -p openkart-race-host --lib -- --ignored --test-threads=1 story_npc_schedule p3563_stage_items
```

## 其他道具的判定边界

| 行为 | 保留差异的依据 |
| --- | --- |
| 香蕉与冰香蕉 | [装配](../crates/race-host/src/item_tables.rs) 在冰面主题取两项抵抗概率的最大值，历史服务在接触时取最大值。两者只比较一次随机值，正式比赛保留装配期计算 |
| 水苍蝇、水炸弹与监狱水炸弹 | 已有防护时跳过普通水系抵抗。监狱水炸弹绕过普通水炸弹抵抗，命中后仍可触发水天使。雪球的宠物字段和护盾下的抽取不同 |
| 恶魔与警灯 | [恶魔](../crates/rules/src/race_items/devil.rs) 在预生效阶段依次检查赛车、宠物和特殊盾。警灯按接触判断，已有防护时跳过赛车抵抗 |
| 地雷与力场 | `eat_mine` 和力场各自处理角色奖励与吃掉陷阱的条件。已获角色奖励、护盾消耗和显示效果需要分别断言 |

## 旧客户端与剧情服务的边界

A8.2 已移除 `openkart_rules::item_authority`。[多人赛](../crates/race-engine/src/race/multiplayer/mod.rs)和[规则驱动](../crates/race-engine/src/race/lifecycle/orchestrator/rule_driver/native.rs)都拒绝 `item-authority-configure` 与 `item-authority`。仓库内的直连房间和剧情 AI 赛原先都没有创建这个客户端。仓库外直接调用这些接口的程序需要调整。

- [输入分发](../crates/race-engine/src/race/lifecycle/orchestrator/input_timeline.rs)保留原先未创建客户端时的行为，使用加速器和换位仍交给车辆驱动。独立的 `item-driver`、`item-contact-state` 和 `item-affect` 命令继续工作。多人磁铁视距直接读取车身坐标，按分量将非有限值置零，在转成单精度瞄准向量前按 30 单位筛选。
- [回放](../crates/race-engine/src/replay/io.rs)仍通过 `ItemPoseRow` 读取参与者姿态。引擎不再为旧客户端拼装剧情车、靶标和回放姿态，也不再从它取远端角色的受击矩阵。
- [story_item_authority::Owner](../crates/rules/src/story_item_authority/mod.rs) 仍可通过 [story-item-authority 模式](../crates/race-engine/src/race/modes/mod.rs) 创建。桌面构建公开 [race_mode_create](../crates/race-engine/src/cold_runtime.rs)，课程仍可绑定 `itemAuthorityHandle`。直连房间和剧情 AI 赛未创建此服务。[服务飞行逻辑](../crates/rules/src/story_item_authority/modern/flight.rs)调用公共区域飞碟判定，自行管理接触事件和刷新节奏。

### 共享数据与旧服务的边界

- [lesson](../crates/rules/src/lesson.rs) 管理靶标结果 `TargetFlags`、位置与进度 `TargetObservation`、驾照考核结果 `LicenseFlags`。[靶标](../crates/race-engine/src/race/license_targets.rs)与[课程判定](../crates/race-engine/src/race/lifecycle_rules/story.rs)直接使用这些类型。旧服务仍负责生成自己那份考核结果。靶标缺失保留原序号，未启用的考核省略字段，已启用但没达成的考核写入 `false`。
- [ModeBuffer](../crates/rules/src/lifecycle_rules/mod.rs) 提供模拟数据读写。[ModeContext 和 ItemContext](../crates/race-engine/src/race/modes/context.rs) 分别使用它。尾流和靶标无需实现旧道具服务的地图查询、道具事件和 NPC 控制。剧情服务专用的 `LicenseSurfaceInput` 和 `NativeItemEvent` 随对应命令入口保留。

## 逆向成果保留清单

### A9.3 旧服务退役边界

[96 条用例索引](item-retirement-cases.zh-CN.md)逐项核对剩余的旧服务独测输入。其中 50 条可复用正式行为，46 条保留为差异或独有玩法。旧合成权重、事件编号、特殊套件和滚动弹窗口只作对照。另有 82 条已经由核心测试直接验证，见[向量去向](#a84-合成向量去向清单)。

[整体删除清单](item-retirement-audit.zh-CN.md#a93-旧服务整体删除清单)列出课程绑定、事件输出、模式分发、规则目录和车队依赖。**旧服务尚未删除。** 删除前先移出 [道具分类表](../crates/rules/src/story_item_authority/classic-item-classification.json)，保留[课程与重试规则](item-retirement-audit.zh-CN.md#合成用例之外的课程和库存规则)、合成数据和 A9.2 已独立的算法。独立的车队命令、地图接触、正式比赛与剧情 AI 仍由现有入口负责。

以下按行为记录迁移时需要保留的证据。原版依据以各节注明的资源、指令分析为准。旧实现、注释和合成用例可以帮助发现差异，不能单独证明原版行为。标为“待核对”的项目不改变当前比赛规则。

| 行为 | 需要保留的依据与边界 | 正式比赛覆盖和后续处理 |
| --- | --- | --- |
| 路线、投放、受击恢复 | [旧客户端行为记录](#旧客户端行为记录)记录地雷落点部分落空、按下边沿、挣脱次数与延迟、落地输入窗口 | **部分共用**。[几何和恢复回归](#路线落点与恢复回归)已覆盖公共算法。另核对不同受击事件的计数清除、地图道具身份和附着炸弹的挣脱门槛 |
| 瞄准、库存和换位 | [旧客户端](#旧客户端行为记录)的姿态回退与锁定，[旧服务](../crates/rules/src/story_item_authority/modern.rs)的满槽吃箱、获赠期限、换位保留期限 | **已有正式测试**。[库存时序](#库存时序)与[库存测试](../crates/rules/src/race_items/tests/inventory.rs)覆盖可用时间、瞄准取消、满槽和磁铁获赠。保留事件先后与随机数消耗的反例，单独核对换位卡扣费 |
| 导弹、装备和附魔 | [装备表规则](../crates/rules/src/story_item_authority/equipment_rules.rs)、[附魔](../crates/rules/src/race_items/enchant.rs)记录双发、抵抗、挣脱、奖励和金币判定 | **部分共用**。[导弹判定](#导弹施放与命中)已抽出共用条件。[附魔算法](#a921-道具附魔)和[金币奖励](#a923-金币奖励)已独立。[装备与防御对照](#a86-旧服务的装备附魔与防御)记录发奖顺序 |
| 区域飞碟、EMP 和持续接触 | [旧飞行处理](../crates/rules/src/story_item_authority/modern/flight.rs)记录飞碟刷新、爆炸持续期间迟入、逐车去重与过期 | **部分共用**。见[接触对照](#a87-护盾持续接触与命中结算)和[区域飞碟回归](#区域飞碟回归)。保留刷新频率和路线炸弹首次命中后的差异 |
| 盾、警笛、陷阱和地图道具 | [保护登记](../crates/rules/src/story_item_authority/rules.rs)、[事件用例](../crates/rules/src/story_item_authority/tests/authority_vectors.rs)记录实例消耗、地图来源、首次有效命中与奖励顺序 | **已移除重复护盾期限**。[正式防御](../crates/rules/src/race_items/tests/defense.rs)和[陷阱](../crates/rules/src/race_items/tests/traps.rs)已有相应用例。见[地图与玩家投放的差异](#a88-投射物陷阱与地图接触) |
| 剧情 NPC 和关卡脚本 | [旧服务行为归档](#旧服务行为归档)记录先筛敌车再抽道具、整数抽取与旧距离加权。[脚本](../crates/rules/src/story_item_authority/modern/scenario.rs)保留道具箱原始序号及发射者 | **旧决策已退役**。[正式调度](#正式调度和施放)以 P3563 为准，所有资源包均跳过距离加权。课程专属脚本仍需单独核对 |
| 驾照目标和重试 | [驾照事件](../crates/rules/src/story_item_authority/license.rs)和[关卡测试](../crates/rules/src/story_item_authority/tests.rs)记录盾防御回执、恶魔触发次序、五个起跑路线落点、水苍蝇后续触发及重试重置 | **保留课程语义**。用 `linked_story_item_flags_preserve_missing_targets_and_used_item_codes` 核对旧服务到课程的传递。独立验证考核结果的缺项与布尔值 |
| 特殊槽、换位卡与回调 | [特殊槽](../crates/rules/src/special_slot.rs)、[服务测试](../crates/rules/src/story_item_authority/tests.rs)记录尝试次数和持久库存的区别、调用重入与重试只能扣费一次 | **区分玩法与协议**。保留消耗、重试与抽取顺序。暂停回调、旧消息格式和回执序列化留在旧入口，剧情 `AttackSlot` 另行验证 |

### 旧客户端行为记录

下表归档 A8.2 删除的客户端分支，供以后与原版逐项对照。未接入正式比赛的分支没有移入 `ItemState`。可用 `git show 1e7d572:crates/rules/src/item_authority/geometry.rs` 查看当时的请求组装，同一提交下还可查 `item_authority/{inputs,mod,wire}.rs` 和 `race_items/{geometry,recovery}.rs`。

| 旧分支 | 核对要点与现有去向 |
| --- | --- |
| 后置与投放 | 0、1、43、8、25 沿车后方偏移 `车身字 258 × 碰撞缩放第 2 分量 + 半径`，仅接受有限正值。17、45 的地雷落点保留在[公共几何](../crates/rules/src/race_items/geometry.rs)。37 沿车右轴先 +3 后 −3，46 取中心并附带展平的基向量。各点向上 1 后向下探测 100，保留落空位置。9、20、27、34、44、47 取路线前方 200 |
| 19、22、29 滚动终点预测 | 从车前 2 单位出发，水平初速为车速模长加 55，每步至多 2 ms。由候选点上方 2 向下探测 4，命中后在落点上方 0.7 处用半边长 0.5 的定向盒先查动态再查静态接触。法线与前进方向点积为负且法线 Y 小于 0.65 时反射，速度模长乘 0.9 后转为水平，本步停在原处。仅 30 单位长探测命中时按速度乘步长下落。未受阻且无位移时停止。精度与终点朝向见旧 `rolling` |
| 水系挣脱 | 以事件 ID 替换或移除计数，保留地图实例 ID。仅左右按下计次，次数与延迟都满足才可挣脱，到期即清除。持续 1000 ms 时，载体 120 为 7 次和 500 ms，载荷 121 为 11 次和 750 ms。现由[车辆模拟](../crates/simulation/src/race_driver/local_item_effects.rs)验证门槛 |
| 落地加速 | [规则](../crates/rules/src/race_items/recovery.rs)验证车辆等级和受击资格，[模拟](../crates/simulation/src/race_driver/recovery.rs)验证落地前 250 到落地后 100 ms 的闭区间、两侧扩展 2000 ms、单次消耗与基础窗口落地后 500 ms 截止。旧地图来源分支允许 17、45，37 仅允许早期扩展与晚期系列。正式比赛原先只用非地图分支 |
| 远端姿态和消息 | 旧客户端把坐标换为 `[x,z,-y]`。坐标或基向量有非有限分量时禁用整组锚点，磁铁只把无效坐标分量置零。旧请求序列化、客户端释放、渲染批次和本地输入截获随入口移除。表现层仍有[独立用例](../crates/rules/src/item_presentation/mod.rs) |

### 测试材料与核对方法

#### A8.4 合成向量去向清单

[向量文件](../crates/rules/tests/fixtures/classic-item-authority-vectors.json)有 16 组、178 个唯一 ID。按每条记录所在的组查下表，`equipment`、`cubeCollect`、`timedCast` 和 `blastWindows` 还需区分具体用例。**43 条已迁入规则核心，39 条由核心与剧情服务同时验证，96 条仍只由剧情服务验证。** 同时验证表示共用输入，允许各自检查不同字段或明确记录的差异。这批数据是合成用例，不能单独作为原版行为依据。

[测试读取入口](../crates/rules/src/item_vectors.rs)只在单元测试中编译。`classic_item_vector_inventory` 检查格式版本、组名、各组数量和 ID 非空且全局唯一。它不验证玩法。改动向量时，同步检查对应的行为测试和下表，删除服务前逐组确认接替用例或记录归档原因。

| 分组 | 条数 | 当前测试 | 迁移边界或待核对项 |
| --- | ---: | --- | --- |
| `ufoRadius` | 5 | [核心范围](../crates/rules/src/race_items/tests/area_effects.rs) `area_ufo_radius_matches_classic_vectors` | 已迁移。直接调用 `area_ufo_outside`，覆盖半径相等、单精度下一步、三轴距离和零半径 |
| `equipment` | 67 | [服务规则](../crates/rules/src/story_item_authority/golden_vectors.rs) `synthetic_equipment_vectors`、[核心导弹](../crates/rules/src/race_items/tests/rockets.rs)和[库存奖励](../crates/rules/src/race_items/tests/inventory.rs) | 17 条[拾取转换](#a922-拾取转换)和 2 条[金币](#a923-金币奖励)已迁入核心。3 条导弹、7 条库存奖励、3 条地雷和 2 条力场双测。其余 33 条仅服务验证，含权重 24、防御 9 |
| `protection` | 4 | 服务规则 `synthetic_protection_vectors` | 对照[正式护盾](../crates/rules/src/race_items/tests/protection.rs)的登记顺序、到期边界和消耗实例 |
| `siren` | 3 | 服务规则 `synthetic_siren_vectors` | 区分施放者，核对重叠实例与到期时刻 |
| `inventoryLock` | 6 | 服务规则 `synthetic_inventory_lock_vectors` | 对照逐实例解除与正式比赛的最晚解锁时间，保留普通水炸弹反例 |
| `ufoCancel` | 4 | 服务规则 `synthetic_ufo_cancel_vectors` | 核对 EMP 按接收者解除、多个目标和空目标 |
| `enchant` | 19 | [规则核心](../crates/rules/src/race_items/enchant/tests.rs) `synthetic_enchant_vectors` | 保留附魔等级、适用模式与抽取顺序。正式比赛尚无同等输入 |
| `specialSlot` | 8 | [服务事件](../crates/rules/src/story_item_authority/tests/authority_vectors.rs) `synthetic_special_slot_casts_and_resolves_in_story_authority` | 保留库存、空目标扣费和技能时序，独立于剧情 `AttackSlot` |
| `cubeCollect` | 9 | 服务事件 `synthetic_cube_collect_publishes_expected_inventory`、[核心转换](#a922-拾取转换) `cube_conversions_between_selection_and_coin_draws` | 4 条转换双测，ID 前缀为 `collect-rolled-`、`collect-grove-`、`collect-kart-`。其余 5 条由服务验证距离分档和满槽消箱 |
| `sirenContact` | 3 | 服务事件 `synthetic_siren_contacts_publish_expected_events` | 对照[正式防御](../crates/rules/src/race_items/tests/defense.rs)的接触、重入与护盾消费 |
| `timedCast` | 17 | 服务事件 `synthetic_timed_casts_publish_expected_events`、[核心金币](#a923-金币奖励) `timed_ufo_coins_follow_the_recorded_headband_result` | 3 条普通飞碟（`item=3`）双测。其余 14 条仅服务验证目标、结算时刻和防御顺序 |
| `magnetAim` | 5 | 服务事件 `synthetic_magnet_sequences_preserve_held_items_and_slots` | 对照[正式库存](../crates/rules/src/race_items/tests/inventory.rs)的取消、无目标、自身排除和递补 |
| `mapContact` | 7 | 服务事件 `synthetic_map_contacts_publish_expected_events` | 保留地图来源、三维半径、地雷吃掉与奖励先后。赛道力场另测水平半径 |
| `areaContact` | 2 | 2 条共用。核心 `area_ufo_compares_classic_refresh_and_expiry`，服务 `synthetic_area_ufo_contacts_refresh_and_expire` | 对照进出、刷新间隔、命中事件与父子效果到期 |
| `blastWindows` | 16 | 12 条共用。核心 `race_blast_windows_compare_classic_contacts`，服务 `synthetic_blast_windows_preserve_late_contacts_and_expiry` | 定时、地雷和路线爆炸对照迟入、自击、去重和过期。4 条滚动弹体仅服务验证 |
| `groundContact` | 3 | 3 条共用。[正式陷阱](../crates/rules/src/race_items/tests/traps.rs) `room_mines_match_classic_ground_contacts`，服务 `synthetic_ground_mine_uses_first_eligible_racer` | 核对同一落点的首个有效目标、越界跳过和单次命中。单落点输入不验证路面采样 |

`rocket_defense_compares_classic_vectors_with_the_common_rules` 使用[合成装备参数](../crates/rules/tests/fixtures/synthetic-item-rules.json)核对 3 个 ID。`pet-rocket-protection` 和 `pet-rocket-boundary` 的抽值 22、23 仍匹配服务结果。`kart-dual-rocket-priority` 保留为差异用例。旧服务用双发参数挡下导弹，正式规则在宠物抽值 99 未通过后再抽一次赛车，缺少独立抵抗列，导弹通过。三条只计入 `equipment` 一次。

`race_rewards_match_classic_gift_vectors` 读取全部 4 条 `firingGift` 和 3 条 `firedGift`，固定比赛种子复现抽值，核对正式 `reward` 的入槽道具、500 ms 期限、奖励计数和最终种子。零概率按宿主装配后的缺项传入。这 7 条只验证奖励判定，不覆盖事件触发时机。真实资源另用 [P3563 磁铁发射](../crates/race-host/src/item_media/sweep.rs)验证，设置 `OPENKART_TEST_P3563_DATA` 后可独立运行 `magnet_rewards_can_strike_during_launch::p3563`。

下面的命令分别检查课程与服务的规则、引擎接线和正式比赛。涉及玩法差异时，再按下一节选择真实资源回归。

```sh
cargo test --locked -p openkart-rules --lib -- protection area_ufo blast_windows siren
cargo test --locked -p openkart-rules --lib -- ground_contact ground_mine trap_placement oil_placement rolling_ map_ received_gift
cargo test --locked -p openkart-simulation --features test-fixtures --lib -- race_driver::maps::
cargo test --locked -p openkart-rules --lib -- classic_item_vector_inventory lesson:: story_item_authority:: item_presentation:: sight_position_
cargo test --locked -p openkart-race-engine --lib -- license_targets:: linked_story_item_flags license_target_ordinals rule_advance_ multiplayer_snapshot_ slipstream::
cargo test --locked -p openkart-rules --lib -- race_items::
```

## 按比赛入口选择回归测试

只涉及道具判定的改动，先运行 `openkart-rules`。测试使用[同一组车辆和道具参数](../crates/rules/src/race_items/test_fixtures.rs)，直接调用比赛使用的 `ItemState`。测试数据仅在单元测试或 `test-fixtures` 功能开启时编译。

| 要核对的行为 | 测试位置 | 验证范围 |
| --- | --- | --- |
| 拾取、库存、瞄准、剧情 NPC | [inventory](../crates/rules/src/race_items/tests/inventory.rs) | `slot_timing` 覆盖房间与剧情、499/500/501 ms、HUD、检查点重放、开局赠送、递补、轮转、瞄准、特殊模式、磁铁交换处理顺序、同时发射、同一步腾空、奖励递补和满槽抽取。另测 NPC 直接施放时玩家道具保持不变 |
| 装备表与地区覆盖 | [gear::tests](../crates/race-host/src/item_tables/gear.rs)、[选车](../crates/race-host/src/host/race_equipment.rs)、[候选路径](../crates/race-host/src/discovery.rs) | 缺失、零值、非法值、同号不同类别、模型改绑、重复 ID 和文件优先级。P3563 另跑 `pack_goggles_and_kart_contact_columns` 和 `story_applies_selected_gear_without_overwriting_opponents` |
| 导弹双发与受击 | [rockets](../crates/rules/src/race_items/tests/rockets.rs)、[资源包核对](../crates/race-host/src/item_media/sweep.rs) | 参数缺失和数值边界、独立弹体、单次发奖、护盾消耗、宠物和气球、回滚。设置 `OPENKART_TEST_P872_DATA` 与 `OPENKART_TEST_P3563_DATA` 后运行 `rocket_pair_never_grants_resistance_in_either_pack`，覆盖两套资源的个人赛与组队赛 |
| 投射物与磁铁 | [projectiles](../crates/rules/src/race_items/tests/projectiles.rs) | 飞行、牵引结束、气球减伤、封锁导弹各阶段 |
| 陷阱与地面接触 | [traps](../crates/rules/src/race_items/tests/traps.rs) | 剧情单落点、房间斜坡、首车接触与奖励。P3563 [房间投放回归](../crates/race-host/src/world_session/authority/m4c_tests.rs)的 `room_ground_trap_release` 在确认拾取后再等 32 步（512 ms），从实际施放时刻核对落点、生效、施放者保护及回滚重放 |
| 抵抗与保护 | [defense](../crates/rules/src/race_items/tests/defense.rs)、[protection](../crates/rules/src/race_items/tests/protection.rs) | 宠物与赛车判定顺序、护盾消耗、队友保护、重复施放与过期 |
| 范围效果 | [area_effects](../crates/rules/src/race_items/tests/area_effects.rs) | 云雾、护目镜、符咒、飞碟、EMP 与每辆车的效果刷新 |
| 取得提示与槽位显示 | [inventory](../crates/rules/src/race_items/tests/inventory.rs)、[pickup](../crates/race-host/src/host/hud/item_screens/pickup.rs)、[ui](../crates/race-host/src/host/hud/ui.rs) | 闪烁边界、ID 0、多槽覆盖、奖励、扫描、快照往返与本地车手过滤。桌面测试使用 `--features desktop -- pickup_notice`，覆盖宽屏、高 DPI 和动物氮气选图 |
| 房间按键到车辆反应 | [room_item_taps](../crates/race-host/src/world_session/authority/m4c_tests.rs) | 合成车辆帧和真实 `StepInput` 进入 `world_session::items::advance`。拾取后 496 ms 不能使用，512 ms 时仅拾取者按自身配置加速一次 |
| 赛车获赠时序 | [item_media::sweep](../crates/race-host/src/item_media/sweep.rs) | P3563 的 `magnet_recipient_gets_one_reward_per_attack` 验证磁铁双方 496/512 ms 边界和命中不重复发奖。`automatic_rockets_reward_the_actual_recipient` 验证获赠引导导弹到期后选择目标 |
| 房间双护盾与回滚 | [two_shields_survive_mixed_room_rollback](../crates/race-host/src/world_session/authority/m4c_tests.rs) | P3563 个人赛和组队赛中，首枚水苍蝇拾取后 400 ms 按键不消耗，512 ms 时可发射。两枚均被格挡，恢复检查点后逐步比对道具状态 |
| 道具定义与受击动作 | [definition::tests](../crates/race-host/src/item_tables/definition.rs)、[装配对照](../crates/race-host/src/item_media/sweep.rs)、[联机校验](../crates/race-host/src/item_motion/tests.rs) | 合成表覆盖变体、别名、附着炸弹、路障和区域半径。设置 `OPENKART_TEST_P872_DATA` 和 `OPENKART_TEST_P3563_DATA` 后，`optional_media_preserves_definitions_and_hit_motion` 对照同一组输入在 Grid 和 Story 下的规则摘要，加 `--features desktop` 还会核对 Display 的定义和动作加载边界。P3563 的 `motion_changes_reject_admission_but_scene_ids_do_not` 验证受击动作影响入房校验 |
| 资源与表现 | [item_media::sweep](../crates/race-host/src/item_media/sweep.rs)、[audio](../crates/race-host/src/item_media/audio.rs)、[gear](../crates/race-host/src/item_media/gear.rs) | 从比赛事件到音效去重、装备和模型装配。读取客户端资源的用例按各自的 `ignore` 说明运行 |

下列两条命令不需要客户端资源。第一条覆盖道具核心，第二条检查房间输入、特殊攻击槽和声音去重。

```sh
cargo test --locked -p openkart-rules --lib -- race_items::
cargo test --locked -p openkart-race-host --lib -- \
  room_item_taps attack_rocket_holds story_attack_slot fly_payloads_deduplicate
```

以上测试没有加载整局比赛。改动房间装配、剧情关卡读取或重试流程时，另用真实数据运行[房间拾取与回滚](../crates/race-host/src/world_session/authority/m4c_tests.rs)中的 `m4c_unique_pickup_respawn`、`two_shields_survive_mixed_room_rollback` 和[剧情关卡](../crates/race-host/src/story/items/stage_tests.rs)中的 `p3563_stage_items`。这些用例需要 `OPENKART_TEST_P3563_DATA`，房间用例还需将 `OPENKART_GHOST_DIR` 指向独立的测试存档目录。

## 路线、落点与恢复回归

以下用例使用合成赛道与车辆配置，覆盖路线坐标转换、地雷部分落空、落地加速时长以及不同受击车辆的恢复门槛。

```sh
cargo test --locked -p openkart-rules -p openkart-race-host --lib -- \
  item_route_samples_use_native_coordinates room_mines_drop_only_the_sites_that_miss_the_road \
  scenario_mines_project_three_lateral_points_onto_the_road landing_boost_preserves_duration_and_vehicle_gates \
  hit_recovery_profile_prefers_the_label_over_the_vehicle_fallback hit_recovery_uses_the_receiving_kart_for_each_item_mode \
  mapped_vehicle_grades water_hits_and_special_bombs
cargo test --locked -p openkart-simulation --lib -- landing_accepts_both repeated_recovery_ends water_escape_needs
```

## 区域飞碟回归

在仓库根目录运行以下命令。无需客户端资源的用例覆盖半径边界、多个来源刷新、EMP、服务事件与车辆减速。标为 `ignored` 的资源用例需另备对应客户端数据。

```sh
cargo test --locked -p openkart-rules -p openkart-race-host -p openkart-simulation --lib -- \
  area_ufo synthetic_ufo_cancel_vectors npc_area_deadline
```

核对 [范围向量](../crates/rules/tests/fixtures/classic-item-authority-vectors.json) 的 `ufoRadius`、[房间与剧情共用的规则测试](../crates/rules/src/race_items/tests/area_effects.rs) 和[服务接触测试](../crates/rules/src/story_item_authority/tests/authority_vectors.rs)。半径边界包含在范围内，计算需保留各步单精度舍入。
