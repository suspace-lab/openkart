## 保存设置或档案

临时沿用档案时读 [比赛](race.md)，不要打补丁。
把 --profile 和玩家要覆盖的字段传给预检。档案中已有的车和角色无需再搜索或重复传入。
要改文件时，先确定文件类型和写入授权。
YAML 配置用 config，openkart.profile/1 格式的 JSON 玩家档案用 profile。
不能只看文件名。声明和内容不符先确认。只看差异也先读目标，再预览，不能提交。

用 `openkart config show` 查看配置，`openkart config path` 定位配置，`openkart profile show`
查看已存档案。创建、导出、覆盖或切换前确认目标。`openkart config set` 仅支持
api.config.patch 列出的键。修改已有 YAML 的 client 或 region 需要先审阅改动。
`openkart config init --client DATA` 只用于新建配置。

1. 用绝对路径读取 `openkart api profile read --profile FILE` 或
   `openkart api config read --config FILE`，记下 revision。按
   `openkart schema --command api.profile.patch` 或 `openkart schema --command api.config.patch`
   准备补丁。车库选择可按 `openkart schema --command api.tune.compile` 生成补丁。
   两类补丁不可混用。set 和 unset 都写明。示例仅展示字段结构，值按玩家要求替换。
   - YAML 配置：`{"schema":"openkart.config-patch/1","set":{"video.width":1280},"unset":[]}`。
   - 玩家档案：`{"schema":"openkart.profile-patch/1","set":{"kart":"KART"},"unset":[]}`。
     如果存在绑定的 equipment.kartItemId，换车需同步设置匹配行号或经确认解除绑定。
2. 配置预览用 `openkart api config patch --config FILE --input PATCH --dry-run`。
   档案预览用 `openkart api profile patch --profile FILE --input PATCH --dry-run`。
   核对差异和版本。只有明确授权写入才把 --dry-run 换为 --if-revision 和本次预览的原 revision。档案例子为
   `openkart api profile patch --profile FILE --input PATCH --if-revision REV`。
3. 核对 changed、committed 和实际文件。stale_revision 冲突、丢失输出或报错但 committed 为 true 时，
   先回读，不能直接换新版号重试。若仍需写入，重新预览并确认没有覆盖他人改动。
   离线校验后用 `openkart run --dry-run --one-shot --client DATA --profile FILE` 检查资源兼容性。

### 创建和切换

- 新建 JSON 档案用 `openkart api profile create --profile FILE --input DOCUMENT --dry-run`。
  DOCUMENT 是带 format 的完整档案，可以只指定部分字段。建配置用 `openkart api config create --config YAML --input SETTINGS --dry-run`，输入是含 client 或 content 的 JSON 设置对象。
  目标用绝对路径。授权创建且预览无误才去掉 --dry-run，不加 --if-revision。目标已存在就停。
- 切换默认档案用 `openkart api config set-profile --config YAML --profile FILE --dry-run`。
  清除引用把 --profile FILE 换成 --clear，不会删除档案。提交沿用上方已有文件的版本检查，只把 --dry-run 换成 --if-revision REV。回读配置确认。
- 玩家指定简写命令时，用 `openkart profile init --help` 查新建参数，`openkart profile edit --help` 查编辑参数，`openkart profile use --help` 查默认档案切换。需要预览和版本校验时用上面的 API。
