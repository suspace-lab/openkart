## 自动化任务

普通开局用 [比赛](race.md)。需要复现实验、截图或接入外部程序时再读本页。
用 `openkart schema` 查接口，按需查看 `openkart schema --command api.race.plan`。
协议为 openkart.cli/1 时，成功从 stdout 读单个 JSON，失败从 stderr 读 code、field 和 message。

### 从比赛规格生成计划

1. 先确认资源目录和具体地区。用 [目录](catalog.md) 查完整 ID，多个车型行号让玩家选。
2. 按 `openkart schema --protocol openkart.race-spec/1` 构造 SPEC。最小结构如下，替换三个占位符。
   `{"schema":"openkart.race-spec/1","trackId":"TRACK","kartId":"KART","characterId":"DRIVER"}`
3. 执行 `openkart api race plan --client DATA --region cn --input SPEC`。静态包改用 --content CONTENT，cn 换成实际地区。
   保存完整返回值作为 PLAN。只要求验证就停。输入可用文件或 - 从管道读取，限 1 MiB。

### 按目标使用 PLAN

| 目标 | 命令 | 核对 |
| --- | --- | --- |
| 模拟 | `openkart api race simulate --client DATA --input PLAN --ticks 300` | hostCalls、outcome 和 warnings。tickLimit 表示达到步数上限 |
| 比赛截图 | `openkart schema --command api.race.capture` 查参数 | 指定新 PNG 的绝对路径，确认 captured 和文件 |
| 桌面启动 | `openkart run --client DATA --plan PLAN` | 只在明确要求开局时执行。计划禁用个人纪录和幽灵 |

计划绑定生成时的资源包。换包需重新核对 ID 并生成计划，缺少原 ID 时可能先报 not_found。stale_plan 表示资源或选择已变化，重新查询并生成计划。
不要把 SPEC、分享码或改装补丁直接当作 PLAN。单资源透明图用 `openkart schema --command api.render.preview`，无需比赛计划。

### 托管和安装

- 只查版本用 `openkart update --check`。用户明确要求升级时运行 `openkart update`，从 GitHub 获取最新稳定版，校验通过后更新程序和已安装的技能。仅刷新技能用 `openkart update --skills-only`，自定义目录可加 `--skills-dir DIR`。检查保留本地修改的提示，并重新加载技能。

- 托管查 `openkart schema --command session`。桌面 session 用 --fps-limit，--host hosted 用 --render-fps 15..360，不能混用。事件与 GPU 预览需要独立通道。对接细节见同版本的 `docs/integration/session.md` 和 `docs/integration/preview.md`。
- 用 `openkart skills get --topic index` 查本机能力。明确要求安装时才执行安装命令。例如 DeepSeek 项目在 Git 根目录运行 `openkart skills install --project --harness deepseek`，已有修改会保留。
