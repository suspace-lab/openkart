# A9.1 旧剧情道具服务退役前的功能核对

**结论**　房间和剧情 AI 赛已经共用 [ItemState](../crates/rules/src/race_items/mod.rs)。可以把旧服务当作一个整体退役。删除前最值得单独保存的是附魔、拾取转换顺序、金币金额和课程脚本。仓库内只有测试显式创建旧服务。旧服务仍包含正式比赛没有接入的规则。

基准为 OpenKart 提交 `3f461a4d861db3c5d078513e48c5b380ec963434`。本次对照正式入口、旧代码、合成输入和现有测试。正式玩法统一以 P3563 为准。旧实现能证明项目写过什么，不能单独证明原版 P3563 应当怎么做。外部调用兼容性不影响退役决定。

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

## 退役时按什么顺序处理

1. 先保留合成输入、参数和本页记录。用下方命令从基准提交取回原函数和断言。附魔、转换和金币优先验证输入来源与抽取顺序。确定有消费者的算法再迁入核心，复用现有奖励、库存和防御入口。
2. 保留核心测试使用的 82 条输入。包括半径 5、装备 34、区域接触 2、爆炸窗口 12、地雷接触 3、附魔 19、拾取事件 4、定时施放 3。不能按整组删除 `equipment`、`cubeCollect`、`timedCast` 或 `blastWindows`。其余 96 条即使只作资料，也应能按 ID 搜到。
3. 删除旧服务时一并移除旧命令分发、事件回执和暂停恢复、冗余快照与统计、专属测试驱动。清理引擎 `Mode::StoryItem`、课程的旧服务句柄绑定、`serviceEvents` 和相关测试，保留通用课程目标、靶标和其他比赛事件。`special_slot.rs` 仅由旧服务引用，可随独立技能资料一起归档。
4. [路线事件生产者](../crates/rules/src/scenario_ai/actor.rs)在队友过点时入队，队列上限 64。[取出事件](../crates/rules/src/scenario_ai/mod.rs)的唯一非测试调用在旧 `roads_step`。删掉消费者时同步处理生产者，保留独立加速、AI 驾驶和房间地雷落点计算。切勿整块删除 `scenario_ai` 或 `lesson`。
5. 退役后重新验证房间与剧情比赛、地图碰撞、课程目标、回放和重试。删除旧服务专属断言前，先检查正式测试能否单独捕捉库存时序、同帧发奖、叠盾、爆炸迟入和错误目标。区分不再运行的旧用例与实际通过的正式测试。

### 找回当时的实现

在仓库根目录运行以下只读命令，前提是本地保留该提交历史。课程测试位于 `tests.rs`，服务规则向量位于 `golden_vectors.rs`，事件向量位于 `tests/authority_vectors.rs`。

```sh
base=3f461a4d861db3c5d078513e48c5b380ec963434
service=crates/rules/src/story_item_authority
git ls-tree -r --name-only "$base" -- "$service"
git show "$base:$service/enchant_rules.rs"
git show "$base:$service/tests.rs" | grep -n 'p3563_'
git show "$base:$service/tests/authority_vectors.rs" | grep -n '^fn synthetic_'
```
