离线机器接口

用 openkart schema --json 列出命令，用 --command api.profile.patch 查询参数和文档结构。
api config read / create / set-profile 要求 --config FILE，只切换顶层档案引用时选 --profile FILE 或 --clear。
api profile read / create / patch 要求 --profile FILE。补丁用 set 赋值、unset 删除。
创建与补丁用 --input FILE 或 --input - 接收文档。创建不覆盖，写入目标须为绝对路径且父目录已存在。
用 --dry-run 预览，用 --if-revision REV 保护已有文件。只读命令返回原始字节的修订号。
默认启用 --json 和 --non-interactive。不读取隐含配置或资源包。
成功时从标准输出读取 JSON，失败时从标准错误读取 openkart.error/1。
