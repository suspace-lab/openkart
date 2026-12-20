离线机器接口

用 openkart schema --json 列出命令，用 --command api.profile.read 查询单个命令。
用 openkart api profile read --profile FILE 读取指定档案和修订号。
默认启用 --json 和 --non-interactive。不加载配置或资源包，不接受 --config。
成功时从标准输出读取 JSON，失败时从标准错误读取 openkart.error/1。
