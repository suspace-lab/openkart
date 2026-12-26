# 接入方式与兼容性

[English](public-api.md) · [兼容检查](../testing/compatibility.md) · [架构](../architecture.md)

下表列出常见任务及其接入入口。运行比赛时通过 `--client` 指定本地
`Data` 目录，参见 [README](../../README.zh-CN.md)。

## 怎么选入口

| 想做的事 | 推荐入口 | 需要注意 |
|---|---|---|
| 启动比赛、查询资源、修改配置和档案 | [CLI](../cli/reference.md) 的 `run`、`schema` 和 `api` | 按命令发现能力。文件更新沿用 revision 检查，冲突时重读 |
| 记录比赛起止、绘制仪表 | [会话](session.zh-CN.md) 的 `--events-v1` | 只关心起止选 `lifecycle`，驾驶数据选 `drive`。HUD 和按键变化按需订阅 |
| 接入控制器 | 确定性步进用 [RL](rl-env.md) 的 `Action`。实时外部驾驶用会话控制与输入通道 | 后者仍是实验性能力。需要事件、控制、输入各自的端点，遵守焦点和比赛轮次约束 |
| 查看或分析回放 | `replay play`、`api replay inspect`、`api replay sample` | 用明确时刻采样。遥测会合并事件，无法据此还原每一步输入 |
| 接收实时画面 | [预览](preview.zh-CN.md) 的 `--preview-v1` | 单独传输图像。收到首帧后才能确认后端可用，用完按协议释放。允许只保留事件 |
| 训练、批量模拟 | [Rust 示例](../../crates/rl/README.md)、[C 头文件](../../crates/rl-ffi/openkart_rl.h)、[Python](rl-env.md) | 只需 CPU 时单独依赖 `openkart-rl` 或构建 FFI。静态和动态赛道共用步进入口 |

先在目标机器上运行以下命令。发现接口无需资源包。

```sh
openkart schema --json
openkart schema --command session --json
openkart schema --protocol openkart.hud/1 --json
```

查看索引的 `protocol`。标为 `openkart.cli/1` 的命令使用机器协议，成功读 stdout，失败结合退出码和 stderr 的结构化错误。标为 `legacy` 的命令保留各自的输出约定。机器调用应读取结构化协议；帮助文本、翻译和日志属于显示内容，格式可能变化。事件为可选时可回退到普通 `run`。需要外部控制的应用在所需通道不可用时应返回错误，不启动比赛。

## 原生比赛窗口

`Race::add_local_driver` 注册另一套本地按键。`Race::follow_field` 接收桌面端的
`session::feed::RaceFeed`，负责启动数据源、提交按键与复位、轮询 `FieldUpdate`。
数据源须满足 `Send + Sync + 'static`，以保留比赛对象的跨线程能力。
每次更新都带完整车手名单，观战端没有输入席位。收据按出发位列出正式名次。
接入步骤见[直连比赛](../../crates/direct/README.zh-CN.md)。

`RolloutFrame` 新增时钟、倒计时、相机和路面法线等显示数据。Rust 部分字段初始化可用
`..Default::default()`。直接构造 `Summary` 时需补充 `ranks` 和 `team_scores`。
没有对应赛果时，JSON 摘要省略这些字段。训练观测宽度保持不变。

升级直接使用内部类型的 Rust 调用方时，请检查以下变化。

- 现有 `openkart_runtime::host::RaceEngine` 适配器可保留单人实现。普通多车批处理
  需要 `race_attach_drivers` 和 `race_peer_inputs`。远端投影消费权威
  `RolloutFrame`；适配器需要从引擎读取这些帧时实现 `race_driver_frames`。桌面本地有
  多名人类车手时，还会在挂载后调用 `race_enable_car_contact` 开启车辆接触；远端房间
  不通过这条本地人类车手路径开启接触。这些内部适配操作默认返回不支持的错误。
- `openkart_cli::RunArgs` 新增 `local_player`、`connect`、`invite`、`pin` 和
  `rules`。使用 `..Default::default()` 可保持这些选项关闭。
