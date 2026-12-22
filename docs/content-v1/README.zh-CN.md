# OpenKart 内容格式 v1

[English](README.md) | **简体中文** · [路线图](../roadmap.zh-CN.md#开放内容格式-v1)

**C0 校验库建设中。** 示例生成器和 `openkart-content` 目录校验库可在 Unix 上运行。内容命令、分包存储和比赛接入仍待实现。已发布接口见[兼容性说明](../public-api.zh-CN.md)。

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
3. v1 支持静态闭环正向赛道、普通路面、固定检查门、刚体模型和标准计时赛。坐标用米，+Y 向上。每局共用一套车辆参数，所有发车位继承第 0 道门的方向。
4. 发布包保留原始逻辑文件字节。分别校验[包内文件](package.md#package-digest)、[分包字节](storage.md#read-and-verify)和[比赛数据](runtime.md#race-identity)。公开格式不保存 Rust 对象布局、GPU 句柄或模拟缓冲区。
5. 联机和回放分别核对碰撞、检查门、车辆及规则。单独更换贴图、角色外观或音乐不改变比赛摘要。改变墙体、发车位或驾驶参数后必须重新校验，失败时禁止进入第一步。

## 第一批提交

从 [C0](tests.md#c0-source-tree-and-validation) 开始。在仓库根目录运行[示例生成器](example.md#generate-the-loose-tree)，读取 7 份源 JSON，在构造键值表前拒绝重复字段，校验 4 份 GLB，并核对 11 个文件的总摘要。先添加错误样例，再接入 CLI 命令发现。[C1](tests.md#c1-static-race) 通过后再开放自制内容比赛入口。
