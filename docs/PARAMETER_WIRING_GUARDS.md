# 桌面单人车辆参数防漏接

这套普通 `cargo test` 检查桌面单人计时赛和无限氮气中的车辆驾驶参数。团队气槽、道具槽、道具起步／加速、动物氮气、超级道具、队伍氮气和扩展道具恢复按范围排除，并在 `parameter_wiring.rs` 给出原因。仓库只使用现有的 clean-room 表快照，不加入私有原始资源。

## 三层覆盖

1. **编译期映射门槛：73 个字段。** `KartRuntimeParameters` 的 69 个字段在 `write_kart_driving_parameters` 中逐项完整解构；另有 `CollisionFootprintParameters` 的 2 个碰撞外形字段和 `KartMappedDrivingParameters` 的 2 个车型映射字段。解构不使用 `..`，新增成员必须被接入或以有原因的局部绑定明确排除。
2. **原版字段清单：48 个 BodyParam 字段 + 25 个速度基准列。** 测试从 P872、P1141/P1616、P2626 的仓库 JSON 快照收集 48 个实际字段，并扫描全部 25 个速度基准列；未知字段失败。三个 `add*` 速度基准列明确列为范围外字段。覆盖表还登记审计报告中未出现在这些快照里的 23 个驾驶字段，包括双喷车型位、赋能字段、车型映射和 P3563 碰撞尺寸。
3. **灵敏度：58 个运行时参数场景 + 2 个碰撞尺寸场景。** 每个场景从相同的参数行开始，只改变一个值，再执行固定输入的无头 Kart 内核；包括加速、滑行、倒车、抓地／滑移制动、转向、起漂、漂移集气、氮气、瞬加、墙撞补气、双喷分类及碰撞盒。已接通字段都有敏感场景，相关输出不变则测试失败。抗撞和尾流待消费端合入后再加入双车碰撞及跟车场景。

## 当前待合入项

清单已对齐先合入的 `fix/param-field-wiring@1838ab0`：`startForwardAccelSpeed`、`footprintExtent0`、`footprintExtent1` 标为已接通，并分别有起步和碰撞盒灵敏度场景。本分支必须在该修复之后合入。当前清单剩 3 个 `RepairPending` 项：`antiCollideBalance`、`chargeAntiCollideBalance`、`draftMulAccelFactor`，由 `fix/per-kart-driving-wiring` 添加最终消费者。

合入 `fix/per-kart-driving-wiring` 后，删除 `BODY_PARAM_FIELD_COVERAGE` 中 anti／chargeAnti／draft 三条修复中标记，把 `write_kart_driving_parameters` 解构里的 `_repair_pending_anti_collide`、`_repair_pending_charge_anti_collide`、`_repair_pending_draft` 改为真实写入，并把待修数量断言从 3 改为 0。改动位于 `crates/resources/src/parameter_wiring.rs` 和 `crates/runtime/src/host/bootstrap.rs`。

审计首轮除抗撞和尾流外，还发现 `DriftGaguePreservePercent` 的原始大写 D 键未读、`steerLeanFactor` 的基准分量被固定值覆盖、起步力未随改装重算、P3563 两个碰撞外形字段缺失，以及 `dualBoosterSetAuto` 未进入 Kart。漂移保气、转向倾斜和双喷车型位在本分支接通；起步重算和 P3563 尺寸来源由 `fix/param-field-wiring@1838ab0` 修复，本分支为它们提供灵敏度保护。

## 复跑

```sh
cargo check -p openkart-runtime
cargo test -p openkart-runtime every_connected_body_field_has_a_sensitive_headless_scenario -- --nocapture
cargo test -p openkart-runtime authored_collision_extents_change_the_fixed_collision_box -- --nocapture
cargo test -p openkart-resources parameter_wiring -- --nocapture
cargo test -p openkart-resources authored_attribute_aliases_and_baseline_fields_reach_the_spec -- --nocapture
```
