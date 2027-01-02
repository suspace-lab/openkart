启动器接入

查询资源包的速度档位、默认档位、模式和时代，无需启动比赛：
openkart api catalog pack --client DIR --region cn --json
读取 speeds、defaultSpeed、modes、eras 和 eraBySpeed。区服按实际资源包选择。
查资源 ID 用 api catalog list，静态 PNG 用 api render preview，实时 3D 展厅用 session --showroom。
用 openkart schema --command session --json 查询展厅控制指令和共享纹理能力。

单局比赛

run / session / share make 使用 --one-shot，另选 --client DIR 或 --content DIR。
单局跳过配置、默认档案、记忆选择、幽灵和个人纪录。可显式传 --profile FILE，桌面比赛可用 --record FILE 录制。
单局不接受 --config。用 run --dry-run 预检完整参数，确认后只删除 --dry-run 启动。
改装自动匹配唯一车型行，多行时用 --kart-item-id ROW 指定，--parts top、--level max 和 --flying-pet ID 只影响本局。满级不自动加点。
--race-equipment FILE 或 - 接收装备对象，字段见 schema --protocol openkart.race-equipment/1。
严格桌面启动用 run --plan FILE 或 --plan -，另选 --client DIR 或 --content DIR，传入完整 api race plan 结果。

离线机器接口

用 openkart schema --json 列出命令，用 --command api.profile.patch 查询参数和文档结构。
api config read / create / set-profile 要求 --config FILE，只切换顶层档案引用时选 --profile FILE 或 --clear。
api profile read 默认读取当前启用的档案和车库。api profile create / patch 仍要求 --profile FILE。补丁用 set 赋值、unset 删除。
创建与补丁用 --input FILE 或 --input - 接收文档。创建不覆盖，写入目标须为绝对路径且父目录已存在。
用 --dry-run 预览，用 --if-revision REV 保护已有文件。配置修订号只覆盖 YAML，档案修订号同时覆盖档案和车库。
默认启用 --json 和 --non-interactive。文件接口不打开资源包。读档和跨车编译优先用 --profile FILE，否则按 --config FILE、OPENKART_CONFIG、~/.openkart/config.yaml 的顺序定位配置。相对档案路径以配置所在目录为准。
成功时从标准输出读取 JSON，失败时从标准错误读取 openkart.error/1。

本地目录与改装

api catalog 和 api tune compile 需要 --client DIR 或 --content DIR 及明确的 --region。调校要求装备表。
pack 一次读取能力和数量。list 默认 20 项，最多 100 项。export 必须指定 --kind，可重复，按 nextCursor 续读。
限定版搜索若仅找到去掉后缀的候选，match 为 null，candidateReason 为 editionSuffixRemoved，须确认版本。
尾焰可用 --category partsBoosterEffect12 --search 加速器特效 查询。
equipment 需指定单个 --category。tuning 用 --kart-id、--kart-item-id 和 --section 读取分节。
compile 用 --input FILE 或 --input - 接收具体选择，只输出补丁。换车或档案未选车时读取启用档案的车库，--profile FILE 优先。输入的 profile 必须与 api profile read 返回的对象一致。同车且未指定档案或配置时可独立编译。未选车且没有启用档案时可新建改装。提交补丁时使用读档时的 revision。
默认车型、显式车型和行号按同一车型读取改装。换行号保留该车型的配件，未指定的研究和性能加点沿用目标车设置。--one-shot 仍读取明确指定的 --profile 及其车库。--kart、--kart-item-id 和装备对象的 kartItemId 遵循相同规则。
tune show 默认查看当前车辆，可用 --profile FILE 指定其他档案。kartItemId 是选中的车辆行号，effectiveKartItemId 是实际使用的调校表行号。保存时用 kartItemId。
profile edit 用 --profile FILE 或 --default-profile 选择已有档案。用 --set PATH=JSON 和 --unset PATH 离线改档。
用 --nickname NAME 保存显示昵称，传空字符串可清除。机器补丁的对应字段是 nickname。
车型、角色、外观和改装快捷项从包中解析。--dry-run 仅预览，--explain 展示补丁。profile edit 可能同时写档案和车库。回放时完整保留补丁中的 kartBindings，用于合并旧车型名称或行号。用 --json 查看歧义候选。

用 schema --protocol openkart.race-spec/1 离线查询协议，与 --command 互斥。
config set 支持重复 --set PATH=JSON 和 --unset PATH。api config patch 使用 openkart.config-patch/1。
先 --dry-run，再用相同输入和预览返回的原 revision 提交。复杂 YAML 会报告行号。
api race plan 要求精确的赛道、车辆、角色 ID 和显式区服。重名车辆须提供 kartItemId。
simulate 和 capture 接收完整计划，重新验证后执行，不访问个人纪录。截图仅新建一个绝对路径文件。
api share encode 从计划生成分享码，decode 返回待本地验证的比赛规格。合法的旧版 openkart.share/1 码仍可解码。
部件、成长和每项性能加点须用具名对象，skills 仍是数组。run --dry-run 的 officialPb 表示规则资格，records=off 表示不读写纪录。
api replay inspect 和 sample 离线读取 KSV。车手从 0 编号，采样时间单位为毫秒。

api render preview 通过 (--client DIR | --content DIR) --region REGION --kind kart|character|track --id ID
--size WxH --output ABS.png 生成一张透明 PNG。仅车辆接受 --kart-item-id ROW。
赛道根据场景绘制俯视图。缺少可用场景时返回 unsupported。输出不覆盖已有文件。