- `openkart_direct::transport::Hello` 新增 `predict_grid` 和 `render_grid`，
  分别请求已采用的输入和全员画面。普通自动驾驶客户端将两项均设为 `false`。
  未请求全员画面时，将 `NetworkSnapshot::frames` 初始化为空向量。
- 穷举匹配 `Reliable` 时须处理新增的 `Applied`，其中按发车位排列该步已采用的输入。
  直连两端使用同版本程序，跨版本协议兼容性尚未验证。

## 稳定性范围

[共享竞速世界架构](../engine/multiplayer.zh-CN.md)列出了已实现的共享世界、直连协议及后续目标。相关 Rust 类型和网络参数仍属内部实现，直连房间请使用匹配版本。

- **稳定**。保留已记录的命令语义、旧参数和退出码。机器协议、`openkart.session/1`、`openkart.drive/1`、`openkart.hud/1`、`openkart.edges/1` 和 C ABI 按各自的主版本兼容。预览 v1 保留帧与释放消息的布局，具体平台能力另行探测。
- **实验性**。`openkart.wheels/1`、`openkart.control/1`、`openkart.input/1`、无窗口托管比赛和 DX12 预览仍可能调整。即使名称带有版本号，也要检查对应的 `stability` 和平台文档。固定所测版本，并准备关闭可选功能。
- **内部实现**。直接依赖 `race-core`、`race-engine`、`race-host`、物理与规则模块、资源解码、回放解析、原生 UI、HUD、Bevy World、渲染图、GPU 句柄和诊断开关都需要跟随源码适配。稳定性承诺适用于已文档化接口；Rust 的 `pub` 和通配重导出不会改变内部实现的状态。现阶段没有通用插件 ABI、自制赛道加载协议或可替换的物理后端。

### Rust、C 和 Python

Rust 使用同一标签或提交下的依赖。5.x 维护下列已记录调用的源码兼容性，升级时重新编译。Rust 对象布局和动态链接不在承诺范围内。

- `openkart-rl` 的 `PreparedRace::load`、`RaceOptions`、`Region`、`Env`、`VecEnv`、`Batch`、`Action`、`Observation`、`Status`、`Step`、`Snapshot` 和步进、重置、快照操作。快照仅可在原环境按支持条件恢复。动态赛道无法快照时，重放输入前缀。
- 保留 `openkart-runtime` 的比赛加载、桌面与无头运行、`PreparedRace::session/rollout`、`NativeSession`、`HeadlessSession`、`InputEdge`、`action` 和 `session` 中的驾驶类型。保留与 `openkart-renderer` 的 `HeadlessRaceHost`、`RolloutFrame` 类型一致性及已有资源读取入口。两个旧包启用桌面依赖。[外部调用示例](../../tools/compat/client.rs)展示跨包使用。已提交的帧遇到交付错误时，按错误指示调用 `retry_delivery`，不要重新发送输入。
- C 通过 `okrl_v1_describe`、Python 通过 `describe()` 检查 ABI、动作位、观测宽度、特征与奖励版本。保留 `okrl_v1_*` 的签名、操作编号、缓冲区单位和线程归属，以及 Python `Env` 的调用和返回布局。每步 16 ms，原始行 48 + 7 个 float32，策略行 40 + 40 + 6。列顺序见 [RL 文档](rl-env.md)。宽度相同也要核对策略版本。

## 变更和迁移

1. 同一协议主版本允许增加可选输出。读取方忽略未知输出字段和会话事件，写入方只发送目标版本支持的字段。不要重用已有动作位、操作编号或列。字段改义、单位变化和新增必填输入都需要新主版本或新接口。
2. 移除稳定入口前先提供替代用法，在文档和发布说明标明废弃版本、迁移示例和计划移除版本。保留旧入口到下一个相应主版本。CLI 的版本、协议版本和 ABI 版本分别判断。既有配置、档案、纪录和回放保留读取路径，变更格式时验证旧文件并提供迁移方法。
3. 提交前运行[下游检查](../testing/compatibility.md)。保留旧调用方和预期结果，分别验证独立 CPU 构建和桌面组合。避免给训练接口引入窗口、音频或 GPU 类型。新增能力优先沿用已有命令、消息或 Rust 类型。
