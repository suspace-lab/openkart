## 保存设置或档案

| 玩家要求 | 目标 | 做法 |
| --- | --- | --- |
| 这局用某个档案 | 不写文件 | [比赛](race.md) 加 --profile，只传需要覆盖的选项 |
| 保存车、角色、装备 | openkart.profile/1 档案及配套车库 | api profile patch |
| 保存默认赛道、画面、按键或默认选项 | YAML 配置 | api config patch |
| 默认用另一个档案 | YAML 中的引用 | api config set-profile |

先核对文件实际内容和目标路径。预览不需要写权限。只看差异不能提交。

用 `openkart config show` 查看配置，`openkart config path` 定位配置，`openkart profile show`
查看已存档案。创建、导出、覆盖或切换前确认目标。`openkart config set` 仅支持
api.config.patch 列出的键。修正路径时用 `openkart config set --client DATA --dry-run` 预览，region 不在设置补丁内。
`openkart config init --client DATA` 只用于新建配置。

### 从 config 找到 profile 和 garage

例如 `~/.openkart/config.yaml` 里写了 `profile: players/lime.json`。

1. **config 选玩家。** 配置文件按 `--config YAML`、`OPENKART_CONFIG`、`~/.openkart/config.yaml` 的顺序定位。相对档案路径从 YAML 所在目录算起，例子中是 `~/.openkart/players/lime.json`。赛道默认值在 `defaults.track`，分辨率在 `video.width` 和 `video.height`。
2. **profile 选车。** 玩家档案保存当前车型、角色、随身装备和成绩。执行 `openkart api profile read` 可查看当前玩家和所选车合并后的装备。临时指定 `--profile FILE` 优先于配置里的档案，不会切换默认玩家。找不到指定的档案就停下核对路径。
3. **garage 按车型取改装。** 本例会自动查找 `~/.openkart/players/lime.json.garage.json`。通常在档案文件名后追加 `.garage.json`，唯独 `config.player.json` 对应同目录的 `garage.json`。无需在 YAML 中另配车库。不同配置指向同一档案时共用它的车库。

换车时喷漆、胎印随玩家走，车牌、配件和成长留在原车。旧档案内的改装可在编辑时迁入车库。恢复原厂会移除对应的改装记录。
备份或改名时一起处理档案和已有车库，按新档案名匹配车库名。只复制读档结果会漏掉其他车的改装。需要保留画面、按键和默认选择时也要备份 YAML。

### 验证继承

例如只临时改为五圈，用 `openkart run --dry-run --config YAML --laps 5`。核对 sources.config 为 loaded、sources.laps 为 cli，已保存的 track、width、height 在 sources 中为 yaml。再对照 race 和 execution.desktop。不要加 --one-shot 或重传要验证的值，否则无法证明继承。

### 修改已有文件

1. 用绝对路径读取 `openkart api profile read --profile FILE` 或
   `openkart api config read --config FILE`，记下 revision。配置修订号只覆盖 YAML，档案修订号同时覆盖档案和车库。即使只改了停放的车，也要重新读档。按
   `openkart schema --command api.profile.patch` 或 `openkart schema --command api.config.patch`
   准备补丁。新建改装车档案可直接使用[预检返回的 race.profile](tuning.md)。已有档案的车库选择可按 `openkart schema --command api.tune.compile` 生成补丁。
   用 `profile edit --dry-run --json --explain` 预览时取 `explanation.patch`，用 `api tune compile` 时直接取输出对象。回放时保留整个补丁，包括可选的 kartBindings。该字段记录旧名称或旧行号对应的车型，不能手工猜测。遇到同车多份改装冲突时，保留原文件并核对。两类补丁不可混用。set 和 unset 都写明。示例仅展示字段结构，值按玩家要求替换。
   - YAML 配置：`{"schema":"openkart.config-patch/1","set":{"video.width":1280},"unset":[]}`。
   - 玩家档案：`{"schema":"openkart.profile-patch/1","set":{"kart":"KART"},"unset":[]}`。
     换车型时自动读取目标车的改装。多行车型可同时指定匹配的 equipment.kartItemId，原厂车也会记住当前选中的行号。跨车型生成补丁时 api tune compile 默认使用当前档案，指定其他档案时读档和编译要用同一个 --profile FILE。写入仍需明确目标路径，详见[改装](tuning.md)。
2. 配置预览用 `openkart api config patch --config FILE --input PATCH --dry-run`。
   档案预览用 `openkart api profile patch --profile FILE --input PATCH --dry-run`。
   核对差异和版本。只有明确授权写入才把 --dry-run 换为 --if-revision 和本次预览的原 revision。档案例子为
   `openkart api profile patch --profile FILE --input PATCH --if-revision REV`。
3. changed 表示有差异，committed 表示已写入。回读目标确认。stale_revision 冲突、丢失输出或报错但 committed 为 true 时，
   先回读，不能直接换新版号重试。若仍需写入，重新预览并确认没有覆盖他人改动。
   离线校验后用 `openkart run --dry-run --one-shot --client DATA --profile FILE` 检查资源兼容性。

### 创建和切换

- 新建 JSON 档案用 `openkart api profile create --profile FILE --input DOCUMENT --dry-run`。
  DOCUMENT 是带 format 的完整档案，可以只指定部分字段。建配置用 `openkart api config create --config YAML --input SETTINGS --dry-run`，输入是 YAML 或 JSON 设置对象，必须有 region 和一个资源路径（client 或 content）。
  目标用绝对路径。授权创建且预览无误才去掉 --dry-run，不加 --if-revision。目标已存在就停。
- 切换默认档案用 `openkart api config set-profile --config YAML --profile FILE --dry-run`。
  切换时会校验已有的车库。车库损坏时先备份原文件。清除引用把 --profile FILE 换成 --clear，不会删除档案。提交沿用上方已有文件的版本检查，只把 --dry-run 换成 --if-revision REV。回读配置确认。
- 玩家指定简写命令时，用 `openkart profile init --help` 查新建参数，`openkart profile edit --help` 查编辑参数，`openkart profile use --help` 查默认档案切换。需要预览和版本校验时用上面的 API。

### 查询进度

用 `openkart progress --profile FILE --story-only --json` 查看指定玩家的上次任务和通关记录。游客用 --no-profile。续关位置按配置、资源包和玩家分别保存。旧版共享缓存无法确认玩家归属时不自动使用。菜单已打开时沿用打开时的档案，外部切换档案后重新进入菜单。车库损坏时仍可查看进度、剧情列表和驾校课程。
