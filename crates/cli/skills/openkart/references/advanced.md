## API、截图和会话

托管控制查 `openkart schema --command session`。事件与 GPU 预览需要独立传输通道。
详见同版本的 `docs/session.md`、`docs/preview.md` 和 `docs/cli-reference.md`。

用 `openkart schema` 查命令索引，按需查看 `openkart schema --command api.race.plan`。
自动化优先使用 openkart.cli/1 命令。成功时解析 stdout 上的单个 JSON 值，
失败时看 stderr 上 openkart.error/1 的 exitCode 和 code。旧命令以各自的帮助为准。

## 高级用法：严格计划（无需落盘）

普通开局跳过本节。需要可复现计划时，输入是 race-spec，可内嵌 openkart.profile/1。
api tune compile 返回的档案补丁不能当装备或计划。下面的 POSIX 示例用管道在内存中传递
JSON（上限 1 MiB）。请先设置 DATA，按玩家要求替换示例值，包括技能和研究。

```sh
spec='{"schema":"openkart.race-spec/1","trackId":"village_R01","kartId":"cottonXUN_20year","kartItemId":1603,"characterId":"bazzi","ghost":"off","profile":{"format":"openkart.profile/1","equipment":{"colorId":1,"skidMarkId":3,"partsBoosterEffect12Id":24,"partsCoating12Id":17,"flyingPetId":130,"xunParts":{"engine":30,"handle":30,"wheel":30,"booster":30},"xunProgression":{"level":5,"research":1,"skills":[{"id":0,"points":0},{"id":0,"points":0},{"id":0,"points":0}]}}}}'
plan=$(printf '%s\n' "$spec" | openkart api race plan --client "$DATA" --region cn --input -) &&
  printf '%s\n' "$plan" | openkart api race simulate --client "$DATA" --input - --ticks 400
```

仅在上述两步成功且玩家要求开局时，在同一个 shell 里执行：

```sh
printf '%s\n' "$plan" | openkart run --client "$DATA" --plan -
```

--plan 只配一个来源（--client 或 --content），忽略本地设置，禁用纪录和幽灵。
需要文件传递时按下面步骤执行。

1. 用 `openkart api catalog list --client DATA --region cn --kind karts` 查完整 ID 和车辆行号。
2. 按 `openkart schema --protocol openkart.race-spec/1` 构造 SPEC，或用
   `openkart api share decode --input TOKEN_FILE` 解码玩家给的分享码。
   用 `openkart api race plan --client DATA --region cn --input SPEC` 在本地验证。
3. 把完整输出作为 PLAN，传给 `openkart api race simulate --client DATA --input PLAN --ticks 300`。
   需要启动时用 `openkart run --client DATA --plan PLAN`。遇到 stale_plan 重新查询和生成。
   报告 outcome 和警告。tickLimit 只表示到了模拟步数上限。
4. 比赛截图查 `openkart schema --command api.race.capture`，单资源预览查
   `openkart schema --command api.render.preview`。用新的 PNG 绝对路径并核对实际文件。

### 获取或安装 Skill

用 `openkart skills get --topic index` 查看本机提供的全部命令。仅在明确要求安装时用 `openkart skills install --project --harness deepseek` 等对应命令。DeepSeek 项目安装在 Git 根目录执行，不覆盖已有修改。
