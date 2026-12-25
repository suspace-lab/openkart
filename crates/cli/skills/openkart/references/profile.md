## 保存设置或档案

仅在明确要求持久化时操作。用 `openkart config path` 定位配置，`openkart profile show`
查看已存档案。创建、导出、覆盖或切换前确认目标。`openkart config set` 仅支持
api.config.patch 列出的键。修改已有 YAML 的 client 或 region 需要先审阅改动。
`openkart config init --client DATA` 只用于新建配置。

1. 用绝对路径读取 `openkart api profile read --profile FILE` 或
   `openkart api config read --config FILE`，记下 revision。按
   `openkart schema --command api.profile.patch` 或 `openkart schema --command api.config.patch`
   准备补丁。车库选择可按 `openkart schema --command api.tune.compile` 生成补丁。
2. 预览 `openkart api profile patch --profile FILE --input PATCH --dry-run`。
   核对差异和版本。获授权后用同一补丁写入
   `openkart api profile patch --profile FILE --input PATCH --if-revision REV`。
3. 核对 changed、committed 和实际文件。冲突、丢失输出或报错但 committed 为 true 时，
   先回读再决定是否重试。离线校验后用 `openkart check --profile FILE` 检查资源兼容性。
