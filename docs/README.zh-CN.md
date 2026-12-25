# OpenKart 文档

[English](README.md) | **简体中文**

第一次开局，从[入门指南](../tutorial/getting-started.zh-CN.md)开始。
准备改代码，先看[架构](architecture.md)、[开发指南](development.md)和[路线图](roadmap.zh-CN.md)。

## 按任务查找

| 想做什么 | 先看这里 | 需要细节时 |
| --- | --- | --- |
| 开局或编写自动化脚本 | [CLI 操作流程](cli/reference.md) | [命令和参数参考](cli/commands.md) |
| 让 Agent 操作 | [安装 Skill](cli/reference.md#agent-skill) | 运行 `openkart skills get --topic index` 查询本机版本的操作主题 |
| 保存按键、车手或改装 | [配置与按键](../tutorial/configuration.zh-CN.md) | [玩家档案](../tutorial/player-profiles.zh-CN.md) |
| 理解比赛规则 | [驾驶时代](gameplay/driving-eras.zh-CN.md) · [车辆装备](gameplay/race-equipment.md) | [故事任务](gameplay/story.md) · [P872 原装参数](gameplay/p872-stock.md) · [道具赛](gameplay/item-mode.zh-CN.md) |
| 制作或加载静态包 | [开放内容格式 v1](content-v1/README.zh-CN.md) | [制作与导出](content-v1/authoring.md) · [示例](content-v1/example.md) |
| 接入启动器或其他程序 | [公开接口](integration/public-api.zh-CN.md) | [事件与输入](integration/session.zh-CN.md) · [GPU 预览](integration/preview.zh-CN.md) · [托管与回放](integration/viewers.zh-CN.md) |
| 训练智能体 | [强化学习环境](integration/rl-env.md) | [兼容性检查](testing/compatibility.md) |
| 创建联机房间 | [直连多人比赛](../crates/direct/README.zh-CN.md) | [共享竞速世界架构](engine/multiplayer.zh-CN.md) |

## 查实现和验证方法

- **引擎规则**　[驾驶与 AI](engine/driving-authority.zh-CN.md) · [道具行为](engine/item-authority.zh-CN.md) · [故事模式](engine/story-architecture.zh-CN.md) · [课程规则](engine/course-rules.zh-CN.md) · [架构收敛进度](engine/architecture-stabilization.zh-CN.md)
- **桌面表现**　[开局与窗口恢复](desktop/normal-race-entry.md) · [HUD 与结算](desktop/normal-race-hud.md) · [经典角色肖像](desktop/classic-rider-hud.md) · [计时复测](desktop/desktop-timing.md) · [Metal 渲染实测](desktop/desktop-metal.zh-CN.md)
- **回归验证**　[比赛回归检查](development.md#race-regressions) · [赛道扫描](testing/track-sweep.md) · [车辆参数接线检查](testing/parameter-wiring-guards.zh-CN.md) · [车辆扫描覆盖范围](testing/vehicle-sweep-gaps.zh-CN.md)

## 历史记录

需要升级或追溯旧实现时查阅。判断当前行为时，以所用版本的命令参考和测试为准。

[v5 Alpha 迁移](archive/v5-alpha.md) · [旧 AI 车队](archive/ai-fleet-retirement.zh-CN.md) ·
[旧剧情道具服务](archive/item-retirement-audit.zh-CN.md) · [退役用例](archive/item-retirement-cases.zh-CN.md)
