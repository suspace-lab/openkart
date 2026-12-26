# OpenKart 故事模式设计与实测范围

## 从选关到结束

1. CLI 的 `--story play` 读取章节和关卡 ID。也可以直接传入 `--story 章节:关卡:难度`，默认难度为 0。两条路径共用同一个比赛入口。类型 1、3、15 依赖多人比赛统计，没有独立赛道。
2. RacePack 读取客户端关卡、车辆、角色、圈数和对手。故事模式复用计时赛驾驶物理，关闭个人纪录读写。关卡指定的 KSV 是只读的比赛对手。计时赛原有的影子功能保持独立。
3. Mission 只保留本局目标、时限和判定状态。每帧读取真实车辆位置、过线、碰撞、检查点和对手状态。先检查是否超时，再处理检查点加时。追逐需要先落后再超过对手。逃脱时若已被赶超，优先判负。
4. 结束时输出 passed、reason、finish_ms 等数据。passed 为空表示没有得出胜负。退出后不保留故事状态。批量运行只复用资源，每关都重新创建比赛。

## 自动驾驶

参考 WebKart 的 tools/headless-outcomes.mjs 和 tools/automation/driver.mjs。测试固定 12 种玩法，其中 AI 类型 34、35 分开，共 13 组。计时首关无时限，不操作时替换为有时限的第 2 关。

每 100 毫秒根据赛道近点、远点和弯曲程度调整方向、油门和刹车。卡住时倒车 1.2 秒，每秒尝试使用道具。只发送普通按键，不改速度、位置、目标或判定。驾驶员不会针对特定目标规划路线。超时、判负、测试帧数耗尽分别记录。

## 模拟通关

`--story chapter1:8:0` 直接启动关卡。`--story play` 只在终端询问章节和关卡，自动回归使用直接 ID。模拟输入仅在 Rust 测试目标中编译，正式游戏没有强制通关开关。

- 不操作和普通自动驾驶使用 CLI。前者检查判负条件，后者只使用驾驶按键。
- `--scripted` 加载原关卡并进入比赛计时，再通过模拟观测验证通关。追逐先落后再反超，逃脱使用录像车位置计算距离。检查点按赛道编号触发，测速用目标值测试临界速度。攻击任务靠拾取或初始弹药发射，等待命中后核对实际销毁数量。寻宝先停错圈，再到正确位置验证 4500 毫秒边界。
- 需要冲线的关卡模拟最后一圈结束。AI 和录像对手实际加载，但模拟冲线不覆盖整局对手表现。淘汰赛模拟存活到最后一圈，不代表已验证每一轮的全部淘汰顺序。
- `--scripted --all` 逐条运行可解析的驾驶任务。另有独立测试在缺少原赛道时借用 village_R01 的几何数据，只验证规则，标记 RULE_ONLY。正式 CLI 不替换赛道，缺少原赛道时会列出任务和缺失的文件，严格全量检查返回非零退出码。

## 适配与限制

- 道具任务沿用装车时的车型登记。旧表没有引擎代际时，按关卡指定车号核对模型。共用模型的多个车号仍保留各自的道具配置。关卡要求的速度档必须由当前目录支持。
- 受击奖励先处理地区和模式覆盖。旧表把概率字段写作 `probabiliity` 且数值为 100 时可读。其他错拼值若影响本局可用道具和参赛车辆，会在装车时报告车号和道具。正确拼写的零值仍可取消奖励。

- 每圈检查点数量来自实际路面。限时任务的可用加时次数不能超过实际门数乘以圈数。gold_S01 两圈共十个门，配置多出一个加时值，实测十个门总计加时 133 秒。测速任务必须满足全部指定速度，最后一个目标完成时立即判定。

- 反向赛道使用基础目录中的 track_rvs.1s。pirate_R02_sn05 的八个门编号为 1 至 7 和 9，任务按经过顺序把第 9 号当作第八个门。物理保留原标签。
- 类型 35 读取已校验的 KAP 路线，坐标通过引擎的数值数组接口传递。mecha_1 第 6、8 关指定的录像标记为 village_I01，关卡为 village_I08。仅对这两关允许该组合。起点和方向一致，全程轨迹尚未比对。
- village_C114 的三个 devil 事件由宿主处理。按资源中的延迟和持续时间反转转向，结束后恢复按键。尚未核对原版演出。
- maple_S02 的八个红圈使用同一贴图，配置未指定目标。当前每局随机选择一个，按三维距离不超过 13 判定圈内。最后一次圈外采样后超过 1000 毫秒进入倒数状态，1500 毫秒开始播放 3count，超过 4500 毫秒通过。离开目标圈会重置计时。该选择规则仍需和原版核对。xyy_I01、xyy_R01、village_R07 缺少可加载赛道。
- 车辆能力、特殊道具、AI 策略、受击时序、动画和气球轨迹仍缺原版逐帧比对。测试不覆盖剧情过场和图形选关界面。

## 复跑

先将环境变量 `OPENKART_P3563_DATA` 设为本机 P3563 数据包的 `Data` 目录并导出。

```sh
cargo build -p openkart-cli
python3 tools/check-story.py target/debug/openkart "$OPENKART_P3563_DATA"
python3 tools/check-story.py target/debug/openkart "$OPENKART_P3563_DATA" --all
python3 tools/check-story.py target/debug/openkart "$OPENKART_P3563_DATA" --scripted
python3 tools/check-story.py target/debug/openkart "$OPENKART_P3563_DATA" --scripted --all
cargo test -p openkart-race-host --features desktop --lib story_p3563_pack -- --ignored
cargo test -p openkart-race-host -p openkart-race-engine -p openkart-simulation -p openkart-rules -p openkart-resources -p openkart-cli --features desktop --lib --no-fail-fast
```

默认脚本要求不操作时判负原因匹配、自动驾驶实际判定数据自洽、直接指定关卡的样本完成两圈并通过。加上 --all 后会继续检查每个驾驶条目是否进入比赛计时。缺少资源或无法启动会让检查返回非零状态。
