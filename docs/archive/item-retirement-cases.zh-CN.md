# A9.3 旧剧情道具服务的 96 条独测用例

核对基准为 `88970ac9979c768a7eb4c8744078886c3433a6b4`。这份索引配合[退役清单](item-retirement-audit.zh-CN.md#a93-旧服务整体删除清单)和[权威清单](../engine/item-authority.zh-CN.md#a84-合成向量去向清单)使用。仅记录基准时**尚无核心测试直接验证该 ID** 的 96 条。其他 82 条已有核心断言。正式规则以 P3563 为准。

**A9.4 已退役旧服务。** 下表 96 条仅归档，旧测试和完整实现可按[基准提交找回](item-retirement-audit.zh-CN.md#找回当时的实现)。

每个 ID 在下表只出现一次。按 ID 在[原始向量](../../crates/rules/tests/fixtures/classic-item-authority-vectors.json)查完整输入、抽值、时间和预期，按编号在[合成参数](../../crates/rules/tests/fixtures/synthetic-item-rules.json)查表。文中时间均为毫秒，编号对照[道具图标](../../crates/rules/src/race_items/identity.rs)。合成预期只能说明旧服务做过什么。涉及原版玩法时仍需另核实资源和正式调用。

## 复用现有实现的 50 条

正式核心已有对应行为。表中列出的正式测试验证各自的输入，未逐条重放这 50 个 ID。退役时保留这些输入供对照，旧事件名、随机种子、金额和时间不能直接作为正式断言。

### 抽取权重和碰箱

`equipment.cubeWeight` 24 条。每行按 ID 顺序列出旧表的四个输出。保留首值、首段末值、下一段首值和末值，检查边界等号。[Draws::choose](../../crates/rules/src/race_items/draw.rs)按池长抽取，房间个人和组队选 `indi2`、`team2`，另有领跑者档。旧三档各 100 的合成权重不足以推导正式池的内容和顺序。

| 用例 ID | 旧输出道具编号 |
| --- | --- |
| `individual-highrank-draw-0`、`individual-highrank-draw-46`、`individual-highrank-draw-47`、`individual-highrank-draw-99` | 0、0、8、10 |
| `individual-midrank-draw-0`、`individual-midrank-draw-26`、`individual-midrank-draw-27`、`individual-midrank-draw-99` | 7、7、4、3 |
| `individual-lowrank-draw-0`、`individual-lowrank-draw-15`、`individual-lowrank-draw-16`、`individual-lowrank-draw-99` | 4、4、5、2 |
| `team-highrank-draw-0`、`team-highrank-draw-53`、`team-highrank-draw-54`、`team-highrank-draw-99` | 0、0、8、10 |
| `team-midrank-draw-0`、`team-midrank-draw-28`、`team-midrank-draw-29`、`team-midrank-draw-99` | 7、7、4、13 |
| `team-lowrank-draw-0`、`team-lowrank-draw-12`、`team-lowrank-draw-13`、`team-lowrank-draw-99` | 4、4、5、12 |

`cubeCollect` 5 条。[rank_groups](../../crates/rules/src/race_items/draw.rs)核对非领跑者距离分档，[库存测试](../../crates/rules/src/race_items/tests/inventory.rs)核对满槽接触与是否转让。保留旧抽值作边界样本。

| 用例 ID | 核对点 |
| --- | --- |
| `collect-team-high-rank-at-gap-299` | 299 仍在高档，组队抽 54 得 8 |
| `collect-team-mid-rank-at-gap-300` | 300 进入中档，组队抽 29 得 4 |
| `collect-individual-mid-rank-at-gap-499` | 499 仍在中档，个人抽 26 得 7 |
| `collect-team-low-rank-at-gap-500` | 500 进入低档，组队抽 99 得 12 |
| `collect-full-inventory-eats-cube-without-drawing` | 两次满槽均消箱，不抽取道具。正式入口不为此发 Pickup |

### 装备防御

`equipment.defend` 7 条。正式 [blocked 与 hit](../../crates/rules/src/race_items/mod.rs)分阶段处理。参照[宿主装配](../../crates/race-host/src/item_tables.rs)、[恶魔规则](../../crates/rules/src/race_items/devil.rs)及[实包测试](../../crates/race-host/src/item_media/sweep.rs)中的 `pack_pet_contact_defenses` 和 `banana_resistance_uses_the_receivers_eat_effect_unless_protected`。

| 用例 ID | 核对点 |
| --- | --- |
| `pet-waterfly-priority` | 抽 25 时宠物先挡住水苍蝇。保留旧 SpecialShield 标签仅供事件对照 |
| `waterfly-pet-falls-through-to-water-angel` | 抽 26 时宠物未挡，旧表再抽 99 命中赛车水天使。正式还需经过接触防御，抽取次数分开核对 |
| `standard-banana-chance-boundary` | 普通香蕉抽值等于概率 56 时未抵抗 |
| `ice-banana-protection` | 冰主题抽 99 仍能吃掉香蕉。正式装配取普通与冰面概率的较高值 |
| `ice-banana-ordinary-track` | 普通赛道无冰面加成，旧用例没有抽值。正式验证移除加成，不能据此要求同一随机序列 |
| `devil-resistance` | 2 号恶魔，赛车先抵抗，旧响应 Escape |
| `reverse-devil-resistance` | 38 号 newDevil 同样先判赛车。与旧 23 号分开 |

### 施放和瞄准

`timedCast` 9 条。[保护测试](../../crates/rules/src/race_items/tests/protection.rs)覆盖消耗顺序、重复施放和并行接收者，[恶魔测试](../../crates/rules/src/race_items/devil.rs)覆盖生效时机、赛车与宠物优先级、普通盾和特殊盾。11 号是 angel，和赛车参数 waterAngel 分开。

| 用例 ID | 核对点 |
| --- | --- |
| `shield-cast`、`super-shield-cast` | 10、18 号给自己登记单次防护。保留各自的使用与到期窗口 |
| `gold-shield-cast` | 36 号金盾持续生效，不能套用单次盾消耗规则 |
| `water-angel-individual-cast`、`water-angel-team-cast` | 个人只给自己，组队还给符合条件的队友。正式按接收者分别计时 |
| `water-angel-excludes-finished-racers` | 旧名单去掉完赛车。正式按 active 和敌我关系筛选，完赛到 active 的映射需在宿主场景验证 |
| `devil-original-cast`、`devil-regional-cast` | 2、38 号对敌，旧样例 1500 施放、2500 命中。正式取已装配的生效时间 |
| `devil-ordinary-shield-stays` | 2 号命中后 10 号盾仍在。正式有专门的恶魔防护顺序 |

`magnetAim` 5 条。[选敌与槽位推进](../../crates/rules/src/race_items/mod.rs)使用 `aim_at`、`target` 和 `held_item`。对照[库存测试](../../crates/rules/src/race_items/tests/inventory.rs)中的 `aimed_slot_survives_pickups_without_rotating_or_reusing_the_shot` 和[牵引测试](../../crates/rules/src/race_items/tests/projectiles.rs)。旧请求带目标 ID，正式根据车辆状态和姿态选敌。

| 用例 ID | 核对点 |
| --- | --- |
| `magnet-aim-and-release` | 按住时移出首槽，释放只发一枚，保留后续盾 |
| `magnet-aim-cancel` | 取消清除持有状态，不发弹，后续盾仍在 |
| `magnet-release-without-target`、`magnet-cannot-target-own-kart` | 无目标和指定自己都不命中。正式从候选集中排除自己，失手仍可能触发发射奖励 |
| `magnet-single-use-keeps-next-slot` | 直接使用只消耗磁铁，不能重复弹出下一槽 |

## 归档差异与独有规则的 46 条

保留输入、旧结论及对应实现位置。遇到缺失的施放来源、数值或弹种时，优先从基准提交取回旧逻辑再核对 P3563。不要为了复现旧事件协议而维持第二个比赛入口。

### 技能与防护

`specialSlot` 8 条。基准 `Owner::cast_special_kit`、`special_slot.rs` 及 `synthetic_special_slot_casts_and_resolves_in_story_authority` 一起保存。下列套件在 1000 请求，命中时刻来自合成表。正式核心有特殊盾判定，未找到完整的套件施放来源。

| 用例 ID | 保留的旧结论 |
| --- | --- |
| `special-shield-protects-on-cast` | 技能 1 立即给自己登记 40 号防护，至 6700 |
| `dynamite-targets-unfinished-npcs-in-roster-order` | 技能 2 排除完赛者，按 npc-b、npc-a 顺序，4150 命中 |
| `hammer-honors-use-and-set` | 技能 3 累加 Use 与 Set，4080 命中 |
| `super-magnet-resolves-at-its-authored-deadline` | 技能 4 在 4230 结算，保留技能编号与普通磁铁的区别 |
| `silence-is-an-independent-skill` | 技能 5 在 4270 结算，独立于常规物品槽 |
| `no-charge-for-an-empty-target-list`、`empty-kit`、`press-is-pet-only` | 无目标、零库存、技能 6 只许宠物使用。三种情况均不扣库存、不新增投射物或防护 |

`equipment.defend` 2 条和 `timedCast` 5 条。以[编号表](../../crates/rules/src/race_items/identity.rs)和 [Item 定义](../../crates/rules/src/race_items/mod.rs)分别核对。图标存在不能证明能在比赛施放。

| 用例 ID | 保留的旧结论 |
| --- | --- |
| `water-angel-self-bomb-affect` | 29 号滚动感染弹，旧水天使判定仍进 Affect。正式缺该弹种 |
| `pet-rolling-bomb` | 名称易误导，实际是 37 号水地雷。旧表查宠物水炸弹抵抗，正式宠物分支未包含水地雷 |
| `devil-reverse-cast`、`devil-super-shield-stays` | 23 号 drmad 可命中，18 号盾保留。正式缺 23 号施放 |
| `devil-independent-shield-blocks` | 40 号盾挡住 38 号，盾仍在 |
| `devil-independent-shield-priority` | 10 和 40 并存时，2 号被 40 挡住，两盾均保留 |
| `devil-kart-escape-before-independent-shield` | 23 号先由赛车 Escape，保留 10 和 40。两个归档条件重合只计一次 |

`protection` 4 条。基准 `State::protect/defend` 按玩家和实例登记。正式已有[盾的登记、消耗及到期规则](../../crates/rules/src/race_items/tests/protection.rs)，保留事件编号相关差异。

| 用例 ID | 保留的旧结论 |
| --- | --- |
| `single-use-shields-before-angel` | 先后消耗 10、18，再由天使防护 |
| `independent-and-devil-state-special-only` | 独立攻击和恶魔只查特殊盾，普通接触仍可消耗 10 |
| `expiry-is-exclusive-and-duplicate-registration-keeps-earliest` | 重复登记不续期，到期当刻失效 |
| `distinct-participants-may-own-the-same-instance-number` | 不同玩家可共享实例号，不能全局去重 |

### 警笛、库存锁与 EMP

`siren` 和 `sirenContact` 各 3 条。基准 `siren_enter/siren_update` 与接触事件一起看。正式[警笛接触](../../crates/rules/src/race_items/tests/defense.rs)检查车身、恢复和防御，警笛自身不消耗普通盾。

| 用例 ID | 保留的旧结论 |
| --- | --- |
| `siren-exclusive-expiry` | 1000 开始，5999 可用，6000 到期 |
| `older-overlap-cast-disables-current-owner`、`siren-timers-are-scoped-by-owner` | 较早实例到期可能关闭同车较新的实例，车与车之间独立 |
| `siren-touching-boxes-and-affect-reentry` | 接触盒边界和恢复后重入，1000、3000、5999 均可命中 |
| `siren-consumes-shield-before-same-tick-hit` | 1100 第一次被盾挡住，同刻第二次命中 |
| `siren-gold-shield-persists-until-expiration` | 金盾 4999 仍挡住，5000 命中 |

`inventoryLock` 6 条。基准 `State::lock/blocked` 按实例保存，期限按 `now + life − 2000` 计算。正式 [apply_hit](../../crates/rules/src/race_items/mod.rs)按受击和后续时长取最晚解锁步。

| 用例 ID | 保留的旧结论 |
| --- | --- |
| `infected-item-27-finite-inventory-lock`、`infected-item-28-finite-inventory-lock` | 感染弹和定时感染弹，1000 起锁，6000 解锁 |
| `infected-item-29-finite-inventory-lock`、`infected-item-44-finite-inventory-lock` | 滚动感染弹和南瓜弹沿用同一窗口。正式 44 是南瓜弹，29 缺弹种 |
| `inventory-lock-earliest-instance-exits-independently` | 27 与 44 重叠，6000 仍锁，7000 解锁 |
| `ordinary-water-bomb-has-no-post-affect-lock` | 9 号普通水炸弹无该附加锁 |

`ufoCancel` 4 条。旧 `cancel_ufo` 按接收者清待命中列表、区域源与子效果。正式 [ClearUfo](../../crates/simulation/src/race_driver/reactions.rs) 与[区域飞碟测试](../../crates/rules/src/race_items/tests/area_effects.rs)区分解除普通拖拽和区域继续生效。

| 用例 ID | 保留的旧结论 |
| --- | --- |
| `emp-match-receiver-not-caster` | 清指定接收者，保留此人发给其他车的效果 |
| `emp-clears-multiple-receivers` | 同时清多人，忽略不存在的接收者 |
| `emp-empty-target-list`、`emp-missing-ufo-state` | 空目标与无飞碟状态均可安全处理 |

### 地图与滚动弹体

`mapContact` 7 条。旧 `map-contact` 保存地图序号、场景位置、阶段和再次可用时刻。正式[地图模拟](../../crates/simulation/src/race_driver/maps.rs)的力场量水平距离，旧服务量三维距离。下表时间是样例中的绝对 ready 值。

| 用例 ID | 保留的旧结论 |
| --- | --- |
| `wind-map-contact`、`wind-contact-at-inclusive-radius` | 力场接触，包含距离恰为 8 的边界，命中后 4500 可用 |
| `wind-shield-immediate-disappear`、`wind-equipped-immunity` | 10 号盾和赛车 Eat 均能挡住，4000 可用。地图力场跳过吃道具的金币机会 |
| `mine-contact-and-after-boost` | 地雷命中及后续加速阶段，5500 可用 |
| `mine-equipped-defense-after-coin-check`、`mine-eating-rewards-bonus-card` | 先查奖励再判抵抗，两者均可产生 Eat，后者另获 6 金币，4000 可用。金额规则已[独立验证](../engine/item-authority.zh-CN.md#a923-金币奖励) |

`blastWindows` 4 条。基准 `RollingSource::read`、`request_modern` 与 `modern/flight.rs` 只验证输入和终点窗口。[原始约束](item-retirement-audit.zh-CN.md#保留差异和独有玩法)列出姿态容差和距离公式。正式[爆炸测试](../../crates/rules/src/race_items/tests/area_effects.rs)明确跳过 19、22、29。

| 用例 ID | 保留的旧结论 |
| --- | --- |
| `rolling-water-late-contacts`、`rolling-cola-late-contacts`、`rolling-infected-late-contacts` | 19、22、29 的终点窗口允许迟入，同车去重，4000 到期。样例未提供连续滚动算法 |
| `rolling-simultaneous-contacts-follow-roster` | 19 号同刻接触按名单处理，3001 不重复命中 |

## 复核方式

在仓库根目录执行。按合成表的字段独立筛出 50 条复用和 46 条归档，再对照上表的 ID，检查漏项、重复和误分。此检查验证清单归属。行为断言由[退役清单](item-retirement-audit.zh-CN.md#a93-旧服务整体删除清单)列出的测试运行。

```python
import json, re
from pathlib import Path

cases = json.loads(Path("crates/rules/tests/fixtures/classic-item-authority-vectors.json").read_text())
index = Path("docs/archive/item-retirement-cases.zh-CN.md").read_text()
reuse, archive = index.split("## 归档差异与独有规则的 46 条", 1)
def listed(text):
    return re.findall(r"`([a-z0-9-]+)`", "\n".join(
        line.split("|")[1] for line in text.splitlines() if line.startswith("| `")))

def ids(group, keep=lambda row: True):
    return [row["id"] for row in cases[group] if keep(row)]

r = ids("equipment", lambda x: x["operation"] == "cubeWeight" or
        (x["operation"] == "defend" and x["item"] in (2, 4, 8, 38)))
r += ids("cubeCollect", lambda x: "-at-gap-" in x["id"] or x["id"].startswith("collect-full-"))
r += ids("timedCast", lambda x: x["item"] in (10, 18, 36, 11) or
         (x["item"] in (2, 38) and 40 not in x["protections"]))
r += ids("magnetAim")
a = ids("equipment", lambda x: x["operation"] == "defend" and x["item"] in (29, 37))
a += ids("timedCast", lambda x: x["item"] == 23 or 40 in x["protections"])
a += ids("blastWindows", lambda x: x["item"] in (19, 22, 29))
for g in ("specialSlot", "protection", "siren", "sirenContact", "inventoryLock", "ufoCancel", "mapContact"):
    a += ids(g)
assert (len(r), len(a), len(set(r + a))) == (50, 46, 96)
assert sorted(listed(reuse)) == sorted(r)
assert sorted(listed(archive)) == sorted(a)

# 独立列出核心断言使用的 ID，确保与以上 96 条恰好互补。
core = set()
for g in ("ufoRadius", "areaContact", "groundContact", "enchant"):
    core.update(ids(g))
core.update(ids("equipment", lambda x: x["operation"] in
    ("acquire", "firedGift", "firingGift", "mine", "forceZone", "coin") or
    x["id"] in ("kart-dual-rocket-priority", "pet-rocket-protection", "pet-rocket-boundary")))
core.update(ids("cubeCollect", lambda x: x["id"].startswith(("collect-rolled-", "collect-grove-", "collect-kart-"))))
core.update(ids("timedCast", lambda x: x["item"] == 3))
core.update(ids("blastWindows", lambda x: x["item"] in (9, 13, 20, 21, 27, 28, 34, 35, 37, 44)))
all_ids = [name for g in cases if g != "schema" for name in ids(g)]
assert len(all_ids) == len(set(all_ids)) == 178 and len(core) == 82
assert set(all_ids) - core == set(r + a)
print("核对通过，核心 82 条，复用 50 条，归档 46 条")
```
