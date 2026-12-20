离线机器接口

用 openkart schema --json 列出命令，用 --command api.profile.patch 查询参数和文档结构。
api config read / create / set-profile 要求 --config FILE，只切换顶层档案引用时选 --profile FILE 或 --clear。
api profile read / create / patch 要求 --profile FILE。补丁用 set 赋值、unset 删除。
创建与补丁用 --input FILE 或 --input - 接收文档。创建不覆盖，写入目标须为绝对路径且父目录已存在。
用 --dry-run 预览，用 --if-revision REV 保护已有文件。只读命令返回原始字节的修订号。
默认启用 --json 和 --non-interactive。api 不读取隐含配置，文件接口不打开资源包。
成功时从标准输出读取 JSON，失败时从标准错误读取 openkart.error/1。

本地目录与改装

api catalog 和 api tune compile 需要 --client DIR 以及明确的 --region，不接受 auto。
pack 一次读取能力和数量。list 默认 20 项，最多 100 项。export 必须指定 --kind，可重复，按 nextCursor 续读。
equipment 需指定单个 --category。tuning 用 --kart-id、--kart-item-id 和 --section 读取分节。
compile 用 --input FILE 或 --input - 接收具体选择，只输出补丁。
profile edit 用 --profile FILE 或 --default-profile 选择已有档案。用 --set PATH=JSON 和 --unset PATH 离线改档。
车型、角色、外观和改装快捷项从包中解析。--dry-run 仅预览，--explain 展示补丁。用 --json 查看歧义候选。
