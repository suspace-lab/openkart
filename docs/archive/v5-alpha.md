# From v4.0 to v5.0 Alpha

[中文迁移说明](#从-v40-升级到-v50-alpha) · [Platform checks / 验证矩阵](#platform-checks--验证矩阵)

- Leave the era on `auto`. [Speed determines the rules](../gameplay/driving-eras.md). To see an old best, run the same race with `--era peak --ghost best`. S1–S3 already resolve to `peak`. Performance equipment can share the stock PB for the same competition.
- Use `config set` for YAML and `profile edit` for an existing player file. Repeat `--set PATH=JSON` and `--unset PATH` in one transaction. Preview with `--dry-run`. Use `run --dry-run` before racing and `share make` or `share decode TOKEN` to exchange a setup.
- For scripts, start with `openkart schema --json` and `openkart schema --protocol openkart.race-spec/1`. Use the [JSON API](../cli/reference.md) for automation. Offline `api replay inspect` and `api replay sample` need only a KSV.
- With a local pack, use `api render preview` for one PNG and `replay play` for a window. For `session --host hosted`, the launcher must supply [control, event and frame channels](../integration/viewers.md#hosted-mode) and keep consuming frames. Hosted races also require an input channel.
- Rust, C and Python RL also default to `auto`. Query the loaded library with `okrl_v1_describe` or Python `describe()` before resuming training. Pin the original era to reproduce older traces. [RL bindings](../integration/rl-env.md) ship with the library under `target/release` in the archive.

## 从 v4.0 升级到 v5.0 Alpha

- 默认用 `auto`，由[速度档位决定驾驶时代](../gameplay/driving-eras.zh-CN.md)。想看旧成绩，在相同比赛条件下加 `--era peak --ghost best`。S1–S3 已经沿用 `peak`。同一比赛条件下，性能装备和原装车可共用个人最佳纪录。
- 用 `config set` 改 YAML，用 `profile edit` 改已有档案。一次可传多个 `--set PATH=JSON` 和 `--unset PATH`，先加 `--dry-run` 预览。赛前用 `run --dry-run` 检查，用 `share make` 和 `share decode TOKEN` 分享或查看配置。
- 脚本从 `openkart schema --json` 查命令，用 `schema --protocol` 查协议，再调用 [`api`](../cli/reference.md)。只读 KSV 可离线用 `api replay inspect` 和 `api replay sample`。
- 有本地资源包时，用 `api render preview` 导出 PNG，用 `replay play` 打开回放窗口。启动器用 `session --host hosted` 时要[接入事件、控制和帧通道](../integration/viewers.zh-CN.md)，持续接收并归还帧。托管比赛还需要输入通道。
- RL 的 Rust、C、Python 接口统一默认 `auto`。恢复训练前用 `okrl_v1_describe` 或 Python 的 `describe()` 核对已加载库的能力。复现旧轨迹时显式指定原时代。

## Platform checks / 验证矩阵

| Scope / 范围 | Status / 状态 | Evidence and limits / 验证边界 |
| --- | --- | --- |
| macOS Metal | 已实机验证 / Hardware tested | 统一内存 Mac 上的窗口、无窗托管、展厅、静态 PNG 和回放。Window, hosted race, showroom, PNG and replay on a unified-memory Mac. |
| Windows DX12 | 已编译及交叉检查，待真机验证 / Cross-checked | MSVC 目标、接收端交叉检查和帮助断言通过。真机帧交换与故障回退待测。[WinUI 3](../../examples/preview/windows/WinUI.md) 仅为接入骨架。Hardware frame exchange and failure recovery remain unverified. |
| Linux Vulkan | 已编译及交叉检查，待真机验证 / Cross-checked | Rust 目标检查和 SDL2/Vulkan C 接收端链接通过，真机帧交换待测。Hardware frame exchange remains unverified. |
| CLI, IPC, RL | macOS 已实机验证，Windows / Linux 已编译及交叉检查，待真机验证 | 本地命令、会话协议和 RL 接口测试。Three-OS CI runs workspace tests. Synthetic tests do not certify hardware or local packs. |
| GPU preview on Windows Vulkan or fixed-tick `--headless` | 不支持 / Unsupported | Windows 共享帧要求 DX12。Use events for fixed-tick sessions. |

Check [preview capabilities](../integration/preview.md) at launch. A backend name in the schema describes a build candidate. Confirm the first frame before displaying it.
