# 桌面单人车辆参数接线检查

这组检查覆盖桌面单人计时赛和无限氮气使用的车辆参数。数值来源包括 BodyParam、速度基准、车型映射和车辆碰撞外形。道具槽、道具赛起步加速、动物氮气、超级道具、队伍氮气和扩展道具恢复不属于这两个模式；它们在参数覆盖表中按原因明确标为忽略。

## 三层检查

1. **运行时结构完整性。** `KartRuntimeParameters` 在写入模拟器前完整解构，不使用 `..`；碰撞外形和车型映射也有独立的类型化结构。新增字段若未显式接入或说明处理方式，会在编译期暴露。
2. **来源字段清单。** `parameter_wiring.rs` 为 P872、P1141/P1616、P2626 的已提交参数快照，以及速度基准字段记录 `Parsed`、`Ignored` 或待处理状态。测试会拒绝未知字段和未登记的速度基准列，并检查原始拼写别名（例如 `DriftGaguePreservePercent`）有解析入口。当前清单没有待处理字段。
3. **单字段灵敏度。** 桌面无头 Kart 内核测试每次只改变一个已接入字段，并要求对应输出发生变化；碰撞尺寸另行检查最终碰撞盒。抗撞和尾流字段还会通过配对车辆场景检查，因为它们的效果需要发生车辆接触或跟车事件。

## 抗撞与尾流的触发条件

每辆车的普通抗撞和充能抗撞参数写入该车的 peer-driving 配置，两辆车发生接触时由碰撞响应读取。尾流的持续时间和倍率也随车装载。当前[尾流受力测试](../../crates/race-engine/src/race/slipstream.rs)提供合成前车轨迹，将[规则核心](../../crates/rules/src/slipstream.rs)的倍率写入测试车，核对进入和离开加速期的纵向力。[四种多人比赛的实包测试](../../crates/race-host/src/world_session/authority/m2_authority.rs)另行验证正式同场推进中的加速、结束和冷却。详见[驾驶清单](../engine/driving-authority.zh-CN.md)。

## 复跑

以下命令运行合成场景检查，不需要本地资源包：

```sh
cargo test -p openkart-race-host --features desktop every_connected_body_field_has_a_sensitive_headless_scenario -- --nocapture
cargo test -p openkart-race-host --features desktop authored_collision_extents_change_the_fixed_collision_box -- --nocapture
cargo test -p openkart-race-host --features desktop per_kart_host_binds_peer_parameters_and_neutral_defaults -- --nocapture
cargo test -p openkart-race-engine --features desktop per_kart_collision_balances_change_the_pair_impulse -- --nocapture
cargo test -p openkart-rules --lib slipstream::
cargo test -p openkart-race-engine --features desktop per_kart_draft_changes_longitudinal_force_only_inside_burst -- --nocapture
cargo test -p openkart-resources parameter_wiring -- --nocapture
```

装备和改装、赛道、车辆资源的资源包扫描使用本地 `Data` 目录，通过 `OPENKART_TEST_*_DATA` 环境变量选择输入。各扫描的完整命令、报告路径和可选过滤项见[装备与改装扫描](../gameplay/race-equipment.md)、[赛道扫描](track-sweep.md)和[开发指南](../development.md)。
