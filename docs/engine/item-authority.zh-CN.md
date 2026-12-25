# 道具行为权威清单

从实际比赛入口定位判定和状态写入点。下表记录当前实现，原版还原程度需要单独验证。道具来源和资源检查见[道具赛核对说明](../gameplay/item-mode.zh-CN.md)。

**正式比赛统一采用 P3563 规则。** 房间和剧情共用道具判定，各资源包提供自己的关卡、道具表、装备数值和模型。资源格式和文件名差异在装配层处理。原版考证仍标明来源版本，已知差异留作后续扩展依据。当前没有按版本切换玩法的选项。

**A9.4 已退役 `story_item_authority`。** 正式比赛仍由 [ItemState](../../crates/rules/src/race_items/mod.rs)判定。下文标为“旧”的文件名和服务行为均指退役前的实现，可从[基准提交](../archive/item-retirement-audit.zh-CN.md#找回当时的实现)取回。附魔、拾取转换和金币的旧算法只编入单元测试。

## 一局比赛由谁推进

| 入口 | 创建与推进 | 状态归属 |
| --- | --- | --- |
| 直连个人赛、组队赛 | [configure_grid](../../crates/direct/src/room.rs) → [Authority::enable_items](../../crates/race-host/src/world_session/authority.rs) → [WorldSession](../../crates/race-host/src/world_session.rs) → [items::advance](../../crates/race-host/src/world_session/items.rs) → `tick_on_course` | 房间持有一个 `ItemState`，随比赛检查点保存和恢复 |
| 剧情 AiKart 道具赛 | [Mission::update](../../crates/race-host/src/story.rs) → [StoryItems::step](../../crates/race-host/src/story/items.rs) → `tick` | 剧情持有一个 `ItemState`，重试时重建 |
| 剧情 ItemAttack 系列 | [StoryItems::attack_step](../../crates/race-host/src/story/items.rs) | `AttackSlot` 管弹药和扳机，任务维护靶标、拾取冷却和命中进度，复用飞行状态 |

前两条路径都进入 [ItemState::tick_items](../../crates/rules/src/race_items/mod.rs)。宿主提供车辆、输入、时间和赛道采样，接收动作并驱动车辆。直连端从 [World 快照](../../crates/direct/src/world.rs) 和 [feed](../../crates/race-host/src/session/feed.rs) 读取显示状态。

## 按行为查找实现

下表中未标路径的函数均位于 [rules/src/race_items/mod.rs](../../crates/rules/src/race_items/mod.rs)。

| 行为 | 比赛判定或写入点 | 输入、差异与消费者 |
| --- | --- | --- |
| 道具名称、图标和命中编号 | [Item](../../crates/rules/src/race_items/identity.rs) 统一维护 | 施放、命中、锁槽、扫描和普通 HUD 直接读类型。资源与输出格式见 [A11.5](#a115-道具身份与编号)。 |
| [道具定义与资源](#道具定义与资源) | [definition](../../crates/race-host/src/item_tables/definition.rs) 选择变体、合并阶段并构建 `Definition`，由 [Definition::validate](../../crates/rules/src/race_items/validation.rs) 校验 | 房间、剧情和桌面显示使用同一份状态选择逻辑。模型和音效绑定不能修改规则 |
| [装备](#装备表与比赛参数)、道具池、开局赠送 | [item_tables](../../crates/race-host/src/item_tables.rs) 装配规则，`grant_opening_items` 发放 | 房间在倒计时触发。玩法输入摘要由 [item_digest](../../crates/race-host/src/item_digest.rs) 生成 |
| 抢箱、满槽、刷新 | `tick_items` 选择接触者，更新 `ready` | 距离相同按座位裁决。满槽仍消耗箱子，不抽奖 |
| 抽取与转换 | [Draws::choose](../../crates/rules/src/race_items/draw.rs) → `Bonus::convert` | 房间按排名和距离分档，剧情用关卡列表 |
| 入槽、递补与可用时间 | `Inventory::insert`、`pop`、`front_ready` | 入槽同时写道具和可用时间，递补时两者一起移动。见[库存时序](#库存时序) |
| 瞄准、释放、失手 | `aim_at`、`target`、`tick_items` | [MagnetBody](../../crates/rules/src/magnet.rs) 计算瞄准分数，比赛选择符合条件的对象 |
| [剧情 NPC 施放](#剧情-npc-决策) | [StoryAi::decide](../../crates/rules/src/race_items/story_ai.rs) → `tick_items` | 有对手的普通 AI 道具赛定时直接施放，跳过库存、瞄准和发射奖励。调度和拾取推进同一个 `rng` |
| 导弹双发与抵抗 | [race_items::rocket](../../crates/rules/src/race_items/rocket.rs) 的 `double_launch`、`block` | [双发与抵抗独立判定](#导弹施放与命中)，每一发独立结算 |
| 封锁导弹与路障导弹 | [Item::lockdown、rocket_impact、contact](../../crates/rules/src/race_items/mod.rs) | 104、117 共用倒计时和范围结算，各自保留资源、事件及奖励键。见 A10.4.4 |
| 施放与受击奖励 | `tick_items`、`ItemState::reward` | 发射者和受击者各自读取赛车能力。库存奖励从实际发奖时起等待 500 ms |
| 路线采样 | [race_items::geometry](../../crates/rules/src/race_items/geometry.rs) 的 `route_ahead` | [房间](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)、[桌面剧情](../../crates/race-engine/src/desktop_api.rs)和[无窗口剧情](../../crates/race-engine/src/session_api/race_and_replay.rs)共用前方采样 |
| 地面投放与地雷 | [race_items::geometry](../../crates/rules/src/race_items/geometry.rs) 的 `ground_item_point`、`room_mine_placements`、`mine_placements` | 房间保留落点法线和发射轨迹。[剧情车队](../../crates/rules/src/scenario_ai/mod.rs)的落点查询保留单点与三点投放 |
| 飞行与接触 | `advance_cast`、`contact`、[ItemFlightState](../../crates/rules/src/item_presentation/projectile.rs) | 赛道采样提供落点，比赛推进飞行与碰撞 |
| 区域飞碟 | [area_ufo_outside 与 ItemState::area_ufo_contacts](../../crates/rules/src/race_items/area_ufo.rs) | 共享三维范围判定。正式比赛跟随主目标，每辆受影响的车只刷新一个子效果 |
| 护盾、赛车与宠物抵抗、气球 | `blocked`、`consume_shield`、`rocket_impact` | 防御优先级、随机数消耗和气球冷却会影响后续结果 |
| 命中与物理反应 | `hit`、`apply_hit` 产生动作，[item_motion](../../crates/race-host/src/item_motion.rs) 转为 `ItemReaction` | [剧情 NPC](../../crates/race-host/src/story/items/motion.rs) 接收车队命令 |
| 受击结束和道具解锁 | `Cast::is_anchored_hit`、`ItemState::tick_items` | 房间和剧情各自读取物理反馈，核心在处理输入前统一清理。见[受击生命周期](#受击生命周期) |
| 锁槽与天使例外 | [SlotLocks](../../crates/rules/src/race_items/slot_lock.rs) 登记锁定、处理叠加与解除，`Inventory::blocks_use` 判断本次使用 | 房间和剧情共用。使用与解除见 A11.1.1，锁图层见 A11.1.2，符咒的登记与挣脱见 A11.2.2 |
| 受击恢复与落地加速 | [race_items::recovery](../../crates/rules/src/race_items/recovery.rs) 的 `hit_recovery_profile` 和 `landing_boost` | [装车](../../crates/race-host/src/host/bootstrap.rs)时选定车辆恢复档位。`item_motion` 在 `hit` 阶段取得时长和门槛，[车辆模拟](../../crates/simulation/src/race_driver/recovery.rs)按受击车辆判定并维护落地时间窗口 |
| 槽位显示、事件与快照 | `Inventory::hud`、[ItemState::presentation](../../crates/rules/src/race_items/view.rs)、`ItemEvent` | 普通槽和取得提示按[显示时序](#显示时序)投影。扫描仍读取实际库存 |

## 受击生命周期

A10.2 核对房间和剧情玩家。一次攻击能否命中、车辆是否接受动作、何时可以再次用道具，分别由以下步骤决定。

1. **判定命中。** [规则核心](../../crates/rules/src/race_items/mod.rs)的 `blocked` 检查目标、防护与抵抗。已有受击限制且未被防护或抵抗挡下时，普通后续攻击记为 `Miss`。`apply_hit` 为眩晕和打转设置受击姿态 `impact_anchor` 和道具限制截止步 `hit_until`，`sub` 阶段除外。
2. **执行动作。** [动作转换](../../crates/race-host/src/item_motion.rs)生成 `ItemReaction`。房间与剧情玩家共用[车辆反应](../../crates/simulation/src/race_driver/reactions.rs)。车辆按物理时钟判断结束或水系挣脱。水系必须同时满足按键次数和时间门槛。
3. **接收反馈。** 两个入口都先更新受击结束时间 `end`。比赛时钟与物理时钟可能有倒计时偏移，反馈用当前比赛时间，不能直接填入物理时间。
4. **解除限制。** `tick` 和 `tick_on_course` 都进入 `tick_items`。处理当步输入和新命中前，核心对已命中、有受击姿态且 `end <= now` 的记录清零对应车辆的 `hit_until`。同一 16 ms 步内也按毫秒边界处理。原有按步到期、车辆失活清理仍生效。公共锁槽与范围效果各自推进。符咒的道具使用例外见 A11.2.2。

| 入口 | 反馈范围与保留差异 |
| --- | --- |
| [房间](../../crates/race-host/src/world_session/items.rs) | [车阵](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)逐车提供 `stunned`。没有眩晕时将对应受击的结束时间缩短到最迟当前时刻。车阵不使用单次受击返回的姿态 |
| [剧情玩家](../../crates/race-host/src/story/items/motion.rs) | 仅对本车尚未到期的水系 `hit` 查询 `Observe`。若物理效果已结束，提前结束这一条受击。首次提交 `Hit` 被拒绝时，立即结束该动作并移除其姿态，保留原有按步限制。拒绝与提前挣脱的处理不同 |
| 剧情 NPC | 车队自行执行动作。玩家的 `Observe` 结果不用于 NPC，也不提前结束爆炸源 |

这些是当前实现的回归基准。物理层拒绝后应否改变道具限制仍需原版依据。测试入口见[路线、落点与恢复回归](#路线落点与恢复回归)。

## A11.1.1 道具锁、感染与天使例外

**从成功命中时起算。** [比赛核心](../../crates/rules/src/race_items/mod.rs)在 `apply_hit` 登记，`tick_items` 在当步输入前处理到期。以下为 P3563 的正常时长，来自 `item/*/item.bml`。南瓜水炸弹取 `infectedBomb` 的第二组状态。其他包仍由[装配层](../../crates/race-host/src/item_tables/definition.rs)读各自的时长。

| 来源 | 受击阶段 | 后续阶段 | 登记时长 | P3563 登记 / 解除调用 |
| --- | ---: | ---: | ---: | --- |
| 感染水炸弹（27）、南瓜水炸弹（44） | 2000 ms | PostAffect 5000 ms | 7000 ms | `0xAE0632` / `0xAE0BFF` |
| 定时感染水炸弹（28） | 2000 ms | PostAffect 5000 ms | 7000 ms | `0xB092DD` / `0xB0963F`、`0xB09848` |
| 感染水苍蝇（119） | 1000 ms | AfterBoost 2000 ms | 3000 ms | `0x79638B` / `0x797241` |
| 道具锁（110） | 1000 ms | Postaffect 2000 ms | 3000 ms | `0xA9FD7C` / `0xAA0213` |
| 符咒（137） | 4000 ms | 正常 Postaffect 500 ms，挣脱改走 EscapeAffect 500 ms | 4000 ms（含 Waiting 0 ms） | `0x72BE36` / `0x72C12D` |

**使用判定。** `GoItemSlot` 的两条取用路径（`0xAFDA05`、`0xAFDB2C`）先读锁定标记，再查 `+0x7D` 和首槽编号 11。最后一次登记来自道具锁或符咒时允许使用天使，来自感染类时禁止。每次登记都写这个标记，即使更早的锁保留了更晚的期限。较短的一条结束后，不回退到上一条的标记。使用天使不会清除锁或符咒箭头。其他受击、挣脱动作、库存等待和取消输入仍可阻止使用。

**提前结束和重叠。** [锁槽规则](../../crates/rules/src/race_items/slot_lock.rs)沿用比赛已有的命中记录，检查点一并保存各车的计数、期限和例外标记。

- `0xAFDD50` 把每次登记时长限制在 2000 到 7000 ms，保留最晚的绝对截止时间。各次命中的后续阶段独立结束。受击因水系挣脱提前结束时，从实际结束时间进入完整后续阶段。例子是感染水炸弹在命中后 1008 ms 挣脱，单独命中时在 6008 ms 解锁。剧情玩家首次提交动作被拒绝、姿态被移除时，沿用 A10.2 的完整锁定时长，不视为挣脱。提前进入依据见 `0xADFE9E`、`0xB08A10`、`0x795566`，阶段时间更新见 `0xAB93CA`。
- 道具锁按接收者另行计数（`0xA9FC64`、`0xAA012A`）。多次重叠时，每次登记，最后一次才通知公共锁解除。核心用 `live` 记录未结束的命中，用 `grouped` 记录合并通知后公共计数仍非零的情况。已经解锁的尾部事件仍会结清，不会单独解除新锁。
- 公共解除路径（`0xAFDDE2` 至 `0xAFDE62`）在计数归零或当前时间与登记截止时间的绝对差**小于 50 ms** 时解锁。否则等待后续解除通知，或在严格超过最长截止时间后兜底解除（`0xAFE6B0`）。分界使用毫秒，避免每阶段分别向上取整。

**显示边界。** `0xAE012C` 等路径的减 2000 ms 触发 `0xF8B6F0` 显示状态切换，闪烁处理见 `0xF89788`。旧 `PostLockWindows` 的减法不能用作库存使用期限。HUD 的独立显示时序见 A11.1.2。

**验证。** [规则用例](../../crates/rules/src/race_items/tests/slot_lock.rs)覆盖房间和剧情入口、五种正常命中、按键与递补、重叠顺序、49/50 ms 边界、提前挣脱、重复道具锁、兜底解除和状态重放。原版依据为与本地 P3563 客户端源哈希一致的静态快照，未做原版实机逐帧比对。

## A11.1.2 锁槽图层与解除闪烁

**权威入口。** [库存投影](../../crates/rules/src/race_items/view.rs)读取正式核心的锁定状态、当前道具和已命中的阶段，按比赛时间生成每车的 `ItemView.slot_locks`。库存只额外记住最后命中的贴图类型和淡入起点。闪烁没有自己的解锁计数器。房间和剧情共用 [ItemScreens](../../crates/race-host/src/host/hud/item_screens.rs) 选择本车快照，观战、重置和完赛时清除。跳帧无需补播。扫描器和拾取提示不叠锁。

| P3563 本车来源 | `item/slot/` 图集 | 开始解除闪烁 | 天使所在槽 |
| --- | --- | --- | --- |
| 道具锁 110 | `freeze_slot.png` | 受击结束时进入 2000 ms 后续阶段（`0xAA003A`） | 不盖锁 |
| 感染水炸弹 27、定时感染水炸弹 28、感染水苍蝇 119 | `freeze_slot.png` | 后续阶段最后 2000 ms（`0xAE012C`、`0xB08BF2`、`0x795A4D`） | 盖锁 |
| 南瓜水炸弹 44 | `pumpkin_slot.png` | 同感染水炸弹 | 盖锁 |
| 符咒 137 | `talisman_slot.png` | 退出受击阶段时（`0x72D60C`），正常收尾或挣脱均闪一轮 | 不盖锁 |

**贴图与时序。** P3563 的 `0xF88A81`、`0xF88AED`、`0xF88B59` 装载三张图，`0xF8B6F0` 按内部类型 5 选南瓜、10 选符咒（`0x72B604`），其余选冰冻。[HUD 文档](../../crates/race-hud/src/document.rs)按 `0xF8A956`、`0xF8AA02` 裁切 256×128 图集，主槽取 (72,0) 至 (164,92)，备用槽取 (0,0) 至 (72,72)。[绘制](../../crates/race-hud/src/orchestrator.rs)按槽框定位，空槽也能盖锁，换位时不跟随道具移动。锁下保留普通图标，闪灭时不切到禁用面。

- 登记后 500 ms 淡入（`0xF8951A`）。重叠时沿用最后登记的图层，最后一次显示解除才开始闪烁（`0xF8B928`）。从实际后续阶段取时间，挣脱后随之提前。每 500 ms 先隐藏 250 ms，再显示 250 ms，普通锁共四轮，符咒一轮（`0xF89788`、`0xF897D4`）。
- 每槽按当前道具检查天使（`0xF8B90A`、`0xF89905`、`0xF8B97B`）。道具锁、感染和符咒共用 `SlotLocks::blocks`。符咒的本车显示例外见 `0x72BE6A`。实际可用性仍由 `Inventory::blocks_use` 及库存等待等条件决定。

**验证范围。** [规则回归](../../crates/rules/src/race_items/tests/slot_lock.rs)覆盖正常命中、叠加、挣脱、天使递补和快照往返。[符咒回归](../../crates/rules/src/race_items/tests/area_effects.rs)覆盖超时和挣脱。[桌面资源测试](../../crates/race-host/src/host/hud/ui.rs)核对 P3563 图集、绑定与裁切。依据为本地原版静态快照和资源，未做原版实机逐帧比对。

## A11.2.2 符咒与公共锁

[房间](../../crates/race-host/src/world_session/items.rs)和[剧情](../../crates/race-host/src/story/items.rs)都把方向键交给 [Talisman](../../crates/rules/src/race_items/talisman.rs)。它处理五个箭头和按键反馈。[SlotLocks](../../crates/rules/src/race_items/slot_lock.rs)统一处理库存锁定、天使例外和解除，已删除独立的 `talisman_until`。

| 时点 | P3563 本车路径 | 正式核心 |
| --- | --- | --- |
| 成功命中 | `0x72BDE5` 至 `0x72BE36` 相加状态 1、2，并传入天使例外 | [装配层](../../crates/race-host/src/item_tables/definition.rs)读取 Affect 和 Waiting。合计 4000 ms 用于比较重叠锁期限，单独命中时仍需等待解除通知。 |
| 正常超时 | 受击结束转状态 4（`0x72D6B6`），退出时调用 `0x72D6CC` | 命中后 4000 ms 撤下箭头，进入 500 ms 后续阶段。单独命中时在 4500 ms 解锁，允许当步输入。 |
| 完成挣脱 | `0x72C220` 转状态 3，进入时即调用 `0x72CA87` | 最后一个箭头反馈完成时通知公共锁解除并开始闪烁。保留 500 ms 驾驶挣脱动作，这段时间仍限制使用。结束后不再追加后续阶段，也不重复解除。 |
| 重复与叠加 | `0x72C549` 检查车辆挂载的符咒，`0x72C03E` 在接收计数归零时才发送公共解除 | 已有箭头时拦截重复命中。旧符咒进入后续阶段后可接受新符咒。符咒和道具锁分别计数，感染类逐次解除。 |

**天使与驾驶。** 原版首槽检查通过后，比赛分派从 `0xC15404` 进入编号 11 分支（`0xC162E2`）。核心允许在符咒答题时使用已就绪的天使，同时保留车辆受击和箭头进度。其他道具仍被锁。混合命中按最后登记的例外标记处理。

**回归。** [锁槽测试](../../crates/rules/src/race_items/tests/slot_lock.rs)覆盖两个入口、重复命中、感染与符咒两种顺序、道具锁先解除后的等待期限以及重放。[符咒测试](../../crates/rules/src/race_items/tests/area_effects.rs)检查正常超时、挣脱动作与 HUD 闪烁。[实包测试](../../crates/race-host/src/item_tables/definition.rs)核对 P3563 的状态顺序和时长。依据为原版静态快照和资源，未实机逐帧验证按键时序。

## 库存时序

房间和剧情的玩家库存共用 [Inventory](../../crates/rules/src/race_items/mod.rs)。`next_slot` 检查容量，`insert` 写入道具和绝对比赛时间 `usable_at`，0 表示无等待。检查点保存这些时间，恢复时不重新计时。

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

P872 普通库存的原版指令分析显示，已核对的获赠和拾取共用入槽路径，默认等待 500 ms，达到期限时允许选择和移除。旧服务的 fill_slot（旧 `modern.rs`） 曾与正式核心共用此期限。P3563 资源测试能验证赛车奖励配置与当前比赛结果，尚无同等的原版计时证据。沿用这条期限及以下同一步结算顺序是 OpenKart 的规则选择。

1. 先处理碰箱和各车输入。已进入瞄准的道具可以独立释放。开局道具、剧情普通拾取、剧情 NPC 直接施放和独立弹药槽沿用各自规则。
2. 普通磁铁和超级磁铁锁定目标发射后，在所有车手处理完输入、推进弹道之前结算双方获赠。同一步用旧道具腾出的槽位可以收奖。多次发射按发射者座位升序处理，同一次先发射者后接收者。结算时满槽则丢弃，命中时不补发、不重复抽取。
3. 其他库存奖励仍在原触发点发放。例如香蕉接触时获赠从接触时计时。金币等非库存奖励不走入槽流程。

磁铁获赠概率改在本步输入结束后抽取，多车同时使用道具时可能改变随机数分配。这次变化从道具规则版本 39 起生效。

## 显示时序

[Inventory::hud](../../crates/rules/src/race_items/mod.rs) 使用比赛时钟一次算出普通槽、禁用标记和取得提示。[ItemView](../../crates/rules/src/race_items/view.rs) 的 `slots` 和 `pickups` 保存本次快照的显示结果。[房间](../../crates/race-host/src/session/feed.rs)和[剧情](../../crates/race-host/src/story/items.rs)共用投影。漏帧、回滚或重连时直接采用新快照，无需从碰箱音效、事件或本地收包时间推算。

| 入槽后的时间 | 使用时间条件 | 普通槽图标 | 取得提示 |
| --- | --- | --- | --- |
| 0 至 499 ms | 等待 | 隐藏 | 剩余毫秒数对 300 取余，小于 200 时显示。刚入槽时隐藏 |
| 恰好 500 ms | 放行 | 隐藏 | 仍显示，若已使用则随道具移除 |
| 超过 500 ms | 放行 | 显示 | 消失 |

上表适用于有 500 ms 期限的拾取和获赠。零期限的开局道具和剧情普通拾取直接显示槽图标。每个槽独立判断，最后一个仍在等待显示的槽决定唯一提示，包括闪烁的隐藏阶段。满槽碰箱不产生新提示，扫描、库存容量和输入判定不读显示结果。

[桌面取得提示](../../crates/race-host/src/host/hud/item_screens/pickup.rs) 仅显示本地车手的图标，观战、结束和重置时清除。按 800 × 600 画布在水平中心、距顶 200 处绘制 64 × 64 图标，跟随 HUD 缩放。复用[已上传的贴图](../../crates/race-host/src/host/hud/ui.rs) `itemd`，动物氮气只用本车的 `animald`，缺图时省略提示。普通槽的动物氮气回退规则不变。

时间边界、闪烁、覆盖顺序、贴图和位置参考 P872 普通库存与屏幕面板的原版指令分析。P3563 客户端资源用于核对素材，尚未用原版客户端逐帧核对显示时序。

## A11.5 道具身份与编号

[身份表](../../crates/rules/src/race_items/identity.rs)统一声明 72 种比赛道具的类型、资源名和槽位图标。新增可用道具时在此登记，并在 [impact](../../crates/rules/src/race_items/mod.rs) 明确命中效果。登记本身不会把道具加入抽取池。

- **比赛内部**使用 `Item`。施放记录 `Cast.item` 是本次施放的道具类型。苍蝇触发装备转换时，记录改为新定时炸弹的类型。防御、命中和后续动作均读取该记录。房间和剧情共用 `phase_impact`。
- **显示和命中**分别用 `slot_id()` 和 `hit_id()`。`waterbombFly` 的槽位与载体编号是 120，爆炸命中和挣脱使用 121。两种可乐导弹共用图标 30，无法用图标编号反推出道具。
- **资源与输出**保留名称。`Item::parse` 识别可用道具，`slot_icon` 还可读取 11 个额外贴图名，如 `drmad` 和 `goldRocketForBoss`，未知名称返回 −1。施放记录仍序列化为原来的 `name` 字段，其他直接序列化的枚举保持原顺序和拼写。

[身份测试](../../crates/rules/src/race_items/identity.rs)覆盖名称往返、额外贴图、共用图标和载荷编号。[剧情施放测试](../../crates/rules/src/race_items/tests/story_npc.rs)核对输出字段，[资源测试](../../crates/race-host/src/item_media/icons.rs)检查拾取、转换和奖励所需的两套槽位图标。

## 道具定义与资源

[RaceItems::load_gear](../../crates/race-host/src/item_media.rs) 根据道具池、赛车转换、开局赠送和奖励确定需要的道具。[剧情](../../crates/race-host/src/story/items.rs)可另行加载 NPC 指定道具。两者都调用 `RaceItems::load_items`，跳过已加载的定义和由车辆推进系统处理的两种氮气。

1. [definition::Profile](../../crates/race-host/src/item_tables/definition.rs) 按原始状态名分别计数，选中当前变体对应的行，保留文件顺序。选完才合并别名，例如 `Affect` 和 `StateAffect` 都映射为命中。
2. `definition::parse` 读取时间、半径和水苍蝇发射参数，调用规则核心校验。`waterbombFly` 的飞行时间取自本体，倒计时取自 `timeFlyBomb` 的 `Use`。封锁导弹和路障导弹分别使用 `lockdownRocket` 的第一、第二组状态，见 A10.4.4。
3. [item_motion](../../crates/race-host/src/item_motion.rs) 读取受击控制器 `firedkart` 和 `AfterBoost`。控制器存放在模型文件中，会改变车辆运动，其内容和节点编号进入[房间摘要](../../crates/race-host/src/item_digest.rs)。`waterbombFly` 使用附着炸弹的受击动作，两种封锁型导弹从各自选中的状态组加载主目标与气球减伤动作。
4. [visuals](../../crates/race-host/src/item_media/visuals.rs) 绑定模型和屏幕特效，[audio](../../crates/race-host/src/item_media/audio.rs) 绑定音效及收听对象。音效还会读取瞄准、预警等专用状态，沿用可乐导弹的数字音效键。

| 装配用途 | 解析并校验道具定义 | 读取受击动作 | 绑定表现资源 |
| --- | --- | --- | --- |
| 房间模拟 `Grid` | 是 | 是 | 否 |
| 剧情 `Story` | 是 | 是 | 是 |
| 桌面显示 `Display` | 是 | 否 | 是 |

## 装备表与比赛参数

[房间](../../crates/race-host/src/item_media.rs)和[剧情](../../crates/race-host/src/story/items.rs)都调用 [ItemTables::load](../../crates/race-host/src/item_tables.rs)。它先读转换和奖励表，再按基础表、地区表的顺序装配装备，最后处理赛道差异和房间开局赠送。正式比赛直接使用这些结果。

| 查什么 | 负责实现 | 保留的差异 |
| --- | --- | --- |
| 装备文件 | [Client::race_equipment_table](../../crates/race-host/src/assets.rs) 复用解析缓存和训练车过滤 | 比赛先查 `etc_` 再查 `etc`，每处依次查 KML、XML、BML，取首个匹配。[资源目录](../../crates/race-host/src/discovery.rs)会收集多张地区表，同目录下先读 XML |
| 玩家选装 | [equipment_row](../../crates/race-host/src/host/race_equipment.rs) 查车和车牌，[resolve_rows](../../crates/race-host/src/host/cosmetics.rs) 查角色和佩饰 | [ItemRow::attr](../../crates/resources/src/equipment/catalog.rs) 在地区表将同一 ID 改绑到其他模型时禁止继承旧属性。查车和车牌时，单张表内重复的同类 ID 会报错 |
| 赛车和剧情对手 | [merge_equipment](../../crates/race-host/src/item_tables/gear.rs) 每张表遍历一次，按类别和 ID 逐字段覆盖 | 赛车概率缺失时继承，非法值清除，显式 0 保留。逗号分隔的概率读取首值。冰雪赛道取普通香蕉和冰雪香蕉的较大值，仍只抽一次 |
| 角色与护目镜 | 同一文件的 `character_fields` 和 `lens` 供玩家与剧情对手共用 | 玩家选装的角色概率非法时报错，剧情对手沿用已有值。护目镜透明度和持续时间分别解析。玩家装备只写入分配给该玩家的席位 |

这些边界描述当前比赛行为。批量装配按 ID 合并，玩家选装还需核对模型身份。两条路径的错误处理不能互换。

### A8.6 旧服务的装备、附魔与防御

房间和剧情 AI 赛使用 [ItemState](../../crates/rules/src/race_items/mod.rs)。旧服务从 StoryRules（旧 `configuration.rs`） 和逐车 Equipment（旧 `equipment_rules.rs`） 读取独立配置，由调用方逐次提供随机数。下表按 P3563 正式比赛定位行为。两边即使结果相同，也要单独核对下一次抽取的位置。

| 行为 | 正式核心已覆盖 | 旧服务退役时保留的依据 |
| --- | --- | --- |
| 道具箱、赛车转换 | [Draws::choose](../../crates/rules/src/race_items/draw.rs) 区分领跑者和三个距离档，拾取时抽出道具及转换概率值，`Bonus::convert` 查已装配的表 | 旧 `CubeProfile` 有三个权重档。选中基础道具后的[拾取转换](#a922-拾取转换)已独立，消箱、入槽与发奖时机见旧事件用例 |
| 发射、受击奖励 | [gains](../../crates/race-host/src/item_tables.rs) 合并地区和模式覆盖，零概率移除条目。`ItemState::reward` 负责判定、入槽和期限，见[库存时序](#库存时序) | 旧发射奖励分别检查赛车和附魔，两者可同时触发。受击奖励先查赛车，未获赠才检查附魔。赛车抽中后即使槽满也不补抽 |
| 导弹、防护和佩饰 | [导弹规则](#导弹施放与命中)按 P3563 分开检查双发与抵抗。`blocked`、`rocket_impact` 和 `hit` 处理盾、宠物、气球、头饰及水天使 | 保留旧防护的玩家与事件编号、重复登记、到期边界和单次消耗。恶魔在防护前检查装备，后续跳过重复检查。[气球金额](#a923-金币奖励)和[附魔水系挣脱](#a921-道具附魔)已独立 |
| 地雷、力场与金币 | [陷阱测试](../../crates/rules/src/race_items/tests/traps.rs)覆盖普通地雷与蛋类、角色奖励、独立抵抗抽取、已有护盾时的奖励 | [金币奖励](#a923-金币奖励)已保留角色与奖励卡共用抽值、地图力场例外和道具箱叠加条件。旧服务在未获奖时还会处理普通抵抗 |

**附魔算法已独立。** [A9.2.1 道具附魔](#a921-道具附魔)记录 P3563 资源、逐车输入和测试边界。历史记录保留效果触发时机、响应阶段与发奖顺序。

**已退役的重复路径。** 地图接触（旧 `modern.rs`）和飞行命中（旧 `modern/flight.rs`）共用 mitigation 和 fired_gift（旧 `rules.rs`）。当时各入口分别决定何时消耗护盾、向谁发奖和发布什么事件。测试改用服务的装备解析及附魔防御判定，删除单独编码附魔和仅供测试的水系挣脱判定。以上依据来自代码、资源和合成用例，未据此为 P3563 增加新能力。

### A8.7 护盾、持续接触与命中结算

正式比赛沿用 P3563 统一规则。[ItemState::resolve_hit](../../crates/rules/src/race_items/mod.rs) 负责普通直击、延迟雷击、超级磁铁和范围接触的共同步骤，先检查防御，未被挡下才结算命中。警笛成功命中后等打转恢复再响应，赛车抵抗则按本次施放去重。导弹的气球判定、雪人缩小和封锁发射者的 EMP 反馈仍由各自入口决定。

退役前，旧剧情服务只在 State::protections（旧 `rules.rs`） 登记防护实例。命中仍按登记顺序消耗。快照和统计改为按车汇总尚未到期的实例，`shields` 对应 10、18，`angels` 对应 11，同组取最晚到期时间。消耗一层后仍显示剩余层，到期当刻即移除，即使没有新命中也不会留下过期记录。见叠盾回归（旧 `tests.rs`）的 `protection_summary_follows_live_instances_after_hits_and_expiry`。

[正式接触测试](../../crates/rules/src/race_items/tests/area_effects.rs)与旧服务事件测试（旧 `tests/authority_vectors.rs`）曾共用 14 条合成输入。下表记录两边的预期，不能据此推断原版之间存在版本差异。

| 场景 | 正式比赛 | 保留的旧服务依据 |
| --- | --- | --- |
| 定时炸弹、水地雷 | 定时炸弹引爆时固定位置，水地雷区分触发和爆炸半径。爆炸持续期间可命中晚到车辆，同车只计一次，到期当刻不再命中 | 4 条定时炸弹和 1 条水地雷对照逐步命中对象与存续数量，旧事件编号和回调仍由服务验证 |
| 路线炸弹 | 7 条用例覆盖半径边界和持续时间。`route-bomb-consumes-the-first-blast` 中 1050 ms 命中对手，1100 ms 仍能命中后来进入的施放者 | 首批命中后结束，1100 ms 已无爆炸 |
| 区域飞碟 | 2 条用例覆盖进出与到期。每个有效步续期，只在新建子效果时报告命中。首次接触后 99 ms 即可将截止时间从 2000 延到 2099 ms | 刷新间隔 100 ms，续期时再次报告命中。两边都允许子效果在区域消失后持续到自身到期 |

旧服务中 19、22、29 的 4 条滚动弹体用例已归档，正式核心暂无对应弹道。旧服务的地图来源、脚本事件和逐次回调仍需单独验证。

### A8.8 投射物、陷阱与地图接触

按道具的来源选择入口。各资源包继续共用 P3563 正式比赛规则。

| 来源 | 判定位置 | 保留边界 |
| --- | --- | --- |
| 正式比赛的投射物 | [ItemState::advance_cast 和 contact](../../crates/rules/src/race_items/mod.rs)推进阶段并决定接触对象。见[投射物测试](../../crates/rules/src/race_items/tests/projectiles.rs) | 旧服务的滚动弹体保留起终点姿态、逐车去重、事件编号和回调期间可见的状态。正式比赛没有对应弹道 |
| 房间内投放的地雷 | [房间赛道查询](../../crates/race-engine/src/race/lifecycle/orchestrator/grid.rs)调用 [room_mine_placements](../../crates/rules/src/race_items/geometry.rs)确定落点，`ItemState::contact` 判定命中 | 普通雷和鸭子雷按车辆顺序只命中首辆符合条件的车。房间内布设完成后允许施放者触发，剧情单落点仍排除施放者。水地雷另有触发和爆炸两个范围 |
| 赛道自带道具 | [地图模拟](../../crates/simulation/src/race_driver/maps.rs)读取场景姿态、判定重叠和推进阶段。启用外部判定时由[驱动](../../crates/simulation/src/race_driver/interactions.rs)按接触编号接收一次回执 | 力场只量水平距离，隐藏地雷另检验放置轴。旧服务的 `map-contact` 按三维距离、地图序号和独立冷却处理。半径 8、水平距离 8、高差 1 时，地图力场接触，旧服务拒绝且不耗盾 |
| 旧课程和脚本请求 | 请求入口（旧 `modern.rs`）校验落点，独立保留课程脚本（旧 `modern/scenario.rs`）的队伍限制与指定目标 | 编号 17、45 提交 3 个落点，37 提交 2 个，46 提交 1 个，距离上限依次为 162、104、101。非法落点整批拒绝且不扣槽。空落点表示投放落空，地雷跳过该点，油迹仍在施放者处报告失败 |

**旧服务的事件顺序。** 投射物队列（旧 `modern/flight.rs`）按顺序取出当前投射物，等受击奖励结算完再移回存续队列。发奖不再复制整份目标名单。地图、警笛和飞行命中共用 `received_gift`，先发布接触事件，再抽取本地奖励。主动防护挡下时跳过受击奖励，被动抵抗仍可获赠。旧服务拾取和获赠统一由 `fill_slot` 写入，与正式核心共用 `ITEM_DELAY_MS` 的 500 ms 值。正式剧情拾取例外见[库存时序](#库存时序)。

退役前已修正一次旧地图布局解析。最早的校验允许 `25.0`，随后按整数再次解析会失败。修正后 `25` 和 `25.0` 均可读取，带非零小数部分的编号仍拒绝。见旧服务测试（旧 `tests.rs`）中的 `map_layout_decodes_integral_ids_and_checks_full_distance_before_defense`。

### A9.2.1 道具附魔

[附魔规则](../../crates/rules/src/race_items/enchant.rs)独立负责护盾、水系挣脱、拾取转换、受击获赠、发射获赠、金币和双导弹。此前只有旧服务传入逐车附魔。房间与剧情 AI 赛均未启用这七类附魔，已有赛车、宠物和配饰效果照常生效。

- **输入与顺序**　服务配置（旧 `configuration.rs`）提供 `enchant.groups` 数值效果表和模式条件，逐车装备（旧 `equipment_rules.rs`）提供 `enchantAbilities`。保留前 3 个合法的 `groupId`（101–120）和 `tier`（1–3）组合，允许重复。按槽位和表内顺序检查，缺级、模式不符或来源道具不符时跳过。合格效果即使概率为 0 或 100 也抽一次 0–99，小于概率才成功，首次成功即停。双导弹只检查对应等级是否有该效果。
- **调用方的职责**　旧服务开启 `itemGame`，驾照或 AI 队伍特殊模式另开 `aiGame`，关闭首领模式。由事件处理（旧 `modern.rs`）决定拾取与发射顺序，受击处理（旧 `rules.rs`）将防御结果映射到响应阶段。正式[普通导弹](../../crates/rules/src/race_items/rocket.rs)只检查 `useTwoRocket` 是否存在，显式零值也算存在，不抽随机数。

**P3563 国服资源核对**　`zeta_/cn/enchant/enchant.xml` 的 101–120 组共 44 个等级，含上述七类效果。104、109、110、112、113、115、116、117 组只有第 1 级，其余各 3 级。`enchantProb.xml` 和 `desc.xml` 均引用这 20 组。106 限 `BossGame`，114、118 分别标记 `withoutBossFlag`、`withoutBoss`，119、120 限 `aiGame`。103 组效果给出概率，旧算法的金币金额仍按等级乘 10，未据此认定原版结算金额。

**正式比赛缺少的输入**　[车辆调校](../../crates/race-host/src/host/tuning.rs)仅提供第 1–9 组。[车辆默认值和玩家选择](../../crates/race-host/src/host/race_equipment.rs)经[比赛装配](../../crates/race-host/src/host/bootstrap.rs)进入[物理能力计算](../../crates/resources/src/parameters/race_equipment.rs)，按编号除以 100 取组、余数取等级，限 1–9 组、1–3 级。基础和地区车辆表的非零 `defaultEnchant` 均在此范围内。编号 `101` 代表第 1 组第 1 级，与道具附魔第 101 组无关。[调校目录](../../crates/resources/src/parameters/enchant.rs)的 `group_tiers` 读取物理增量。正式道具装配还需要核实逐车实际装备的组与等级，并把资源里的道具名及效果转成规则输入，不能给全体车辆默认启用。

**回归**　[19 条合成用例](../../crates/rules/src/race_items/enchant/tests.rs)验证旧算法与每一步随机数请求。合成表中 109、117 的第 3 级在实包中不存在，不能照搬。[实包测试](../../crates/race-host/src/host/race_equipment.rs)独立核对组别、等级、效果种类和车辆默认值。设置 `OPENKART_TEST_P3563_DATA` 指向国服 Data 目录后运行。

```sh
cargo test --locked -p openkart-rules --lib -- race_items::enchant
cargo test --locked -p openkart-race-host --lib -- --ignored p3563_item_enchant_groups_are_separate_from_kart_defaults
```

### A9.2.2 拾取转换

**正式比赛**　[宿主](../../crates/race-host/src/item_tables.rs)先读 `item/slot/transformByKart.bml`，再读地区覆盖表。普通转换接受缺省、空或 `no_flag` 的 `gitType`，概率为零时移除该赛车和来源道具的转换。[Draws::choose](../../crates/rules/src/race_items/draw.rs) 在有空槽时抽道具索引和一个 0–99 的转换值，即使没有匹配的赛车转换也会抽第二次。[Bonus::convert](../../crates/rules/src/race_items/mod.rs)只根据这个值转换一次。房间和剧情 AI 赛沿用此路径。

**旧服务提供的数值表**　[Acquisition::resolve](../../crates/rules/src/race_items/acquisition.rs) 接受已选中的道具、赛车、主题、等级、固定标志与附魔输入。每一步都读取上一步的结果。只有旧服务使用这套顺序。

1. 普通云（0）先查 `cloudTransforms.themes` 的主题和等级。没有规则或抽取失败才试赛车云。
2. 按当前道具查 `transforms.themes`。只有缺行才查 `transforms.levels`，主题行未命中也不会补抽等级行。
3. 当前道具是加速器（6）时按 `animalBoosters` 检查赛车，命中改成动物加速器（31）。再按当前道具和赛车检查 `transforms.karts`。
4. 固定道具跳过前三步。两种来源最后都检查一次[拾取附魔](#a921-道具附魔)。普通转换缺少概率或概率非正时不抽，正概率每次抽 0–99，严格小于概率才成功。附魔沿用自己的抽取规则。

collect_step（旧 `modern.rs`） 曾负责选取基础道具，转换完成后写库存、消箱，再抽金币和发布事件。两种路径的表结构和抽取次数不同，直接把旧转换串到正式拾取会改变后续随机结果。旧算法与合成输入只用于保留已实现的行为，未据此推断 P3563 会执行全部步骤。

[核心测试](../../crates/rules/src/race_items/acquisition/tests.rs) 独测 17 条 `acquire`，另从 4 条 `cubeCollect` 用例取已选中的基础道具和转换抽值，排除选取与金币抽值。服务事件测试（旧 `tests/authority_vectors.rs`） 曾按完整抽取顺序核对库存与事件。[正式拾取测试](../../crates/rules/src/race_items/tests/inventory.rs)检查房间与剧情在无转换、概率边界和成功转换时的最终道具与随机数状态。另用 [P3563 实包拾取](../../crates/race-host/src/item_media/sweep.rs) 验证。

```sh
cargo test --locked -p openkart-rules --lib -- race_items::acquisition pickup_always_draws
cargo test --locked -p openkart-race-host --lib -- --ignored unrestricted_conversions_reach_grid_pickups pack_reward_sources_keep_normal_grid_pickups
```

### A9.2.3 金币奖励

**正式比赛**　房间和剧情 AI 赛仍由 [ItemState](../../crates/rules/src/race_items/mod.rs) 判定奖励。`awards` 记录次数，[飞碟提示](../../crates/race-host/src/item_media/visuals.rs)的 10 是显示值。普通飞碟分别抽取角色奖励和头饰效果，两者可以同时生效。区域飞碟只为主目标抽角色奖励。正式比赛未接入下面的旧金额表，也未新增账户结算。

**旧服务的数值规则**　[金币规则](../../crates/rules/src/race_items/coins.rs)读取 `coins.character`、`coins.amounts` 和赛车能力中的奖励字段。角色概率与已装备的奖励卡共用一次 0–99 抽值，小于任一概率就发一次。两者均非正时不抽。调用方提供随机数并处理事件。

| 入口 | 金币规则 | 旧服务曾处理 |
| --- | --- | --- |
| 地雷（17）与力场（25） | 先判定赛车 `eatMine` 或 `eatForceZone`，成功后才判角色。地图放置的力场跳过金币，地图地雷照常检查 | mitigation（旧 `rules.rs`） 仅在金额大于零时直接返回吃道具响应，否则接着判普通抵抗 |
| 普通和区域飞碟（3、26） | 头饰成功时跳过角色抽取。否则按飞碟概率和金额计算 | 飞行结算（旧 `modern/flight.rs`） 先处理佩饰，再按命中顺序为每辆车记录正金额 |
| 道具箱 | 赛车 `lucciItemCube` 为正才抽。之后独立检查[附魔金币](#a921-道具附魔)，两笔可叠加 | collect_step（旧 `modern.rs`） 先写库存、消箱，再进入奖励阶段 |
| 气球 | 效果 0–4 分别给 5、随机 0–5、随机 1–5、10、88。效果 1 防御失败仍破裂，零金币与未破裂分开表示 | 佩饰成功判定、冷却与事件字段 |

[核心用例](../../crates/rules/src/race_items/coins/tests.rs)独立验证抽取次数、每次上限和金额。5 条陷阱用例排除后续抵抗抽值，3 条飞碟用例从头饰结果开始。完整防御与事件顺序留在基准提交中。正式路径另有[陷阱](../../crates/rules/src/race_items/tests/traps.rs)、[飞碟](../../crates/rules/src/race_items/tests/area_effects.rs)与 [P3563 实包](../../crates/race-host/src/item_media/sweep.rs)回归。

```sh
cargo test --locked -p openkart-rules --lib -- race_items::coins
cargo test --locked -p openkart-race-host --lib -- --ignored pack_balloon_and_mode_rewards converted_force_zone_respects_protection_and_character_bonus area_ufo_can_be_loaded_without_adding_a_normal_pickup ufo_headband_shortens_drag_then_plays_once
```

## 导弹施放与命中

[导弹规则](../../crates/rules/src/race_items/rocket.rs) 负责双发条件、抵抗来源与抽取顺序。`tick_items` 负责扣槽、创建弹道和发奖。`blocked` 处理已登记的防护和受击结果，`rocket_impact` 仅在未被挡下后处理气球与封锁倒计时。

### 原版依据与项目选择

- P872 个人赛和组队赛的普通导弹创建逻辑检查参数 21 是否缺失。普通导弹只消耗一个道具，参数存在时创建两枚独立弹体。受击方的同一参数还参与赛车抵抗。金导弹没有普通导弹的宠物与气球判定。
- 实测国服资源表中，P872 有 2 辆车配置 `useTwoRocket`，P3563 有 23 辆，值均为 100。P3563 另有 2 辆车配置 `useTwoGoldRocket`，并有独立的赛车 `rocket` 列。608 号车同时配置了双发和 `rocket=0,80`，沿用现有解析器读取首值 0。两种能力需分别判断。
- 普通导弹在两套表中都按有效参数是否存在判定双发，不额外抽取概率。缺失或 -1 表示无能力，0、30 和 100 均触发双发。0 和 30 是合成测试边界。金导弹继续单独按 `useTwoGoldRocket` 的概率判定。P3563 的装备表能确认字段，尚未独立验证原版可执行程序的抽取顺序。
- 双发只结算一次发射奖励，两发沿用现有的 150 ms 间隔，有各自的事件、目标接触和防护判定。剧情 NPC 的直接施放仍跳过玩家赛车加成。其他道具原有的施放抽取保持不变。

### 正式比赛的抵抗顺序

[道具规则版本](../../crates/race-host/src/match_rules.rs)升至 41。移除了导弹、警灯的全表开关和水苍蝇的版本标志。[房间规则摘要](../../crates/race-host/src/item_digest.rs)保留实际装备、计时、动作等输入。旧规则的随机数序列可能不同，联机各端需同步更新。

| 行为 | 判定与抽取顺序 |
| --- | --- |
| 普通、可乐和世界杯可乐导弹 | 先查有效目标的宠物，再查受击赛车的 `rocket`。宠物成功时跳过赛车。赛车行存在但该列缺失时仍抽一次，视为未抵抗。主动防护优先决定格挡与消耗，不取消以上抽取 |
| 双发与奖励 | `useTwoRocket` 只决定普通导弹双发。只有双发属性的车不会因此抵抗导弹。制导、随机和可乐导弹可复用普通导弹的受击奖励键，奖励键不决定防御。已被挡下的弹体不消耗气球 |
| 警灯 | 已有防护、`DeathMatchTeam` 模式或赛车编号为零时跳过赛车抵抗。其余接触抽一次，按受击赛车的 `siren` 判定。缺列不抵抗，其他车的配置不改变抽取次数 |
| 水苍蝇 | 普通水苍蝇按 P3563 抬高起飞。其他飞行变体保留各自起点，400 ms 后进入共用接近轨迹，命中时间仍由道具定义决定 |

**历史差异。** P872 原版的共享参数行为见上节。旧课程服务（旧 `rules.rs`）保留旧输入和回调语义，当时先检查赛车双发参数再查宠物。房间和剧情比赛不调用该服务。使用旧资源包也不会启用这条路径。

## 剧情 NPC 决策

### 关卡配置与装配

A8.5.1 按国服资源的 `scenario.bml`、`scenarioSteps.bml` 和 `aiKart.bml` 逐级核对类型 34、35 中 `gameType=item` 的关卡。下表的 130 个关卡均通过 [RacePack::story_mission](../../crates/race-host/src/story.rs) 加载。末列仅统计非零等级中显式设置 `isAiItemFree=false` 的关卡。

| 资源 | AI 道具关卡 | 非零等级 | 零级 | 限定道具池 |
| --- | ---: | ---: | ---: | ---: |
| P872 CN | 39 | 32 | 7 | 3 |
| P3563 CN | 91 | 80 | 11 | 21 |

[关卡装配与输入](../../crates/race-host/src/story/items.rs)为所有资源包中有对手的普通 AI 道具赛创建 `StoryAi`。创建后 NPC 槽容量为零，等级为零也不会退回普通库存。缺省等级为 0，缺省 `isAiItemFree` 为真。重试时恢复初始调度和比赛随机数状态。独立攻击关卡走 `AttackSlot`。

P872 的 32 个非零等级关卡现在也由 `StoryAi` 调度，另外 7 个零级关卡禁用施放。NPC 不再靠 `itemActive` 触发库存使用。自由池的云统一使用 `Cloud2`。如果资源包缺少 `item/cloud2/item.bml`，[装配层](../../crates/race-host/src/item_tables/definition.rs)改读同包的 `cloud` 资源。已有文件损坏时仍报错。玩家道具池保持关卡原配置。

两版 `chapter_nymph:17:0` 均配置等级 2、限定列表，原文将 `Shield` 写成 `Shild`。玩家道具池通过 [canonical](../../crates/race-host/src/item_tables.rs) 修正拼写，NPC 直接匹配原文，因此该关的 NPC 池不含护盾。该拼写差异与版本无关，保留现状。

### 原版决策依据

A8.5.3 静态核对了 P3563、P872 原客户端的普通和 Ex 两种 AI 关卡。P3563 快照记录的源文件哈希与本地原客户端一致。P872 仅有快照可供核对。以下结论限于决策代码，未做原客户端实机逐帧对照。

- 四个入口均要求等级大于零、计时间隔严格超过 3000 ms。施放概率、施放者名次权重、目标抽取和道具名次筛选与下节的公式一致。对领跑玩家的飞碟加权可达。
- **水炸弹不按距离加权。** 每个入口分别检查自由池和限定池，共八条路径。沿条件分支检查到权重求和，八处均无条件跳过距离计算，没有其他分支进入该段。名次仍影响道具能否入选。此结论只涉及抽取概率，投放位置另算。
- 两版抽取顺序和基础权重相同，首项云的编号不同，P3563 为 114，P872 为 0。旧服务限定池中的距离加权不迁入任一版本。

### 正式调度和施放

[StoryAi::decide](../../crates/rules/src/race_items/story_ai.rs) 在 [ItemState::tick_items](../../crates/rules/src/race_items/mod.rs) 处理碰箱前为全场决定至多一次施放。NPC 使用 CRT 随机数算法，和碰箱共用同一个 `rng`。调整抽取次数或先后顺序会影响玩家下一次拾取。

基础权重按抽取顺序为云 10、飞碟 3、恶魔 4、水苍蝇 7、导弹 13、香蕉 8、水炸弹 11、护盾 7、地雷 5、加速器 15。先按关卡筛选，再按本轮名次调整。列表中的重复名称不会增加权重。

1. 等级为零或没有对手时不抽取。以首个非零时间为起点，严格超过 3000 ms 才尝试。先重设起点，再抽 0 到 99，抽值不超过 `20 × 等级 + 20` 才继续。失败也要等到下一轮。
2. 按路线进度排名。施放者权重为 `8 − 与玩家的名次差`，相邻时再乘等级。目标抽值小于 `40 + 10 × 等级` 或仅有一辆 NPC 时选玩家，否则额外抽一辆 NPC，抽到自己则顺延一位并循环。
3. 按表序累计权重。目标落后于施放者时排除水苍蝇、水炸弹和导弹，否则排除云、香蕉和地雷。选中领先的玩家时，已启用的飞碟加权 `4 × 等级 + 4`。总权重为零时跳过道具抽取。
4. 导弹追踪选定目标，水苍蝇追踪施放者前一名，飞碟追踪第一名。施放者自己领先时飞碟已抽取但不发射。直接施放跳过库存、瞄准、赛车双发和发射奖励。水炸弹按施放车辆前方 200 的路线位置投放。

### 旧服务行为归档

A8.5.4 移除 `story_item_authority` 的独立决策与定时调度。仓库内直连和剧情比赛均未调用这两条路径。A9.4 已删除剩余服务入口。课程专属条件见[课程表](../archive/item-retirement-audit.zh-CN.md#合成用例之外的课程和库存规则)。

下表归档退役前的差异。可用 `git show 494cab0:crates/rules/src/story_item_authority/decision.rs` 复查旧决策，同一提交下的 `mod.rs`、`modern.rs` 和 `tests.rs` 分别记录调度、施放和旧协议用例。

| 核对点 | 旧服务 | 正式比赛 |
| --- | --- | --- |
| 随机数和道具池 | 逐次请求外部整数抽取，限定池按数字 ID 过滤 | 比赛种子驱动，限定池按名称匹配。云和地雷仅进入自由池，磁铁不在十项表内 |
| 选敌 | 组队时先剔除自己和已知同队车辆，再抽候选。无敌方时可以放弃 | 普通剧情车没有队伍，选车不走组队筛选 |
| 水炸弹 | 限定池、目标为玩家、水炸弹权重非零时，按单精度计算进度差的绝对值。大于 100 且不超过 150 时增加 `4 × 等级 + 4` | 名次不变时不按这段距离额外加权 |
| 实际目标与装备 | 水苍蝇和飞碟沿用决策目标，普通导弹检查赛车及附魔双发 | 按上节重新选取实际目标，直接导弹只发一枚 |

以 `chapter_tomb:10:0` 为例，等级 1、玩家领先唯一 NPC 120 时，正式权重总和为 46。只加入旧水炸弹加权会使总和变成 54。保持正式随机算法和抽取顺序，种子 19、23、22 的结果将从导弹、水苍蝇、加速器分别变成水炸弹、导弹、水炸弹。这些种子用于 OpenKart 回归，原版是否执行加权由上面的控制流核对确定。

[规则回归](../../crates/rules/src/race_items/tests/story_npc.rs)覆盖阈值、名次、目标、距离、随机数顺序和直接发射。自由池和限定池均检查进度差 100、101、120、150、151，另用自由池相邻抽值核对水炸弹的权重边界及抽取后的种子。[关卡回归](../../crates/race-host/src/story/items/stage_tests.rs)核对两版装配和 P3563 实际施放。[关卡遍历](../../crates/race-host/src/item_media/sweep.rs)核对两包 130 个关卡的调度、重试和自由池云道具。第二条命令需要设置 `OPENKART_TEST_P872_DATA` 和 `OPENKART_TEST_P3563_DATA`。

```sh
cargo test --locked -p openkart-rules --lib -- story_npc team_rocket_rechecks_target_team
cargo test --locked -p openkart-race-host --lib -- --ignored --test-threads=1 story_npc_schedule p3563_stage_items
```

## A10.3.1 剧情 NPC 的雪人和油迹

[关卡装配](../../crates/race-host/src/story.rs)按关卡类型设置 `ex`。同一版本内就有两种驾驶方式，所有资源版本共用这套选择。[命中核心](../../crates/rules/src/race_items/mod.rs)决定是否成功和持续时间。[剧情入口](../../crates/race-host/src/story/items/motion.rs)将成功的 NPC 命中按比赛时间交给[车队命令](../../crates/rules/src/scenario_ai/command.rs)，由[驾驶逻辑](../../crates/rules/src/scenario_ai/actor.rs)改变运动。油迹只有 Ex NPC 的 `hit` 触发行驶减速。玩家和房间的 `Observe` 保持原样。

| P3563 关卡 | 雪人（112） | 油迹（46） |
| --- | --- | --- |
| 普通 34，`GoScenarioAiKart` | 每次独立命中把当前速度上限减半。下一次行驶时如已超限，先压到新上限，加速器仍保留。任一雪人先到期就恢复原上限，车速靠正常加速追回。 | 只确认提交 `oilEffect`，未确认直接改速，暂不施加 Ex 的倍率。 |
| Ex 35，`GoAiKart` | 每个独立命中将目标倍率乘 0.5，各自到期各自解除。 | 首次接触将目标倍率乘 0.5。生效中再次接触不叠加也不续期，到期可重新命中。 |

Ex 复用现有行驶倍率。雪人和油迹同时生效时目标为 0.25。倍率下降立即限制，上升按每秒 `加速度 / 80` 追回，最高到当前目标。雪人缩小显示仍沿用已有计时，独立于普通关上限恢复。普通关飞碟和雪人交错结束见 A10.4.2。油迹与香蕉、警灯的互斥见 A10.4.1。

**P3563 静态依据。** 普通与 Ex 创建路径分别见 `0xCA424A` 和 `0xCAD629`。雪人命中见 `0xA9EC12`，两条减速分支见 `0xA9E8B9` 和 `0xA9E8E7`，结束分支见 `0xA9EF80` 和 `0xA9F0CA`。普通行驶见 `0xCA0DE0`，剧情创建时 `0xCA472F` 传入零，未追加随机取消加速。油迹接触检查见 `0xAEB997`，普通提交见 `0xAEBCBE`，Ex 设定与解除见 `0xAEBD31` 和 `0xAEBE28`。Ex 目标乘法见 `0x71E920`，行驶恢复见 `0xB63CAA`。以上为静态核对，未在原版实机逐帧比对。

**回归边界。** [车队测试](../../crates/rules/src/scenario_ai/context_tests.rs)覆盖加速中限速、重复事件、叠加、到期边界和恢复。[剧情测试](../../crates/race-host/src/story/items/motion.rs)用 P3563 道具定义定向命中 `chapter_tomb:10:0` 的 Ex 车手，检查实际行驶倍率。该测试不证明该关卡能直接抽到这些道具。[赛车转换测试](../../crates/race-host/src/item_media/sweep.rs)另行覆盖赛车 1592 的雪人和 336 的油迹。

## A10.3.2 剧情 NPC 的恶魔与新恶魔

**保留命中结算，剧情 NPC 继续按原路线行驶。** P3563 的恶魔（2）和新恶魔（38）作用于驾驶输入。查到的两种剧情车手都没有把反向输入用于路线驾驶的证据。不给 NPC 额外加转向、刹车、减速或停驶效果。

[道具核心](../../crates/rules/src/race_items/devil.rs)按接收者判定天使、抵抗、特殊盾、命中奖励和表现事件。[命中分类](../../crates/rules/src/race_items/mod.rs)和[反应映射](../../crates/race-host/src/item_motion.rs)将两者映射到 `Reverse`。[本地驾驶员](../../crates/simulation/src/race_driver/reactions.rs)分别计时，[玩家输入](../../crates/race-engine/src/race/input.rs)分别交换左右和前后。[剧情入口](../../crates/race-host/src/story/items/motion.rs)对 NPC 直接结束这两种驾驶反应，保留命中与表现，不再向车队发送空操作。赛道 `event:devil*` 由[剧情机关](../../crates/race-host/src/story/devil.rs)单独处理。

| P3563 静态核对 | 依据与适用范围 |
| --- | --- |
| 玩家输入 | 两种道具分别在 `0xACCA23`、`0xAE8C43` 给 `GoPlayKart` 写入反向标记，清除路径包括 `0xACD3A6`、`0xAE958E`。左右反向可见 `0xB57924`、`0xB57983`，新恶魔的输入检查见 `0xB487F4`。 |
| 普通关卡 34 | `GoScenarioAiKart` 继承 `GoPlayKart`，能写入标记。它用 `0xCA0B20` 代替玩家的 `0xB4EFC0`，行驶由 `0xCA0DE0`、`0xCA1140` 推进，未见它读取两项标记。 |
| Ex 关卡 35 | `GoAiKart` 直接继承 `GoKart`，不满足上述玩家类型检查。`0xB62CF0`、`0xB63320`、`0xB64420` 未见对应驾驶反向。普通恶魔另有 `0xACCC95` 向 `0xB66F40` 登记编号 2。查到的读取路径为 `AiItemTeamGameStage` 经 `0xCB8843`、`0xA69E8B` 到 `0xA6A2A0`，不能据此给剧情关卡增加反应。 |

[定向回归](../../crates/race-host/src/story/items/motion.rs) `npc_devil_hits_preserve_route_and_ex_driving` 用 P3563 道具定义和关卡 `Castle_Episode1:5:0`、`chapter_tomb:10:0`。每关分别跑无攻击、恶魔、新恶魔，先确认目标命中，再每 16 ms 比较首辆 NPC 的路线距离、位置、朝向和车速，覆盖效果到期后。该测试验证 OpenKart 的驾驶结果，不验证自然抽取概率或原版实机表现。

## A10.4.1 Ex 剧情 NPC 的接触减速

**香蕉（8）、警灯（24）、油迹（46）和警灯盾（106）共用一次减速。** Ex 车手命中后继续沿路线行驶，目标倍率乘 0.5。再次接触这四种道具时，先检查上一次减速是否结束。生效中跳过接触，不续期、不重复判防御或发奖励，也不消耗新的地面陷阱。到期当刻可以重新命中。雪人等独立效果仍可叠加，倍率按原行驶逻辑逐步恢复。

- [车队观察](../../crates/rules/src/scenario_ai/mod.rs)从车手配置传出 `ex`。[剧情入口](../../crates/race-host/src/story/items.rs)据此设置车手的道具参数。普通关、玩家、直连房间、大香蕉和狮面导弹保持原处理。
- [道具核心](../../crates/rules/src/race_items/mod.rs)的 `ItemParameters::contact_drag` 统一判断适用范围。`contact` 在消耗陷阱前检查接收者的 `contact_until`，`apply_hit` 只在成功后写入比赛毫秒期限。该效果保留命中事件和道具表现，不占用通用受击锁。
- [剧情反应](../../crates/race-host/src/story/items/motion.rs)跳过会让车停下的旋转动作，按命中的结束时刻发送 `contact-drag`。[车队命令](../../crates/rules/src/scenario_ai/command.rs)只设置一个 `contact` 行驶倍率。旧 24、46 号命令分支和单独的 `oil_until` 已移除。

**P3563 静态依据。** 下表记录 `GoAiKart` 分支调用 `0x71E920` 的位置。行驶更新见 `0xB63CAA`，位移使用实际倍率见 `0xB641B8`。这几条路径中未发现 Ex 同时强制停车的依据。

| 道具 | 目标倍率乘 0.5 | 结束时乘 2 |
| --- | --- | --- |
| 香蕉 | `0xAC1167` | `0xAC1407` |
| 警灯 | `0xAFCF87`、`0xAFCFFB` | `0xAFD2CA` |
| 警灯盾 | `0xA9B893`、`0xA9B8F6` | `0xA9BA6D` |
| 油迹 | `0xAEBD47` | `0xAEBE3E` |

四种道具均通过 `0x7274C0` 改写同一标记。香蕉和油迹在 `0xAC07C7`、`0xAEB997` 检查该标记。警灯相关的检查见其他模式的碰撞处理（如 `0xCB958F`）。剧情 Ex 的警灯重复命中沿用同一互斥规则，尚未在原版实机确认。这里只约束驾驶和接触，不推断额外的旋转特效。

[规则测试](../../crates/rules/src/race_items/tests/traps.rs)覆盖四种道具的 16 种先后组合、同一步双陷阱和到期边界。[剧情测试](../../crates/race-host/src/story/items/motion.rs)用 P3563 定义定向命中 `chapter_tomb:10:0` 与 `Castle_Episode1:5:0` 的首辆 NPC，核对减速、移动、普通关旋转和雪人叠加。定向测试不代表关卡自然抽取结果。

## A10.4.2 普通剧情 NPC 的道具限速

**普通关的七种道具共用速度上限。** [车队规则](../../crates/rules/src/scenario_ai/mod.rs)的 `SpeedSource::from_item` 区分普通限速和 Ex 行驶倍率。[驾驶逻辑](../../crates/rules/src/scenario_ai/actor.rs)的 `apply_speed_effect` 每次独立命中将当前上限减半，低速车仍能正常加速。同一道具的同一事件只延长计时，不重复减半。雪人的缩小计时独立保留。

`remove_speed_effects` 在任一限速结束时恢复原上限，其余到期时间仍有效。例如原上限为 10，雪人和飞碟先后命中降到 5、2.5。雪人结束恢复到 10，此时再中导弹降到 5，飞碟结束又恢复到 10。恢复上限后车速靠正常加速追回。EMP 只清普通飞碟，若没有普通飞碟则不重置其他限速。

**P3563 静态依据。** 普通关 `GoScenarioAiKart` 分别通过 `0x71E660`、`0x71E6A0` 读取当前和原始上限，`0x71E8F0` 写入新上限并设置待检查标记。`0xCA0E32` 至 `0xCA0E70` 只在超速时消耗标记，将速度压回新上限并跳过本步加速。加速器仍有效，后续可加速至新上限的 1.5 倍（`0xCA0F2B`）。下表列出各道具的写入点，交错结束的结果由这些独立写入推得，未在原版实机逐帧确认。

| 道具 | 当前上限减半 | 写回原上限 |
| --- | --- | --- |
| 普通飞碟（3） | `0xB0D2A1` | `0xB0DA16` |
| tigerRocket（99） | `0xAA78E8` | `0xAA86FB` |
| dinoClawRocket（108） | `0xA8EF08` | `0xA8FCFD` |
| 雪人（112） | `0xA9E8E7` | `0xA9EFAA` |
| deliveryRocket（131） | `0x71BF54` | `0x71CD6E` |
| honeyBee（132） | `0x722379` | `0x722C36` |
| pantherRocket（136） | `0x72A304` | `0x72B11E` |

**范围。** 普通剧情车被封锁导弹（104）、路障导弹（117，也称方块导弹）波及，或被区域飞碟（26）命中时，保留命中结算，不改变路线驾驶，见 A10.4.6。状态 4 对应气球减伤，副目标对应状态 11，详见 A10.4.3。Ex、玩家和直连房间沿用各自的驾驶规则。

[车队测试](../../crates/rules/src/scenario_ai/context_tests.rs)覆盖七种道具的低速、超速和到期，以及重复事件、交错恢复、加速器、EMP 和 Ex 叠加。[剧情测试](../../crates/race-host/src/story/items/motion.rs)使用 P3563 定义，在 `Castle_Episode1:5:0` 定向施加普通飞碟及五种减速道具，检查首辆 NPC 达到巡航速度后受击仍能行驶且车速减半。定向命中不代表关卡自然抽取结果。

## A10.4.3 封锁导弹、路障导弹与区域飞碟

**结论。** 104 和 117 可以共用发射、倒计时、布设与分目标结算，已在 A10.4.4 接入。三种道具均无充分依据加入 A10.4.2 的普通剧情车限速规则。这次只核对 P3563 CN 的静态调用和实际资源，保留现有玩法。以下为后续对齐依据，未在原版实机逐帧验证。

### 104 和 117 共用封锁导弹流程

- **创建。** `0x8B30E1` 将 `blockRocket` 登记为 117。`0xC13552` 的编号分派中，104 和 117 分别在 `0xC13DF9`、`0xC1430B` 构造 `GoItemLockdownRocket`。117 在 `0xC14362` 选择变体 1。另一入口 `0xD546EC` 也共用构造，`0xD5473A` 单独检查 117。`0xA91D09` 将变体偏移设为 12，`0xABA495` 把偏移加到状态号上读取资源。
- **阶段。** `item/lockdownRocket/item.bml` 两组状态均为瞄准、飞行 1500 ms，未被防御或气球减伤时倒计时 500 ms、布设 1000 ms，半径 15。状态 6 的接触处理分别创建主目标 10（`0xA935B6`）、发射者 9（`0xA937B6`）、防御 7/8 或副目标 11（`0xA93BF3`）。主目标 `AffectMain` 持续 2000 ms，副目标 `AffectSub` 持续 3000 ms。
- **更正状态 4。** `0xA95758` 的第 4 号入口 `0xA94A38` 对应 `Balloon`（1000 ms）。此处的上限减半（`0xA94BD5`）和退出时翻倍（`0xA95EE5`）不能用于解释副目标。普通剧情车在 `0xA95B3A` 读取气球概率参数，剧情创建传零时走状态 5 进入倒计时。
- **副目标驾驶。** 状态 11 进入 `0xA953CD`，同一目标和状态重复命中增加计数，最后一次退出才恢复（`0xA95736`、`0xA963D0`）。Ex 在 `0xA956F9` 将加速度系数 `+0x634` 置 0，在 `0xA9666F` 恢复为 1。该值参与正常加速、加速器和行驶倍率回升（`0xB63DE7`、`0xB63F10`、`0xB63CFC`），没有直接将车速减半。普通剧情车继承 `GoPlayKart`，先匹配该类并写入 `+0xBC4`（`0xA956C3`、`0xA96628`），跳过后面的 `+0x1024` 写入。普通路线行驶读取的是 `+0x1024`（`0xCA0EAC`、`0xCA0F55`），玩家字段的读取路径见 A10.4.6。

**迁移前的差异。** 117 曾从 `rocket` 第四组和 `block` 的 `Affect` 拼接资源，普通命中直接减速 1000 ms，气球动作 200 ms，没有倒计时或范围攻击。A10.4.4 已移除该路径。

### 区域飞碟（26）

`0xABDA3C`、`0xABDCD8` 分派进入和退出。主目标状态 1、奖励状态 3（资源拼写 `BobusAffect`）共用减速分支，半径 10、持续 3000 ms。范围接触创建状态 5（`0xABCF96`、`0xABD194`），持续 1000 ms。状态 4 为头饰反应。

| 驾驶类型 | 主目标与奖励 | 范围内车辆 |
| --- | --- | --- |
| Ex | 目标倍率乘 0.5，结束乘 2（`0xABD91D`、`0xABDB6D`） | 同一倍率操作（`0xABDA00`、`0xABDC6B`） |
| 普通剧情车匹配的玩家分支 | `+0xBA0` 乘 4，结束除以 4（`0xABD8D5`、`0xABDB17`） | 同样修改该字段（`0xABD9A2`、`0xABDC15`），另在 `0xABD9B8` 写入 `+0xB8C` |

[范围判定和续期](../../crates/rules/src/race_items/area_ufo.rs)保留独立职责。Ex 保留行驶倍率，普通关按 A10.4.6 处理。玩家字段乘 4 不能直接换算为车速变为四分之一。

现有剧情测试 `npc_area_deadline_uses_race_time` 验证 Ex 的范围续期和 EMP 行为。区域飞碟不参与下述导弹流程。

## A10.4.4 封锁导弹与路障导弹的统一结算

**生产入口。** [资源选择](../../crates/race-host/src/item_tables.rs)将 `lockdownRocket`（104）和 `blockRocket`（117）分别映射到 `lockdownRocket` 的变体 0 和 1。[阶段解析](../../crates/race-host/src/item_tables/definition.rs)按同名状态的出现顺序选行。[比赛核心](../../crates/rules/src/race_items/mod.rs)通过 `Item::lockdown` 判断两种导弹是否共用流程。只有资源表共用名称，库存、图标、奖励、防御事件和表现仍使用发射时的道具身份。

| 阶段 | 两种导弹的共同规则 |
| --- | --- |
| 飞行命中 | `blocked` 先判防御，`rocket_impact` 再判气球。气球减伤进入 `small`，不再布设。未减伤则进入 `countdown`。 |
| 布设与接触 | 倒计时结束时取主目标当前位置为中心，进入 `set`。范围持续期间允许晚进入，同一次布设对每辆车只结算一次。发射者得到 `empIgnore` 提示，不消耗护盾或发受击奖励。 |
| 主副目标 | `contact` 对主目标结算 `hit`，对其他车辆结算 `sub`。各自判防御和奖励。主目标或气球减伤走受击动作。副目标不占用通用受击锁。Ex 剧情车暂停加速，普通剧情车照常行驶，玩家维持原有减速。 |
| 特殊盾 | `lockdown_special` 可以中断倒计时或解除正在生效的副目标效果，已布设的范围仍独立存在。普通盾在布设后挡住主目标，也不阻止副目标结算。 |

**驾驶与表现。** `phase_impact` 统一区分主目标受击、副目标波及和特殊盾解除。[动作分发](../../crates/race-host/src/item_motion.rs)将副目标反应交给对应驾驶员。模型、受击动作和音效从同一变体加载。普通剧情车与玩家的驾驶差异见 A10.4.6。

**回归。** [规则测试](../../crates/rules/src/race_items/tests/projectiles.rs)对两种导弹分别检查气球、晚进入、双目标、奖励身份、发射者和特殊盾。[资源测试](../../crates/race-host/src/item_tables/definition.rs)核对 P3563 两组状态的编号、时长、半径和生产选表。[全道具测试](../../crates/race-host/src/item_media/sweep.rs)逐项核对模型绑定、主副目标表现和提示音。上述时长来自资源，比赛逻辑不写死 P3563 数值。

## A10.4.5 Ex 剧情车被封锁导弹或路障导弹波及

**只暂停加速。** 104、117 的副目标状态 `AffectSub` 生效时，Ex 车仍沿路线行驶，导弹本身不改变车速上限，也不再将行驶距离减半。普通加速、起步加速和加速器提供的加速都暂停，加速器的时间照常流逝。其他道具仍可降低行驶倍率，但倍率向上恢复也要等暂停结束。刹车和外力仍可改变车速。[Ex 坡度](driving-authority.zh-CN.md)只影响沿路线行驶的距离。

- **入口。** [剧情分发](../../crates/race-host/src/story/items/motion.rs)把副目标的编号、事件和按比赛时间计算的效果期限传给车队。[SpeedSource::from_item](../../crates/rules/src/scenario_ai/mod.rs)仅对 Ex 的 104、117 副目标选择 `PauseAcceleration`。主目标和气球减伤仍走受击动作。普通剧情车、玩家和直连房间的反应保持原样。
- **叠加和恢复。** [Actor::update_speed_effects](../../crates/rules/src/scenario_ai/actor.rs)先移除到期记录，再计算本步加速度。按道具编号和事件编号去重，任一暂停记录仍在就保持加速度为零。特殊盾的 `clear-item` 清除对应编号的记录。最后一条到期或解除时，行驶和倍率恢复都从当前值继续，不补算暂停期间的加速。能否立即提速取决于[当前驾驶状态和上限](driving-authority.zh-CN.md)。
- **P3563 静态依据。** 见 A10.4.3 的状态 11。进入和最后一次退出分别在 `0xA956F9`、`0xA9666F` 调用 `0xA971D0`，对 `GoAiKart +0x634` 写 0 和 1。普通加速、加速器、倍率回升分别在 `0xB63DE7`、`0xB63F10`、`0xB63CFC` 乘该系数。
- **回归。** [车队测试](../../crates/rules/src/scenario_ai/context_tests.rs)覆盖两种导弹交错到期、重复事件、按编号解除、雪人倍率恢复及普通关差异。[剧情测试](../../crates/race-host/src/story/items/motion.rs) `npc_ex_lockdown_coasts_until_special_shield_releases_it` 在 P3563 的 `chapter_tomb:10:0` 定向触发两种导弹，检查首辆 Ex 车移动、加速器和特殊盾解除。分别在开跑后 504 和 1512 毫秒施加波及。较早时解除后按加速器倍率继续提速，较晚时车速已达 81，超过加速器上限 67.5，解除后保持车速。测试验证 OpenKart 的实际驾驶路径，尚未与原版实机逐帧比对。

## A10.4.6 普通剧情车的区域飞碟和导弹波及

**结论。** 普通剧情车（关卡类型 34）受到区域飞碟（26）的主目标、奖励或范围效果，或被封锁导弹（104）、路障导弹（117）波及时，照常加速和行驶。命中、防御、奖励、表现和持续时间仍由 [ItemState](../../crates/rules/src/race_items/mod.rs) 结算。导弹直接命中和气球减伤仍走受击动作，普通飞碟（3）仍限制速度上限。

**P3563 静态依据。** 道具的字段写入点见 A10.4.3。普通剧情车继承玩家类，但虚表偏移 `+0x30` 指向 `0xCA0B20`（表项 `0x1268294`），玩家则指向 `0xB4EFC0`（表项 `0x1259948`）。两条路径的驾驶输入不同。

| 路径 | 核对结果 |
| --- | --- |
| 玩家 | `0xB4F74F` 取导弹波及字段 `+0xBC4`。玩家更新还在 `0xB4F7F6`、`0xB4F875`、`0xB4F888` 调用 `0xB53610`、`0xB56AE0`、`0xB56DE0`，其中读取 `+0xBC4` 和区域飞碟字段 `+0xBA0`、`+0xB8C`。 |
| 普通剧情车 | `0xCA0C3A` 调用 `0xCA0DE0`。正常和加速器分支分别在 `0xCA0EAC`、`0xCA0F55` 读取 `+0x1024`。导弹波及先匹配玩家类，写完 `+0xBC4` 就在 `0xA956C8` 跳过 `+0x1024` 的写入。区域飞碟也没有普通飞碟的限速写入。常规行驶和减速停车分支（`0xCA1020`）均通过虚表 `+0xE4` 进入 `0xCA1140`，未见使用上述三个玩家字段。 |
| 车辆碰撞 | `0xCA0FC1` 用车速 `+0x104C` 乘步长。随后 `0xCA0FE1` 的距离减半由 `+0x1065` 控制。该标记由车辆接触分支 `0xCA1925` 置位，与这三种道具无关。 |

[车队分类](../../crates/rules/src/scenario_ai/mod.rs)在普通关跳过这三类驾驶效果，不写入限速或停车状态。[路线行驶](../../crates/rules/src/scenario_ai/actor.rs)不再将距离和速度向量乘上 Ex 的道具倍率。Ex 仍对区域飞碟减速，导弹波及仍按 A10.4.5 暂停加速。

**回归。** [车队测试](../../crates/rules/src/scenario_ai/context_tests.rs)核对五种命中同时发生时的加速、期限和速度上限。[剧情测试](../../crates/race-host/src/story/items/motion.rs) `npc_route_area_and_lockdown_preserve_ordinary_driving` 在 P3563 的 `Castle_Episode1:5:0` 定向触发五种命中，分别与无攻击对照组每 16 ms 比较位置、速度向量、车速和路线距离，持续 3040 ms。另在 `chapter_tomb:10:0` 验证 Ex 的区域飞碟续期、EMP 和导弹波及。以上测试运行于 OpenKart，尚未与原版实机逐帧比对。

## A10.5 剧情 NPC 道具反应收尾

**谁决定命中谁。** [剧情决策](../../crates/rules/src/race_items/story_ai.rs)决定 NPC 何时用道具、向谁瞄准。[比赛核心](../../crates/rules/src/race_items/mod.rs)通过 `target`、`aim_at` 和 `allies` 分支确定接收者。车队旧命令 `target` 按请求编号或路线进度差选择对手，`support` 枚举队友并改写旧减速期限，`team` 返回队号。仓库内正式比赛均未调用，三条命令已删除。关卡目标仍使用车队内部的 `team()` 判定阵营。

**谁改变车速。** [剧情入口](../../crates/race-host/src/story/items/motion.rs)把命中反应按比赛时间交给[车队](../../crates/rules/src/scenario_ai/command.rs)。发带抵抗和吞食在[反应映射](../../crates/race-host/src/item_motion.rs)阶段就停止分发。车队不再解析另一套资源状态名。

| 反应 | 车队处理 |
| --- | --- |
| 飞碟、导弹波及、雪人等 | `item` 传递道具、事件、阶段和时间。区域飞碟的 `area` 阶段按车续期，主目标和奖励按事件计时。普通关和 Ex 的适用范围见 A10.4.5、A10.4.6。减速期限只存于 `speed_effects`，删除重复的 `slowUntil` 观察字段。 |
| 解除效果 | `clear-item` 仅接收普通飞碟（3）和两种导弹（104、117）。EMP 保留区域飞碟效果，也沿用此前解除兜底停车的行为。 |
| 有受击轨道 | `affect` 保留动作采样和位置锚点。 |
| 无受击轨道 | `stop` 取代旧 `slow` 和符咒、雷电原先复用的 `item` 分支。雷电（111）、符咒（137）取消加速与牵引，停车期间不可再受击。路障（113）等缺动作时保留兜底停车，车上有速度效果记录时优先处理这些效果。 |

**验证边界。** [核心测试](../../crates/rules/src/race_items/tests/area_effects.rs)通过实际施放核对 EMP 对本人、活动队友、非活动队友和对手的筛选。[车队测试](../../crates/rules/src/scenario_ai/context_tests.rs)核对停车、期限、EMP 和叠加。[P3563 资源测试](../../crates/race-host/src/story/items/motion.rs)核对受击轨道和实际驾驶结果。路障、符咒、雷电缺少 `hit` 轨道可由资源验证，兜底停车沿用 OpenKart 的处理，未做原版实机逐帧比对。

## 其他道具的判定边界

| 行为 | 保留差异的依据 |
| --- | --- |
| 香蕉与冰香蕉 | [装配](../../crates/race-host/src/item_tables.rs) 在冰面主题取两项抵抗概率的最大值，历史服务在接触时取最大值。两者只比较一次随机值，正式比赛保留装配期计算 |
| 水苍蝇、水炸弹与监狱水炸弹 | 已有防护时跳过普通水系抵抗。监狱水炸弹绕过普通水炸弹抵抗，命中后仍可触发水天使。雪球的宠物字段和护盾下的抽取不同 |
| 恶魔与警灯 | [恶魔](../../crates/rules/src/race_items/devil.rs) 在预生效阶段依次检查赛车、宠物和特殊盾。警灯按接触判断，已有防护时跳过赛车抵抗 |
| 地雷与力场 | `eat_mine` 和力场各自处理角色奖励与吃掉陷阱的条件。已获角色奖励、护盾消耗和显示效果需要分别断言 |

## 旧客户端与剧情服务的边界

A8.2 已移除 `openkart_rules::item_authority`。[多人赛](../../crates/race-engine/src/race/multiplayer/mod.rs)拒绝 `item-authority-configure` 与 `item-authority`。B6.4 已删除旧课程命令入口。

- [输入分发](../../crates/race-engine/src/race/lifecycle/orchestrator/input_timeline.rs)保留原先未创建客户端时的行为，使用加速器和换位仍交给车辆驱动。多人磁铁视距直接读取车身坐标，按分量将非有限值置零，在转成单精度瞄准向量前按 30 单位筛选。
- [回放](../../crates/race-engine/src/replay/io.rs)仍通过 `ItemPoseRow` 读取参与者姿态。引擎不再为旧客户端拼装剧情车、靶标和回放姿态，也不再从它取远端角色的受击矩阵。
- A9.4 已从[引擎模式](../../crates/race-engine/src/race/modes/mod.rs)移除 `story-item-authority`。课程不再绑定 `itemAuthorityHandle`，旧快照 `itemState` 和事件 `serviceEvents` 随之移除。
- [lesson](../../crates/rules/src/lesson.rs)保留靶标结果 `TargetFlags` 和观测 `TargetObservation`。[靶标](../../crates/race-engine/src/race/license_targets.rs)仍可独立查询。缺失靶位和道具使用码见[课程清单](course-rules.zh-CN.md)。
- [车队](../../crates/rules/src/scenario_ai/mod.rs)保留队友加速、力场和陷阱等独立命令。旧路线施放队列没有其他消费者，已移除。地图接触和剧情 NPC 继续走正式比赛入口。

### A11.3 旧道具命令退役

多人和单人规则分发已移除仓库内无发送方的十个命令。[入口回归](../../crates/race-engine/src/race/lifecycle/orchestrator/native_phase.rs)验证旧命令被拒绝，正常驾驶按键仍能使用和换位。

- `item-driver`、`item-slots`、`consume-item` 不再直接改模式和槽位。保留开局配置、正式道具库存、磁铁模式与竞速氮气的底层操作。
- `item-contact-state`、`item-drag`、`item-affect`、`item-pose` 不再从命令写入物理状态。[车辆反应](../../crates/simulation/src/race_driver/reactions.rs)仍检查接触资格，逐帧采样受击动作，在结束时解除物理限制。
- `grant-booster`、`start-normal-booster`、`play-booster` 的外部命令已删除。竞速加速、房间道具加速与剧情加速保留各自的输入路径。

### A11.4 旧 AI 道具效果退役

仓库内没有调用者发送 `ai-item` 或 `ai-local-effects`。前者控制普通路径 AI，后者直接改本地车辆，两者都不参与剧情 NPC 的道具结算。两条分发入口、旧状态和更新循环已删除。普通路径 AI 当时按 `item_team` 禁用周期加速，后随[独立车队](../archive/ai-fleet-retirement.zh-CN.md)在 B5.3 退役，剧情 NPC 仍由[剧情动作](../../crates/race-host/src/story/items/motion.rs)下发效果。车辆直接持有 [Reactions](../../crates/simulation/src/race_driver/reactions.rs)，[原有 18 项回归](../../crates/simulation/src/race_driver/reactions/tests.rs)随之迁移，缩小后的清理通过比赛重开验证。

以下为旧实现与用例记录，尚未据此认定 P3563 也使用这些规则。将来接入相应道具前需核对原版和实际数据。可用 `git show f096910:crates/rules/src/ai/items.rs`、`git show f096910:crates/simulation/src/race_driver/local_item_effects.rs` 查看完整算法与六项原用例，入口校验见同一提交的 `crates/race-engine/src/race/multiplayer/mod.rs`。

| 旧行为 | 可复核的参数与边界 |
| --- | --- |
| 共享阻力 | frost ×2、tombStone ×6、robotBeam ×3。本地车按事件 ID 登记，同 ID 刷新不重乘，到期按登记顺序从当前 LiveDragFactor 逐项除回，每步用 f32，保留其他阻力。路径 AI 对距离乘倒数。三者从 12000 ms 生效，分别在 16000、14000、13000 ms 到期，距离从 36 变为 1，再依次恢复为 3、18、36。 |
| 本地车缩放 | robotBeam 在巨人状态被拒绝，否则立即缩至 0.3，到期动画回到 1。robotBeamContact 另走 `outer_frame::press` 的状态 1。 |
| 本地车控制 | hammer、press、movingUfo、piratebomb、robotBeamContact、spaceCraftAttackSucc 任一锁生效就跳过物理。前两种压至 [1.2, 1.2, 0.2]，最后一个压扁锁结束时触发恢复曲线。press 记录保留到 until，实际锁到 at + floor((until − at) / 2) + 1。1000 至 3000 ms 的压扁在 2001 ms 解除，叠加的飞碟可继续锁到 4000 ms。 |
| 路径 AI 减速 | 时间窗为 [at, until)。3 按事件、26 按道具、24 与 46 共用一个来源，各乘 0.5。只允许按种类清除 3 或 26。3、26、46 同时生效时距离 24 → 3，清除前两种后为 12，到期回到 24。 |
| 路径 AI 控制 | Silence 和 Flatten 分别叠加，停车并撤销加速，只有 Silence 抑制转向状态。受击、沉默、压扁期间拒绝加速，已过期或早于当前加速的请求也被忽略。旧用例的沉默在 12500 ms 结束，压扁到 13000 ms，届时可加速。 |
| 路径 AI 受击 | 按 now − at 采样场景节点，冻结行驶和路线更新。用锚点矩阵变换采样平移，同步前一位置及路线位置，结束回到锚点。rotationOnly 跳过位移和回位。原例在 12600 ms 采样 600 ms，位置由 [8, 22, 1] 上移到 [8, 22, 4]，14000 ms 解除。 |

## 逆向成果保留清单

### A9.4 旧服务退役结果

[删除清单](../archive/item-retirement-audit.zh-CN.md#a93-旧服务整体删除清单)记录引擎、课程、车队和规则目录的处理结果。[课程与重试规则](../archive/item-retirement-audit.zh-CN.md#合成用例之外的课程和库存规则)和[96 条用例索引](../archive/item-retirement-cases.zh-CN.md)保留独有玩法及差异。50 条有对应正式行为，46 条保留为反例或独有规则。另有 82 条由核心直接验证，见[向量去向](#a84-合成向量去向清单)。

以下按行为记录迁移时需要保留的证据。原版依据以各节注明的资源、指令分析为准。旧实现、注释和合成用例可以帮助发现差异，不能单独证明原版行为。标为“待核对”的项目不改变当前比赛规则。

| 行为 | 需要保留的依据与边界 | 正式比赛覆盖和后续处理 |
| --- | --- | --- |
| 路线、投放、受击恢复 | [旧客户端行为记录](#旧客户端行为记录)记录地雷落点部分落空、按下边沿、挣脱次数与延迟、落地输入窗口 | **部分共用**。[几何和恢复回归](#路线落点与恢复回归)已覆盖公共算法。另核对不同受击事件的计数清除、地图道具身份和附着炸弹的挣脱门槛 |
| 瞄准、库存和换位 | [旧客户端](#旧客户端行为记录)的姿态回退与锁定，旧服务（旧 `modern.rs`）的满槽吃箱、获赠期限、换位保留期限 | **已有正式测试**。[库存时序](#库存时序)与[库存测试](../../crates/rules/src/race_items/tests/inventory.rs)覆盖可用时间、瞄准取消、满槽和磁铁获赠。保留事件先后与随机数消耗的反例，单独核对换位卡扣费 |
| 导弹、装备和附魔 | 装备表规则（旧 `equipment_rules.rs`）、[附魔](../../crates/rules/src/race_items/enchant.rs)记录双发、抵抗、挣脱、奖励和金币判定 | **部分共用**。[导弹判定](#导弹施放与命中)已抽出共用条件。[附魔算法](#a921-道具附魔)和[金币奖励](#a923-金币奖励)已独立。[装备与防御对照](#a86-旧服务的装备附魔与防御)记录发奖顺序 |
| 区域飞碟、EMP 和持续接触 | 旧飞行处理（旧 `modern/flight.rs`）记录飞碟刷新、爆炸持续期间迟入、逐车去重与过期 | **部分共用**。见[接触对照](#a87-护盾持续接触与命中结算)和[区域飞碟回归](#区域飞碟回归)。保留刷新频率和路线炸弹首次命中后的差异 |
| 盾、警笛、陷阱和地图道具 | 保护登记（旧 `rules.rs`）、事件用例（旧 `tests/authority_vectors.rs`）记录实例消耗、地图来源、首次有效命中与奖励顺序 | **已移除重复护盾期限**。[正式防御](../../crates/rules/src/race_items/tests/defense.rs)和[陷阱](../../crates/rules/src/race_items/tests/traps.rs)已有相应用例。见[地图与玩家投放的差异](#a88-投射物陷阱与地图接触) |
| 剧情 NPC 和关卡脚本 | [旧服务行为归档](#旧服务行为归档)记录先筛敌车再抽道具、整数抽取与旧距离加权。脚本（旧 `modern/scenario.rs`）保留道具箱原始序号及发射者 | **旧决策已退役**。[正式调度](#正式调度和施放)以 P3563 为准，所有资源包均跳过距离加权。课程专属脚本仍需单独核对 |
| 驾照目标和重试 | 驾照事件（旧 `license.rs`）和关卡测试（旧 `tests.rs`）记录盾防御回执、恶魔触发次序、五个起跑路线落点、水苍蝇后续触发及重试重置 | **保留课程语义**。缺失靶位与道具使用码见[课程清单](course-rules.zh-CN.md)。由 `license_target_ordinals_survive_strikes_and_reset` 和十项目标交叉测试分别核对序号与判定 |
| 特殊槽、换位卡与回调 | 旧 `special_slot.rs`、服务测试（旧 `tests.rs`）记录尝试次数和持久库存的区别、调用重入与重试只能扣费一次 | **区分玩法与协议**。保留消耗、重试与抽取顺序。暂停回调、旧消息格式和回执序列化留在历史提交，剧情 `AttackSlot` 另行验证 |

### 旧客户端行为记录

下表归档 A8.2 删除的客户端分支，供以后与原版逐项对照。未接入正式比赛的分支没有移入 `ItemState`。可用 `git show 1e7d572:crates/rules/src/item_authority/geometry.rs` 查看当时的请求组装，同一提交下还可查 `item_authority/{inputs,mod,wire}.rs` 和 `race_items/{geometry,recovery}.rs`。

| 旧分支 | 核对要点与现有去向 |
| --- | --- |
| 后置与投放 | 0、1、43、8、25 沿车后方偏移 `车身字 258 × 碰撞缩放第 2 分量 + 半径`，仅接受有限正值。17、45 的地雷落点保留在[公共几何](../../crates/rules/src/race_items/geometry.rs)。37 沿车右轴先 +3 后 −3，46 取中心并附带展平的基向量。各点向上 1 后向下探测 100，保留落空位置。9、20、27、34、44、47 取路线前方 200 |
| 19、22、29 滚动终点预测 | 从车前 2 单位出发，水平初速为车速模长加 55，每步至多 2 ms。由候选点上方 2 向下探测 4，命中后在落点上方 0.7 处用半边长 0.5 的定向盒先查动态再查静态接触。法线与前进方向点积为负且法线 Y 小于 0.65 时反射，速度模长乘 0.9 后转为水平，本步停在原处。仅 30 单位长探测命中时按速度乘步长下落。未受阻且无位移时停止。精度与终点朝向见旧 `rolling` |
| 水系挣脱 | 以事件 ID 替换或移除计数，保留地图实例 ID。仅左右按下计次，次数与延迟都满足才可挣脱，到期即清除。持续 1000 ms 时，载体 120 为 7 次和 500 ms，载荷 121 为 11 次和 750 ms。现由[车辆模拟](../../crates/simulation/src/race_driver/reactions/tests.rs)验证门槛 |
| 落地加速 | [规则](../../crates/rules/src/race_items/recovery.rs)验证车辆等级和受击资格，[模拟](../../crates/simulation/src/race_driver/recovery.rs)验证落地前 250 到落地后 100 ms 的闭区间、两侧扩展 2000 ms、单次消耗与基础窗口落地后 500 ms 截止。旧地图来源分支允许 17、45，37 仅允许早期扩展与晚期系列。正式比赛原先只用非地图分支 |
| 远端姿态和消息 | 旧客户端把坐标换为 `[x,z,-y]`。坐标或基向量有非有限分量时禁用整组锚点，磁铁只把无效坐标分量置零。旧请求序列化、客户端释放、渲染批次和本地输入截获随入口移除。表现层仍有[独立用例](../../crates/rules/src/item_presentation/mod.rs) |

### 测试材料与核对方法

#### A8.4 合成向量去向清单

[向量文件](../../crates/rules/tests/fixtures/classic-item-authority-vectors.json)共 16 组、178 个唯一 ID。**核心直接验证 82 条，其余 96 条归档。** 下表按输入 ID 计数，部分用例只检查其中的算法或差异。旧服务的完整事件测试已退役，预期仍在原始输入中。[归档索引](../archive/item-retirement-cases.zh-CN.md)可按 ID 查询。

[测试读取入口](../../crates/rules/src/item_vectors.rs)中的 `classic_item_vector_inventory` 检查格式、组名、数量和 ID 唯一性，不验证玩法。另有 `archived_protection_classification` 核对[分类表](../../crates/rules/tests/fixtures/classic-item-classification.json)中的 12 条防护优先级用例，不计入下表。

| 分组 | 核心断言 / 总数 | 验证范围或归档要点 |
| --- | ---: | --- |
| `ufoRadius` | 5 / 5 | [半径边界](../../crates/rules/src/race_items/tests/area_effects.rs)、单精度舍入、三轴距离和零半径 |
| `equipment` | 34 / 67 | 3 条[导弹](../../crates/rules/src/race_items/tests/rockets.rs)、7 条[库存奖励](../../crates/rules/src/race_items/tests/inventory.rs)、17 条[转换](#a922-拾取转换)、7 条[金币](#a923-金币奖励)。归档权重 24 条、防御 9 条 |
| `protection` | 0 / 4 | 防护实例和消耗顺序 |
| `siren` | 0 / 3 | 警笛重叠和到期 |
| `inventoryLock` | 0 / 6 | 逐实例解除与最晚解锁时间 |
| `ufoCancel` | 0 / 4 | EMP 按接收者清除、多目标和空目标 |
| `enchant` | 19 / 19 | [附魔](#a921-道具附魔)效果与逐步抽值 |
| `specialSlot` | 0 / 8 | 独立技能编号、次数、目标和事件顺序 |
| `cubeCollect` | 4 / 9 | [拾取转换](#a922-拾取转换)只验证选中之后的转换 |
| `sirenContact` | 0 / 3 | 接触、消耗与防御 |
| `timedCast` | 3 / 17 | 普通飞碟从头饰结果开始验证金币 |
| `magnetAim` | 0 / 5 | 瞄准、持有与槽位 |
| `mapContact` | 0 / 7 | 地图来源和三维接触 |
| `areaContact` | 2 / 2 | `area_ufo_compares_classic_refresh_and_expiry` |
| `blastWindows` | 12 / 16 | `race_blast_windows_compare_classic_contacts`，归档 4 条滚动弹 |
| `groundContact` | 3 / 3 | [地雷](../../crates/rules/src/race_items/tests/traps.rs) `room_mines_match_classic_ground_contacts` |

`rocket_defense_compares_classic_vectors_with_the_common_rules` 使用[合成装备参数](../../crates/rules/tests/fixtures/synthetic-item-rules.json)核对 3 个 ID。`pet-rocket-protection` 和 `pet-rocket-boundary` 的抽值 22、23 仍匹配服务结果。`kart-dual-rocket-priority` 保留为差异用例。旧服务用双发参数挡下导弹，正式规则在宠物抽值 99 未通过后再抽一次赛车，缺少独立抵抗列，导弹通过。三条只计入 `equipment` 一次。

`race_rewards_match_classic_gift_vectors` 读取全部 4 条 `firingGift` 和 3 条 `firedGift`，固定比赛种子复现抽值，核对正式 `reward` 的入槽道具、500 ms 期限、奖励计数和最终种子。零概率按宿主装配后的缺项传入。这 7 条只验证奖励判定，不覆盖事件触发时机。真实资源另用 [P3563 磁铁发射](../../crates/race-host/src/item_media/sweep.rs)验证，设置 `OPENKART_TEST_P3563_DATA` 后可独立运行 `magnet_rewards_can_strike_during_launch::p3563`。

以下命令检查规则、课程输入、引擎和地图。真实资源回归见下一节。

```sh
cargo test --locked -p openkart-rules --lib -- item_vectors:: lesson:: scenario_ai:: race_items:: item_presentation::
cargo test --locked -p openkart-race-engine --lib -- license_targets:: license_target_ordinals license_coins:: sideband_tests:: slipstream::
cargo test --locked -p openkart-simulation --features test-fixtures --lib -- race_driver::maps::
```

## 按比赛入口选择回归测试

只涉及道具判定的改动，先运行 `openkart-rules`。测试使用[同一组车辆和道具参数](../../crates/rules/src/race_items/test_fixtures.rs)，直接调用比赛使用的 `ItemState`。测试数据仅在单元测试或 `test-fixtures` 功能开启时编译。

| 要核对的行为 | 测试位置 | 验证范围 |
| --- | --- | --- |
| 拾取、库存、瞄准、剧情 NPC | [inventory](../../crates/rules/src/race_items/tests/inventory.rs) | `slot_timing` 覆盖房间与剧情、499/500/501 ms、HUD、检查点重放、开局赠送、递补、轮转、瞄准、特殊模式、磁铁交换处理顺序、同时发射、同一步腾空、奖励递补和满槽抽取。另测 NPC 直接施放时玩家道具保持不变 |
| 装备表与地区覆盖 | [gear::tests](../../crates/race-host/src/item_tables/gear.rs)、[选车](../../crates/race-host/src/host/race_equipment.rs)、[候选路径](../../crates/race-host/src/discovery.rs) | 缺失、零值、非法值、同号不同类别、模型改绑、重复 ID 和文件优先级。P3563 另跑 `pack_goggles_and_kart_contact_columns` 和 `story_applies_selected_gear_without_overwriting_opponents` |
| 导弹双发与受击 | [rockets](../../crates/rules/src/race_items/tests/rockets.rs)、[资源包核对](../../crates/race-host/src/item_media/sweep.rs) | 参数缺失和数值边界、独立弹体、单次发奖、护盾消耗、宠物和气球、回滚。设置 `OPENKART_TEST_P872_DATA` 与 `OPENKART_TEST_P3563_DATA` 后运行 `rocket_pair_never_grants_resistance_in_either_pack`，覆盖两套资源的个人赛与组队赛 |
| 投射物与磁铁 | [projectiles](../../crates/rules/src/race_items/tests/projectiles.rs) | 飞行、牵引结束、气球减伤、封锁导弹各阶段 |
| 陷阱与地面接触 | [traps](../../crates/rules/src/race_items/tests/traps.rs) | 剧情单落点、房间斜坡、首车接触与奖励。P3563 [房间投放回归](../../crates/race-host/src/world_session/authority/m4c_tests.rs)的 `room_ground_trap_release` 在确认拾取后再等 32 步（512 ms），从实际施放时刻核对落点、生效、施放者保护及回滚重放 |
| 抵抗与保护 | [defense](../../crates/rules/src/race_items/tests/defense.rs)、[protection](../../crates/rules/src/race_items/tests/protection.rs) | 宠物与赛车判定顺序、护盾消耗、队友保护、重复施放与过期 |
| 范围效果 | [area_effects](../../crates/rules/src/race_items/tests/area_effects.rs) | 云雾、护目镜、符咒、飞碟、EMP 与每辆车的效果刷新 |
| 取得提示与槽位显示 | [inventory](../../crates/rules/src/race_items/tests/inventory.rs)、[pickup](../../crates/race-host/src/host/hud/item_screens/pickup.rs)、[ui](../../crates/race-host/src/host/hud/ui.rs) | 闪烁边界、ID 0、多槽覆盖、奖励、扫描、快照往返与本地车手过滤。桌面测试使用 `--features desktop -- pickup_notice`，覆盖宽屏、高 DPI 和动物氮气选图 |
| 房间按键到车辆反应 | [room_item_taps](../../crates/race-host/src/world_session/authority/m4c_tests.rs) | 合成车辆帧和真实 `StepInput` 进入 `world_session::items::advance`。拾取后 496 ms 不能使用，512 ms 时仅拾取者按自身配置加速一次 |
| 赛车获赠时序 | [item_media::sweep](../../crates/race-host/src/item_media/sweep.rs) | P3563 的 `magnet_recipient_gets_one_reward_per_attack` 验证磁铁双方 496/512 ms 边界和命中不重复发奖。`automatic_rockets_reward_the_actual_recipient` 验证获赠引导导弹到期后选择目标 |
| 房间双护盾与回滚 | [two_shields_survive_mixed_room_rollback](../../crates/race-host/src/world_session/authority/m4c_tests.rs) | P3563 个人赛和组队赛中，首枚水苍蝇拾取后 400 ms 按键不消耗，512 ms 时可发射。两枚均被格挡，恢复检查点后逐步比对道具状态 |
| 道具定义与受击动作 | [definition::tests](../../crates/race-host/src/item_tables/definition.rs)、[装配对照](../../crates/race-host/src/item_media/sweep.rs)、[联机校验](../../crates/race-host/src/item_motion/tests.rs) | 合成表覆盖变体、别名、附着炸弹、路障和区域半径。设置 `OPENKART_TEST_P872_DATA` 和 `OPENKART_TEST_P3563_DATA` 后，`optional_media_preserves_definitions_and_hit_motion` 对照同一组输入在 Grid 和 Story 下的规则摘要，加 `--features desktop` 还会核对 Display 的定义和动作加载边界。P3563 的 `motion_changes_reject_admission_but_scene_ids_do_not` 验证受击动作影响入房校验 |
| 资源与表现 | [item_media::sweep](../../crates/race-host/src/item_media/sweep.rs)、[audio](../../crates/race-host/src/item_media/audio.rs)、[gear](../../crates/race-host/src/item_media/gear.rs) | 从比赛事件到音效去重、装备和模型装配。读取客户端资源的用例按各自的 `ignore` 说明运行 |

下列两条命令不需要客户端资源。第一条覆盖道具核心，第二条检查房间输入、特殊攻击槽和声音去重。

```sh
cargo test --locked -p openkart-rules --lib -- race_items::
cargo test --locked -p openkart-race-host --lib -- \
  room_item_taps attack_rocket_holds story_attack_slot fly_payloads_deduplicate
```

以上测试没有加载整局比赛。改动房间装配、剧情关卡读取或重试流程时，另用真实数据运行[房间拾取与回滚](../../crates/race-host/src/world_session/authority/m4c_tests.rs)中的 `m4c_unique_pickup_respawn`、`two_shields_survive_mixed_room_rollback` 和[剧情关卡](../../crates/race-host/src/story/items/stage_tests.rs)中的 `p3563_stage_items`。这些用例需要 `OPENKART_TEST_P3563_DATA`，房间用例还需将 `OPENKART_GHOST_DIR` 指向独立的测试存档目录。

## 路线、落点与恢复回归

A9.4 后，`stage_route`、`cloud_position` 和 `school_mine_placements` 只在 [geometry 单元测试](../../crates/rules/src/race_items/geometry.rs)中编译，保留起点采样、云雾水平切线和课程地雷投影的逆向依据。[车队测试](../../crates/rules/src/scenario_ai/context_tests.rs)也核对前两项。

以下用例使用合成赛道与车辆配置，覆盖路线坐标转换、地雷部分落空、落地加速时长以及不同受击车辆的恢复门槛。

```sh
cargo test --locked -p openkart-rules -p openkart-race-host --lib -- \
  item_route_samples_use_native_coordinates room_mines_drop_only_the_sites_that_miss_the_road \
  scenario_mines_project_three_lateral_points_onto_the_road landing_boost_preserves_duration_and_vehicle_gates \
  hit_recovery_profile_prefers_the_label_over_the_vehicle_fallback hit_recovery_uses_the_receiving_kart_for_each_item_mode \
  mapped_vehicle_grades water_hits_and_special_bombs school_mines_reuse_the_center_projection
cargo test --locked -p openkart-rules -p openkart-race-host --lib -- \
  hit_expiry_unlocks second_hit_cannot room_escape_unlocks
cargo test --locked -p openkart-simulation --lib -- landing_accepts_both repeated_recovery_ends water_escape_needs
```

设置 `OPENKART_TEST_P3563_DATA` 后，可在[真实剧情车辆](../../crates/race-host/src/story/items/motion.rs)上注入合成水苍蝇命中，验证重叠拒绝、挣脱和道具解锁。另用[房间回归](../../crates/race-host/src/world_session/authority/m4c_tests.rs)核对防护、复位、完赛和回滚，`OPENKART_GHOST_DIR` 指向独立测试存档目录。

```sh
cargo test --locked -p openkart-race-host --lib -- --ignored --test-threads=1 \
  local_water_hit_rejects_overlap m4c_shield_hit_reset_dnf \
  m4c_impact_after_finish_and_contact_order two_shields_survive_mixed_room_rollback
```

## 区域飞碟回归

在仓库根目录运行以下命令。无需客户端资源的用例覆盖半径边界、多个来源刷新、EMP 与车辆减速。标为 `ignored` 的资源用例需另备对应客户端数据。

```sh
cargo test --locked -p openkart-rules -p openkart-race-host -p openkart-simulation --lib -- \
  area_ufo npc_area_deadline npc_route_area
```

核对 [范围向量](../../crates/rules/tests/fixtures/classic-item-authority-vectors.json) 的 `ufoRadius`、[房间与剧情共用的规则测试](../../crates/rules/src/race_items/tests/area_effects.rs) 和[已归档的 EMP 用例](../archive/item-retirement-cases.zh-CN.md)。半径边界包含在范围内，计算需保留各步单精度舍入。

## B4 超级盾牌与警灯的加速依据

**正式比赛。** [道具核心](../../crates/rules/src/race_items/mod.rs) 为 SuperShield 和两种警灯发出 `Action::Boost`，时长取 `d.use_ms + d.life("siren")`。[同场车辆](../../crates/race-host/src/world_session/items.rs)与[剧情玩家](../../crates/race-host/src/story/items.rs)交给 [ItemReaction::Boost](../../crates/simulation/src/race_driver/reactions.rs)。受击眩晕时不启动，其他情况由 story_booster 调用 apply_booster。剧情 NPC 另由剧情分支接收加速。B4 未改变这些规则。

**保留线索。** 提交 `b8e8efc` 的 `crates/simulation/src/kart/boost_and_gauge.rs` 中，`Kart::item_boost` 仅由旧物理操作 91 调用。注释标出 `KartControls.startItemBoost`、SuperShield 的 `0x49F9E1` 和 Siren 的 `0x4A039B`。这些地址来自旧实现，本轮未重新核对对应原版版本。

- 两者在 RaceMotionLocked 或 FullPhysicsBypass 时均拒绝。超级盾牌另要求物理状态为 0 或 18 且前进输入严格大于零。警灯跳过这两项检查。
- 成功时写入状态 3，BOOST_DURATION 与 StateRemainingMs 均为 3000，BOOST_SECONDS 为 3，清除 DualActiveSpeedLocked。旧方法本身没有发布 HUD 事件或累加氮气、充能使用次数。
- 后续若对齐 P3563，应先复核调用方是否另行处理时长、按键判定和计数，再决定是否调整正式路径。旧代码中的固定时长不作为本次玩法变更依据。
