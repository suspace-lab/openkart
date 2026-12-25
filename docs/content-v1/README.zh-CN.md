# OpenKart 内容格式 v1

[English](README.md) | **简体中文** · [路线图](../roadmap.zh-CN.md#开放内容格式-v1)

**Unix 预览版。** 散装目录和 OKRM/OKPK 发布包已支持资源列表、玩法检查、单人或双人桌面计时赛和单人无头计时赛。打包与校验使用独立工具 `openkart-content-tools`。用 `openkart content validate DIR` 校验散装目录，支持最多 16 个精确锁定的叶子依赖。[直连房间](../../crates/direct/README.zh-CN.md#自有内容包直连)支持 2–8 名车手和一名观战者。可用参数见 [CLI 手册](../cli-reference.md#static-content-v1)。

可使用 [Suncoast 示例](../../tools/content-demo/README.md)生成双人赛道。运行 `openkart run --content DIR --local-player` 开始本地双人比赛。赛道的 0、1 号发车位必须能放下所选车辆并留有间距。两名玩家使用相同车型和角色，车辆之间有碰撞。左侧跟随一号车，右侧跟随使用[数字小键盘](../../README.zh-CN.md)的二号车，各自显示圈数、计时、速度、氮气和逆行提示。小地图上金色标记代表自己，白色代表对方。先冲线者的成绩只显示在自己一侧，另一人可继续驾驶。无论谁先冲线，另一人仍在比赛时按 Esc 都会暂停双方。再按 Esc 继续，或在菜单中选择重试或退出。两车完赛后显示各自用时和排名，按 Enter 重试或 Esc 退出。双人赛不更新单人纪录。单人赛可用 `--records-dir` 和 `--ghost best`，个人纪录按赛道、车辆与规则摘要隔离。

## 实现入口

| 规范 | 首批实现位置 | 输出与校验 |
| --- | --- | --- |
| [包结构与查找规则](package.md) · [JSON Schema](schema.json) | `crates/content/src/source.rs`、`package.rs` | 受限文件读取、目录、引用解析、资源清单 |
| [静态赛道编译](track.md) | `content/src/course.rs`、模拟器路线推进模块 | 路面、墙体、路线帧、检查门、有向边、起跑位 |
| [车辆与画面](assets.md) | `content/src/vehicle.rs`、`media.rs`、桌面场景适配器 | 驾驶参数、刚体模型、挂点、HUD、音频 |
| [引擎接入](runtime.md) | `race-host` 的预加载、比赛初始化和桌面场景创建 | 共用比赛推进、资源释放顺序和比赛数据摘要 |
| [命令与库接口](interfaces.md) | `cli`、`content-tools`、`race-host`、`direct` | 参数约束、输出、错误码、独立回放验证 |
| [发布包](storage.md) | `content-tools` 写入、`content` 读取、`archive::vfs` 编解码 | OKRM v1 单项目目录与 OKPK v1 分包 |
| [编辑器导出](authoring.md) | `tools/content-export/` | 网格转换、路线与挂点导出、暂存校验 |
| [示例和预期值](example.md) · [分阶段验收](tests.md) | CI 合成样例与集成测试 | 文件摘要、数值表、损坏样例和通过条件 |

## 数据约束

1. 每个包用 `meta/package.json` 声明资源，在每类资源内用 `包ID/资源ID` 定位。一个根包最多引用 16 个独立依赖，逐个锁定版本和文件摘要。禁止间接依赖和隐式覆盖。
2. `--content DIR` 显式加载散装目录或发布包。`--client DIR` 沿用既有查找和解码流程。两条路径在写入静态模拟数据时汇合。自制内容不打开 `aaa.pk`，不构造占位客户端，也不回退到已有角色。
3. v1 支持静态闭环正向赛道、普通路面、固定检查门、刚体模型和标准计时赛。坐标用米，+Y 向上。直连可按发车位选择车辆参数，所有发车位继承第 0 道门的方向。
4. 发布包保留原始逻辑文件字节。分别校验[包内文件](package.md#package-digest)、[分包字节](storage.md#read-and-verify)和[比赛数据](runtime.md#race-identity)。公开格式不保存 Rust 对象布局、GPU 句柄或模拟缓冲区。
5. 联机和回放分别核对碰撞、检查门、车辆及规则。单独更换贴图、角色外观或音乐不改变比赛摘要。改变墙体、发车位或驾驶参数后必须重新校验，失败时禁止进入第一步。

## 运行示例

按[示例生成器](example.md#generate-the-loose-tree)生成 11 个文件，在仓库根目录执行以下命令。发布目录须为新目录。

```sh
openkart run --dry-run --content target/content-example --track ring
openkart-content-tools pack target/content-example --output target/content-release
openkart run --content target/content-release
openkart run --content target/content-release --headless --ticks 300
cargo test --locked -p openkart-race-host --lib -- content_full_race
```

CLI 使用固定油门。最后一条测试会自动转向跑完整圈，对比两种来源的逐步状态，再用独立进程回放相同输入。
