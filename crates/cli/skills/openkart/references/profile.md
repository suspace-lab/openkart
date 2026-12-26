## 保存设置或档案

| 玩家要求 | 目标 | 做法 |
| --- | --- | --- |
| 这局用某个档案 | 不写文件 | [比赛](race.md) 加 --profile，只传需要覆盖的选项 |
| 保存车、角色、装备 | openkart.profile/1 的 JSON 档案 | api profile patch |
| 保存默认赛道、画面、按键或默认选项 | YAML 配置 | api config patch |
| 默认用另一个档案 | YAML 中的引用 | api config set-profile |

先核对文件实际内容和目标路径。预览不需要写权限。只看差异不能提交。

用 `openkart config show` 查看配置，`openkart config path` 定位配置，`openkart profile show`
查看已存档案。创建、导出、覆盖或切换前确认目标。`openkart config set` 仅支持
api.config.patch 列出的键。不要把 client 或 region 塞进设置补丁。
`openkart config init --client DATA` 只用于新建配置。

### 验证继承

JSON 车手档案不存赛道和分辨率。独立设置用单独的 YAML 文件，文件名可含空格，路径整体加引号。需要车手档案时让 YAML 引用 JSON。默认赛道在 defaults.track，分辨率在 video.width 和 video.height。

例如只临时改为五圈，用 `openkart run --dry-run --config YAML --laps 5`。核对 sources.config 为 loaded、sources.laps 为 cli，已保存的 track、width、height 在 sources 中为 yaml。再对照 race 和 execution.desktop。不要加 --one-shot 或重传要验证的值，否则无法证明继承。

### 修改已有文件

1. 用绝对路径读取 `openkart api profile read --profile FILE` 或
   `openkart api config read --config FILE`，记下 revision。按
   `openkart schema --command api.profile.patch` 或 `openkart schema --command api.config.patch`
   准备补丁。新建改装车档案可直接使用[预检返回的 race.profile](tuning.md)。已有档案的车库选择可按 `openkart schema --command api.tune.compile` 生成补丁。
   两类补丁不可混用。set 和 unset 都写明。示例仅展示字段结构，值按玩家要求替换。
   - YAML 配置：`{"schema":"openkart.config-patch/1","set":{"video.width":1280},"unset":[]}`。
   - 玩家档案：`{"schema":"openkart.profile-patch/1","set":{"kart":"KART"},"unset":[]}`。
     如果存在绑定的 equipment.kartItemId，换车需同步设置匹配行号或经确认解除绑定。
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
  清除引用把 --profile FILE 换成 --clear，不会删除档案。提交沿用上方已有文件的版本检查，只把 --dry-run 换成 --if-revision REV。回读配置确认。
- 玩家指定简写命令时，用 `openkart profile init --help` 查新建参数，`openkart profile edit --help` 查编辑参数，`openkart profile use --help` 查默认档案切换。需要预览和版本校验时用上面的 API。
