# 直连比赛

[English](README.md) | **简体中文**

## 使用原生 3D 窗口加入比赛

`openkart run --connect` 用正常的比赛窗口驾驶或观战。`direct-server` 管理比赛、接收输入并结算。命令行 `direct-client` 默认自动驾驶，可用来填补一个测试席位。Python/SDL 的俯视工具仅用于[诊断](#键盘驾驶和预测)。

限可信局域网。原生窗口需要支持完整车手画面的同版本服务器。各端使用相同的本地 P3563 资源。房间使用国服、标准速度、一圈。房间规则可统一或按席位选择赛车、角色和装备，也可设置接触、组队和道具。将 `YOUR_TRACK` 换成准确的赛道 ID，各端配置一致。联机不读写个人最佳纪录，不加载本地影子、装备或故事任务。双机真人比赛尚未验证。

发行包提供原生运行器。开房需要 `direct-server`，自动驾驶和 SDL 诊断工具需要 `direct-client`。这两个程序需从同版本源码另行构建。以下命令在仓库根目录一并构建原生运行器。各终端设置资源路径和各自的隔离目录。

```sh
cargo build --locked -p openkart-direct -p openkart-cli --bins
export OPENKART_GHOST_DIR="$(mktemp -d)"
export OPENKART_TEST_P3563_DATA=/path/to/original/Data
```

先在一台机器上测试。在单独终端启动服务器，最后一个参数为尚不存在的目录，每局用新目录。局域网测试需把回环地址替换为主机的局域网地址，并允许可信网络访问相应 UDP 端口。

```sh
umask 077
target/debug/direct-server 127.0.0.1:4555 2 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/kart-room
```

每个车手使用一个邀请。跨机时只通过私密通道发送对应的单个 JSON，每人保管好自己的文件。不要公开邀请目录或提交凭据。各端通过可信通道核对主机打印的 `pin=` 后的 SHA-256，填到各自终端的 `PIN`。客户端校验邀请里的证书指纹，再由 rustls 仅信任这张证书并验证 openkart.local。

```sh
# 在第二个终端启动车手窗口
export PIN='替换为核对过的 64 位十六进制指纹'
target/debug/openkart run --client "$OPENKART_TEST_P3563_DATA" --track YOUR_TRACK \
  --connect 127.0.0.1:4555 --invite /tmp/kart-room/1.json --pin "$PIN"
# 另开终端设置相同的 PIN 和资源路径，启动自动驾驶
target/debug/direct-client 127.0.0.1:4555 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/kart-room/2.json "$PIN"
```

也可用第二个原生窗口替代自动驾驶，换用 `2.json`。观战用 `watch.json`，默认跟随第一辆车。P3563 观战用数字键 1–8 按发车位切换目标，退格键切换固定镜头和跟车镜头。联网复用原生按键，默认按 Ctrl、S 或右 Alt 施放道具。失焦时释放驾驶输入，房间继续计时。服务端按顺序发送首帧、每三步一次的全员画面、重连快照和终局。原生车手从开局接入时可接收其他车手的已采用输入，预测本车运动，重连后可用权威快照继续。只有服务端确定计时、排名和收据。驾驶席标题栏显示本车队伍、所持道具和最终积分。原生画面传输量高于诊断快照，现有带宽、丢包和容量实测未覆盖所有原生窗口。

使用 P3563 时，原生窗口左侧按当前名次排列车手。房主在规则文件的 `riders` 数组中按发车位设置 `nickname`，或用 `rider.nickname` 设置共享名称。规则昵称缺失、为空或只有空白时，服务端读取该席位的档案昵称。两者都没有有效昵称时，按固定席位显示 `Player 1`、`Player 2` 等，超车后编号不变。同名车手保留各自的行。驾驶和观战邀请都带有完整名单，重连沿用原名单。退赛车手从名单移除。按反引号键切换车顶昵称，保留队色标记。最终名次以服务器回执为准。

### 看成绩与离开房间

P3563 中，首车冲线后，仍在比赛的车手和观众会看到全场倒计时，并听到对应提示音。倒计时按服务器已确认的比赛进度播放，切换观战目标不会重置。直连沿用 600 步（9.6 秒）的完赛期限，最后的数字 1 最多显示约 0.6 秒。所有人提前结束时，以回执为准。

观战切车时，发动机、漂移、尾流和磁铁提示随目标切换。观众不接收某位车手的个人冲线和胜负反馈。即使首车或当前目标已经完赛或退赛，仍可看其他车手跑完，直到全场结算。

组队赛的左侧排名用原有的名次底图区分队伍，1 队为红色，2 队为蓝色。角色过线时播放冲线动作。收到最终回执后，P3563 先显示“比赛结束”，再切到赛道上的 3D 领奖台和两页成绩。个人前三名或胜队车手带车上台。第一页列出名次、昵称和比赛时间，未完成显示为 `x`。驾驶席会标出自己，观战席没有个人名次。红蓝组队竞速显示每人得分和滚动的队伍积分，左蓝右红。其余模式有车型名时一并显示。第二页按个人、红蓝两队或四队双人分组显示名单，有胜队时显示胜队图。组队道具由首位完赛车手决定胜队。未完成者若与结算前实时首位同队，也会播放冲线动作，成绩仍为未完成。

直连协议为 v4，服务端和客户端请使用同一版本。房主可在规则文件的 `riders` 各项中填写 `guild` 作为车队名，并用顶层 `"awards":[{"rp":35,"lucci":100},{"rp":20,"lucci":75}]` 按回执名次指定前两名的展示数值。两种奖励可以分别设置。未配置的字段留空。这里只显示回执数据，不写入账号。直连服务端不推算完胜。

第二页结束后窗口自动退出。比赛结束提示与两页动画共约 18 秒，低帧率下可能更长。收到回执后也可以按 Esc 提前退出。连续开房时用下一局的新邀请加入。

P3563 的标题栏显示准备人数。等待超过 9 秒后，画面内显示房间剩余等待秒数。观战席在等待准备时按 Esc 直接离开。比赛中按 Esc 或关闭窗口会弹出离房确认。可点击确定或取消，也可按回车离开、Esc 取消。确认期间释放驾驶按键，房间继续计时。如果未收到最终回执就断开连接，窗口会提示断线，点击确定或按 Esc 关闭。退出后用最新邀请重新运行原命令，重连期限仍按下文规则执行。

### 从档案读取昵称

房主可以在 `direct-server` 命令中用 `--seat-profile 席位 文件` 为车手指定本机档案。席位从 1 开始，每席最多指定一次。把这些参数放在可选的 `--rules FILE` 之后、`--rounds` 或房间参数之前。同一条命令启动的所有房间共用这些设置，指定的席位必须在每个房间都存在。

远程车手只需告诉房主想显示的昵称，完整私人档案可以留在自己的电脑上。房主可以把下面的内容存为 `guest.json`。

```json
{"format":"openkart.profile/1","nickname":"Nova"}
```

下例中 1 号席位使用房主已有的档案，2 号席位使用访客昵称。邀请目录请使用新路径。

```sh
target/debug/direct-server --seat-profile 1 my-profile.json --seat-profile 2 guest.json \
  127.0.0.1:4555 2 desert_I01 "$OPENKART_TEST_P3563_DATA" /tmp/kart-named-room
```

服务端启动时只从档案提取一次昵称，所有受邀车手和观战者都能看到最终名单。车辆和装备仍按房间规则选择。档案路径和从档案导入的昵称不会写入比赛录像和结算日志。客户端无需上传档案。

## 准备状态与连续比赛

主机和命令行客户端用 `ready=1/2` 表示两名车手中已有一名完成加载并加入。等待时，原生窗口的标题栏显示这一进度，观战者也能看到。全部车手就绪后自动倒计时。

用 `--rounds` 在同一赛道和地址连续开房。最后一个参数填写新的系列目录。如果用了 `--rules` 或 `--seat-profile`，将 `--rounds` 写在它们之后。

```sh
target/debug/direct-server --rounds 2 127.0.0.1:4555 2 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/kart-series
```

首局邀请放在 `round-1`。首局结算和录像写完后，主机在同一地址自动开第二局，打印新 `pin=` 和 `round-2` 邀请目录。请关闭上一局窗口，通过私密渠道拿到自己席位的新邀请，通过可信渠道核对新指纹，再用这两个值重跑加入命令。完成加载并加入即视为就绪。每局有独立的 `results.wal` 和 `race.okr`，等待加载超时会结束系列，已完成的比赛仍可重演。

构建直连程序和 `openkart-content-tools` 后，运行 `python3 crates/direct/tests/content_process.py --series` 可验证两局的准备状态、邀请隔离和独立录像。

## 自有内容包直连

Unix 上各端使用同一版本程序，分别准备包含全部锁定依赖的散装目录或发布包。可按 [Suncoast 示例](../../tools/content-demo/README.md)生成以下双席资源。房间支持 2–8 名车手和一名观战者，人数不能超过赛道可用发车位。按赛道原定圈数比赛。各端可用相同的 `--rules FILE` 按席位配置车辆和角色、开启碰撞或组队。直连工具把该选项放在资源参数之前。v1 没有装备目录和道具表。直连不传 `--laps`、`--local-player` 或 `--headless`。

漂移后出现 `MINI READY` 时，松开并重新按下油门即可小喷。原生驾驶窗口会随本车预测更新提示，重连车手和观战者按服务端画面显示所跟随车辆的状态。旧服务端不发送此提示，请各端使用相同版本。

按前文构建程序并保护邀请目录。先启动主机，再在其他终端通过可信渠道核对并设置 `PIN`。以下命令在同机运行，分别使用新的邀请目录和本地内容路径。

```sh
umask 077
target/debug/direct-server --content target/suncoast --kart pebble --character mochi 127.0.0.1:4555 2 suncoast target/room
# 车手窗口，换用 watch.json 即可观战
target/debug/openkart run --content target/suncoast-release --track suncoast --kart pebble --character mochi --connect 127.0.0.1:4555 --invite target/room/1.json --pin "$PIN"
# 第二个终端可用自动驾驶填位
target/debug/direct-client --content target/suncoast --kart pebble --character mochi 127.0.0.1:4555 suncoast target/room/2.json "$PIN"
# 结算后独立重演
target/debug/direct-server --verify target/room/race.okr --content target/suncoast-release --kart pebble --character mochi
```

进房前会校验本地依赖和比赛摘要，缺包、发车位不同或车辆参数不符时保留原邀请。重连用最新的邀请文件重跑原命令。观战者跟随一号车。构建 `openkart-content-tools` 后，运行 `python3 crates/direct/tests/content_process.py` 可用合成环道验证双车和八车房间。

## 邀请、重连与恢复

房间支持 2–8 个驾驶席，可混用自动驾驶和键盘客户端，等待加载 120 秒。每次认证后客户端会原子替换本地邀请文件，请保证目录可写。断线后请尽快重跑同一命令。竞速阶段通常连续缺输入超过 250 步（约 4 秒）判 DNF。

重启客户端用最新驾驶邀请在加载前向已校验指纹的主机请求准备。请求必须在判退前到达。主机确认后，该席最多可连续缺输入 750 步（总计约 12 秒），同时受首次请求起 750 步的期限约束。重复请求不续期。若提示 `Reconnect preparation window expired`，客户端仍会尝试正常准入。原连接近期仍在发送输入时，该席可能尚未判退。主机继续模拟，按原规则释放按键，比赛结算期限不变。准备请求不会接管驾驶席或轮换邀请，观战凭证和旧密钥无权申请。客户端仍须在期限内通过完整规则校验并恢复输入。

桌面驾驶席重连时，网络线程在画面装配期间独立核对阵容。首帧提交后，首次实时轮询才允许连接握手。准备期间关闭窗口会保留原邀请。验收驾驶恢复时，从断线前服务端最后采用的输入算到首次采用驾驶指令。收到松键只能说明输入流恢复。

使用当前邀请收到 `Driver marked DNF` 时，该席不能再参加本场比赛，邀请文件保持不变。客户端同步写入并原子替换邀请后发送 Saved。仅在尚未收到 Saved、旧连接已关闭、轮换后 4 秒内且未 DNF 时，上一代可重领同一新凭证一次。该窗口仍需保密旧凭证，网络断开检测过慢或连续崩溃可能错过窗口。主机退出后所有邀请失效。

同一客户端命令换用 watch.json 即可只读观战（一个独立凭证，席位号 0）。Start 和全量基准按序到达，末步 first + end − 1 与 go 决定阶段。随后输出各车快照、可靠事件和相同赛果。观战连接不进入输入或加载列表。观战者可见道具栏和效果，收不到驾驶输入历史、持键掩码、输入确认或预测指令。
有效邀请可获取[具体规则差异](../../docs/engine/multiplayer.zh-CN.md#比赛一致性校验)，校验不通过时凭证保持不变。

每个邀请目录内 results.wal 独占追加完整赛果及 SHA-256，再追加提交标记，两次均同步落盘。重启后运行 `target/debug/direct-server --recover /tmp/kart-room/results.wal`，补齐内容完整的待提交记录并列出可重发的赛果。截断行或校验失败会报错，保留原文件供修复。恢复范围仅为结算，不恢复比赛进程或网络连接。

在 POSIX 主机上运行独立进程验收。每次会打印临时日志目录，正常退出或进入清理流程时删除测试邀请。若脚本被强制中止，仍应将该目录视为私密。服务端的 host_us 依次为模拟步耗时 P50、P95、P99、最大值，包含接入轮询、输入、模拟和快照入队，不含睡眠。流量是 Quinn UDP 统计，重连时服务端另记旧连接。客户端收到一致赛果和收据后回送确认并打印赛果。

```sh
python3 crates/direct/tests/process.py 2
python3 crates/direct/tests/process.py 8
python3 crates/direct/tests/process.py 8 --dnf
python3 crates/direct/tests/process.py 8 --slow-rejoin --dnf
cargo test --locked -p openkart-direct --lib -- --skip m5_capacity --skip m5_dynamic_capacity --include-ignored --test-threads=1
```

进程测试均杀掉 1 号再重连。`--slow-rejoin` 在主机确认后暂停 1 号进程 5.2 秒，检查录像中的保护步和空输入。`--dnf` 另行暂停 8 号进程并检查普通掉线超时。单元测试中的 TCP/UDP 夹具只用于可重复的延迟、丢包和乱序矩阵。

## 动态赛道、接触、道具和组队

主机、车手和观战端均使用同版本程序。移动路面、EventAnimator、障碍物和 ForceZone 随赛道自动启用。其他地图物件和故事模式仍拒绝准入。示例使用赛道自带道具箱。将同一配置文件放在各端，邀请和 PIN 仍按上面的步骤分发。原生窗口也需要传入 `--rules /tmp/kart-rules.json`。

```sh
cat > /tmp/kart-rules.json <<'JSON'
{"contact":true,"teams":[1,2],"items":{"seed":683}}
JSON
target/debug/direct-server --rules /tmp/kart-rules.json 127.0.0.1:4555 2 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/desert-room
# 在另一终端启动。第二名车手用 2.json，观战用 watch.json
target/debug/direct-client --rules /tmp/kart-rules.json 127.0.0.1:4555 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/desert-room/1.json "$PIN"
```

| 四车房规则示例 | 模式 | 胜负 |
|---|---|---|
| `{}` | 个人竞速 | 比个人名次 |
| `{"teams":[1,1,2,2]}` | 组队竞速 | 比总分，平分看最佳名次 |
| `{"items":{"seed":683}}` | 个人道具 | 比个人名次 |
| `{"teams":[1,1,2,2],"items":{"seed":683}}` | 组队道具 | 第一名所在队胜 |

两种竞速房都会按落后距离调整阻力和转向。组队竞速中队友共享漂移集气，集满后已有普通氮气转为团队氮气，短暂锁定后可使用。全员未完赛时不判胜队。

四个顶层字段均可省略，默认穿车、个人赛、无道具。teams 按发车位升序提供每车队号（1–8，至少两队）。设置 `items.seed`（u32）即可开启道具，按个人赛或组队赛使用相应概率表。省略 `items.boxes` 或设为 `[]` 时使用赛道自带道具箱。没有箱位标记的赛道需要手动指定 `items.boxes`，每个箱位使用世界坐标 `[x,y,z]`，最多 4096 个，数组下标为箱号。清单校验队伍、接触开关、种子、箱位和道具规则。原生窗口从主机快照接收当前道具效果、最近的音效提示和各车道具栏。多房间的 --rules 只在第一个五参数组前指定一次，配置应用于进程内所有房间，队号数量须匹配各房间人数。

### 选车和装备

在同一份规则文件中加入 `rider`，所有车手都用这套赛车、角色和装备。例如，下面这场个人道具赛使用 `waveX`，按 3563 国服道具表，拾取的水炸弹会转成雪炸弹。

```json
{"items":{"seed":938},"rider":{"kart":"waveX","character":"brodi","goggleId":251,"headBandId":55,"balloonId":1,"petId":87,"flyingPetId":1}}
```

要让车手分别配装，把 `rider` 换成 `riders`，按邀请席位从 1 开始依次填一项，数量必须等于车手人数。观战者跟随 1 号车，不另占一项。所有端使用相同顺序的配置。下例两车的普通宠物不同，只有 1 号车带飞宠。

```json
{"teams":[1,2],"items":{"seed":42},"riders":[{"nickname":"小白","kart":"DolphintubeXUN","petId":87,"flyingPetId":1},{"nickname":"Nova","kart":"waveX","character":"brodi","petId":178}]}
```

每个席位的七项均可省略，用 `{}` 表示默认配置。默认赛车是 `dragonSaberX`，角色是 `bazzi`，不带护目镜、头饰、气球、普通宠物和飞宠。`kart` 和 `character` 填准确的资源 ID，可用 `openkart list karts` 和 `openkart list characters` 查询。护目镜、头饰、气球、普通宠物和飞宠填 ItemTable 数字 ID，可用 `openkart list equipment --category goggle`、`--category headBand`、`--category balloon`、`--category pet` 和 `--category flyingPet` 查询。查询时使用同一资源目录和国服区域。原生窗口不读取个人配装，不能通过个人命令行选项覆盖。选择不一致会被房间拒绝，重连和录像核验也使用房间配置。

设置 `petId` 后，车手和观战者都能看到各车装备的普通宠物。倒数时宠物跳到各自车手头顶，起跑后重连则直接就位。多只宠物同时起跳时只播放焦点车的宠物音效。

`flyingPetId` 为对应车手装备飞宠，普通宠物可同时装备。各端从原包加载飞宠属性，进房时核对飞宠 ID 和生效的车辆参数。房主、车手和观战端需一起更新。单人、房间各车手和观战画面都遵循原包的 `inGameFlyingPetVisible` 开关。只有原包缺少该项时，飞宠才按本机调试设置显示，默认隐藏，设 `OPENKART_SHOW_FLYING_PET=1` 显示，设为 `0` 隐藏。显示设置不改变装备或车辆性能。

以下描述适用于自动驾驶客户端。多人直连比赛按可靠流中的完整权威快照更新，每三步一次，并在首步、重连、观战接入和结算时发送基准。车手按主机路线采样自动转向，道具模式每八步尝试按一次换槽键。观战端没有驾驶权限。事件按局和 ID 去重。这种默认自动驾驶方式增加带宽与输入响应延迟，未启用客户端物理回滚。演示驾驶策略无法保证每条赛道完赛。

运行 `python3 crates/direct/tests/process.py 2 --m6`，使用脚本内置的 `desert_I01` 赛道和双车规则做验证，包括中途观战、杀掉车手再重连、逐步比对共同快照、接触和道具事件、恢复和篡改拒绝。host_us 统计主机线程整步工作时间，over16 统计工作超过 16 ms，late16 统计超过计划步末时间，tx/rx B/s 为所有连接（含被替换连接）累计 UDP 字节除以模拟时长。恢复命令无需配置文件，按 RaceId 输出含 teams 的完整赛果。

## 多房间与容量复测

如需在同一进程开两间房，可按以下命令每组传五个参数，使用独立的新目录和 UDP 地址。

```sh
target/debug/direct-server \
  127.0.0.1:4555 2 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/kart-a \
  127.0.0.1:4556 8 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/kart-b
cargo test --locked --release -p openkart-direct --lib m5_ -- --skip m5_capacity --skip m5_dynamic_capacity --include-ignored --test-threads=1 --nocapture
bash tools/verify-direct.sh --capacity
```

每局独占房间线程、Tokio 运行时、证书、世界、邀请和 WAL。某局等待落盘时，其他局照常运行。所有局结束后进程汇总退出状态。进程崩溃会中断所有未完成比赛。

在 Linux 和 macOS 用 ps 取样。SOAK 使用同一份预加载资源轮换 2–8 车，模拟输入后断流至 DNF，按固定步推进，编码快照并排空内存发送队列，结算后释放世界。CAP 使用真实回环 QUIC，8 车一房，按预算逐档运行，debug 最多 16 房，release 最多 32 房。每档统计所有房间的整步微秒数 P50/P95/P99/max，over 为工作耗时超过 16 ms，late 为从计划步起点算起超期的次数。RSS 和 CPU 包含同进程压测客户端，CPU 按单核 100% 计，短窗口的整秒取样可能显示为零。结果只适用于该负载，部署前需在目标硬件上复测。

## 四模式实包验收

沿用上面的 P3563 环境变量，在仓库根目录运行。每局在本机启动独立服务器、四个自动驾驶进程和一个观战进程。组队时一、三号车对阵二、四号车。脚本会核对车辆接触、共同快照、名次、胜队、收据、录像和日志恢复。道具赛还检查水苍蝇拾取、施放、预警、命中和恢复。此处的 `--mode` 仅供测试脚本生成房间配置。

```sh
cargo build --locked -p openkart-direct --bins
for mode in speed-solo speed-team item-solo item-team
do
  python3 crates/direct/tests/process.py 4 --mode "$mode" || exit 1
done
```

## R0 回归检查

使用开头的环境变量和同版本程序。直连清单中的 `first_finish_steps` 为 12,000，
包含倒计时。该步过门处理后若没有首车，整局按 DNF 结算。已有首车时使用
首车冲线后 600 步的完赛窗口。缺少结构化清单的旧 WAL 请用写入时的版本恢复。

```sh
cargo test --release --locked -p openkart-direct --lib -- room::native:: --include-ignored --test-threads=1
cargo test --locked -p openkart-direct --lib r0_follow
cargo test --locked -p openkart-direct --lib m6:: -- --include-ignored --test-threads=1 --nocapture
cargo test --locked -p openkart-race-host --lib deadline_freezes_order -- --ignored
cargo test --locked -p openkart-direct --lib m5_wal_restart -- --ignored
python3 crates/direct/tests/process.py 2 --m6
python3 crates/direct/tests/process.py 2
```

首项使用真实资源和本机 QUIC，验证原生接口的驾驶、重连、观战及收据。第二项不需要外部资源，检查扩展客户端跨基准恢复短按、乱序、重复与过期输入。
M6 夹具使用同一个四步发送队列，在六组 RTT 与随机丢包条件下另行丢弃首次
携带第 300 步短按的数据报，核对一次按下、一次施放和一致赛果。
另测双车持续输入但无人冲线时的唯一收据、最后一步冲线的完整窗口和日志恢复。
独立进程脚本走本机 QUIC，未注入网络故障。

早期复测基于 `b8b77f7` 加 R0 改动，Linux x86_64，rustc 1.99.1，debug，P3563。
六组夹具均记录一次短按、一次施放、两车完赛。双车独立进程 QUIC 静态赛和扩展赛均通过。扩展赛在
第 2,944 步结算，无 DNF，观战、重连及 WAL 恢复检查通过。此次仅验证功能，
后续本机实验见[本轮收敛实测](../../docs/engine/multiplayer.zh-CN.md#本轮收敛实测)。跨机真人比赛仍未验证。

## M7 Release 复测

沿用开头的 P3563 `OPENKART_TEST_P3563_DATA` 和独立 `OPENKART_GHOST_DIR`。在仓库根目录运行。

```sh
cargo build --release --locked -p openkart-direct --bins
python3 crates/direct/tests/process.py 2 --release
python3 crates/direct/tests/process.py 8 --release
python3 crates/direct/tests/process.py 8 --dnf --release
python3 crates/direct/tests/process.py 2 --m6 --release
python3 crates/direct/tests/process.py 8 --m6 --release
cargo test --release --locked -p openkart-direct --lib m7_ -- --ignored --test-threads=1 --nocapture
```

M0–M2 的固定步输入、共享世界和权威结算由 CPU 包提供。M3、M5 的直连与房间管理留在 direct，M6 将 M4 的动态世界和可选规则同步给车手和观战端。八车脚本按发车位交替分入两队，将箱位 X 从 535.3 改为 539.3（4 号发车位），Y、Z 不变。双车脚本使用种子 1750 验证扫描，八车脚本使用种子 1459 验证水苍蝇预警。接触可能使自动车手赶不上首车之后的 600 步完赛窗口。八车 M6 若出现 DNF，脚本校验结算时限和落后车手最后四步内的输入确认。所有席位都要有结果。静态 `8 --dnf` 另行核验断线超时。

`m7_m6_faults` 对双车 TCP/UDP 回环夹具施加模拟时钟延迟。输入数据报按设定概率丢弃，可靠路线采样延后交付，事件和收据沿 TCP 核验。50、100、200 ms RTT 各跑 0% 和 5% 丢包，单程抖动 ±24 ms，按 16 ms 取整。六组均验证乱序、重复、断开 28 步再接入、漂移结束、松键、单次施放、接触与道具去重、局号及个人和队伍赛果。实进程 QUIC 另跑无注入回环。

`m7_quic_lifecycle` 在 macOS 每局重新启动房间和客户端运行时，使用新 UDP 绑定、证书、邀请目录和 WAL。双车不发输入，观战端尝试代驾，439 步后两车 DNF。每局检查发送队列、等待房间退出、重开 WAL 核对唯一收据，再删除目录。每十局取样 RSS、线程和 `/dev/fd`（含枚举目录本身）。请串行运行 M5 和 M7，RSS 是进程总量，并发容量测试会干扰内存断言。

### M7 实测（历史）

Apple M5、24 GiB、macOS、rustc 1.98.1、Release，P3563 `desert_I01`，独立进程 QUIC 回环，无故障注入，另有测试同机运行。下表各取一局，分席位带宽来自八车全员完赛局。队列按步末各连接可靠发送通道的最大待发条数统计，容量 64，不含异步写入和 Quinn 内部缓冲。

| 车辆 | 步数 | 主机 P50/P95/P99/max (µs) | >16 ms / late | 队列 P50/P95/max | TX/RX (B/s) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 2 | 2947 | 212/359/549/1343 | 0/0 | 0/1/3 | 54808/7903 |
| 8 | 2983 | 553/851/1180/2511 | 0/0 | 0/2/9 | 308371/33271 |

| 席位 | TX/RX (B/s) |
| --- | ---: |
| 1 | 35053/4173 |
| 2 | 34835/3990 |
| 3 | 34863/4012 |
| 4 | 34845/3993 |
| 5 | 34840/3986 |
| 6 | 34854/3996 |
| 7 | 34847/3995 |
| 8 | 34849/4001 |
| 观战 | 29385/1126 |

每局重建的 QUIC 测试按真实步长连续运行 50 局，约六分钟。下表为每十局退出后的取样。

| 局数 | RSS KiB | FD | 线程 | 房间 | 车辆 | 待发 | 累计收据 |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 88032 | 4 | 2 | 0 | 0 | 0 | 10 |
| 20 | 88032 | 4 | 2 | 0 | 0 | 0 | 20 |
| 30 | 88032 | 4 | 2 | 0 | 0 | 0 | 30 |
| 40 | 88032 | 4 | 2 | 0 | 0 | 0 | 40 |
| 50 | 88032 | 4 | 2 | 0 | 0 | 0 | 50 |

另两局 1 号车超出完赛窗口，整步 P99 为 1238 和 1263 µs，late 均为 0。长稳观察期内资源没有持续增长。该测试覆盖房间销毁与结算，不能据此估计多机公网时延或动态房间并发上限。详见[实测和边界](../../docs/engine/multiplayer.zh-CN.md#m7-回环实测历史)。

## 键盘驾驶和预测

以下是可选的 Python/SDL 诊断工具，原生窗口无需安装这些依赖。用上文主机命令建房。安装 Python 3.11+ 和 `pygame-ce==2.5.6`，在每台机器上用自己的邀请启动。
在仓库根目录运行。主机未指定规则文件时省略 `--rules`。传入 watch.json 时只观战。

```sh
cargo build --release --locked -p openkart-direct --bins
python3 examples/direct_desktop.py --rules /tmp/kart-rules.json 127.0.0.1:4555 YOUR_TRACK "$OPENKART_TEST_P3563_DATA" /tmp/desert-room/1.json "$PIN"
```

方向键驾驶，左 Shift 漂移，左 Ctrl 加速，Z 瞬时加速，空格使用道具，Tab 切换跟随车辆，Esc 退出。失焦会松开所有键。
俯视图根据本地赛道中心线绘制等宽路线示意和小地图，实际路宽、障碍与高度以物理模拟为准。
SDL 工具在有音频设备时播放过门、事件和结算提示音。要使用原生 3D 场景，按[原生窗口步骤](#使用原生-3d-窗口加入比赛)启动游戏。
`key_to_flip_ms` 从应用处理按键到提交含预测姿态的画面，不含键盘硬件和显示器扫描延迟。

脚本使用 `direct-client [--rules FILE] --drive ...`，标准输入每行是十进制按键掩码。
`key=` 表示本地切换按键，`accepted=` 表示房间采纳了带按键变化的指令，可核对两帧画面之间的短按。
`--display` 保留自动驾驶并输出相同观测。扩展模式下，从开局接入并请求预测的驾驶席
会收到其他车手在本场比赛中的已采用控制操作。仅在可信参与者之间使用。
客户端在独立世界重演权威步，从检查点按本车未确认操作和对手当前持键预测，
随后恢复检查点。预测事件不触发声音或结算。校正距离取相同步的本车位置误差。
迟到重连、版本或数值差异导致预测无法继续时回到权威快照，并输出原因。
自动驾驶和观战的常规命令不订阅全场输入。

### 双机真人验收（未验证）

两台机器使用同一构建、规则和本地资源，分别启动开头的原生窗口。
第二台将回环地址替换成主机的局域网地址，使用自己的邀请路径。
记录构建版本、系统、RTT、丢包率和双方的按键响应样本，保留以下检查结果。

- 两端确认倒计时、车辆相对位置、跟随镜头、名次、道具库存和过门音效。
- 分别检查漂移后松键、失焦松键、单次施放及对方看到的效果。校正确认后音效不应重复。
- 一端在宽限期内重连，另一端继续驾驶。检查恢复后的名次、库存和退赛标记。
- 双方冲线后比对主机赛果与双方结算画面，确认只有一份收据，并用新进程验证录像。
  验收记录不附邀请、票据或含凭据的日志。

## 比赛记录与重演

正常完成的房间在邀请目录生成 `race.okr`。它包含驾驶输入，不含邀请和票据。
只分享有权分享的单个文件，勿分享邀请目录。使用匹配构建和本地资源验证。

```sh
target/release/direct-server --verify /tmp/kart-room/race.okr "$OPENKART_TEST_P3563_DATA"
```

第一行是余下 JSON 字节的 SHA-256。当前版本 2 保存局号、清单、规则、种子、箱位、
按发车位排列的每步输入及缺包决定。验证器重新加载赛道并核对清单，逐步比较
输入决定、车况、过门插值、接触、道具、名次、积分及 DNF 的摘要，最后核对赛果。
读取上限 64 MiB。校验和检测损坏，无法证明文件来源。
记录在收据发布后写入，进程中断可能只留下 WAL。WAL 继续独立负责结算恢复。

## 隔离验收

在具有本地 P3563 和 Python 3.11+ 依赖 `pygame-ce==2.5.6`、`numpy` 的 Linux 环境执行
`bash tools/verify-direct.sh`。画面箱位测试还需要安装 [Linux 桌面构建依赖](../../docs/development.md#prerequisites)。
任务创建隔离的纪录目录，列出默认跳过项，再运行指定的真实资源测试。
默认 CI 只使用合成数据。独立进程测试覆盖新进程重演、截断和重算校验和后的篡改。
`tests/desktop.py` 用 SDL 虚拟设备注入键盘操作。`tests/impaired.py` 在回环地址上双向转发
实际 QUIC 流量，单向延迟为 RTT 一半加均匀 ±24 ms 抖动，每方向独立丢包。
同一 RTT 两种丢包率并行。脚本输出分席位收发字节率、队列深度、校正误差和完赛情况。

### Linux 房间容量

按文首说明设置数据目录。在空闲主机上运行 `bash tools/verify-direct.sh --capacity`。
使用默认 release 构建和调度配置，保留原来的 CPU 亲和性。Linux 服务端和测试进程
默认使用 mimalloc，可在系统支持时申请透明大页。客户端和桌面程序保留系统分配器。
无需修改系统设置或预加载库。两条赛道各测三轮，每轮使用新进程。

| 赛道 | 客户端和规则 |
| --- | --- |
| `village_R01` | 八名车手参加个人竞速，每席按顺序接收全场快照。 |
| `desert_I01` | 八名车手，启用碰撞、道具和两队对抗。每席接收有序全场快照、路线采样和最终排名。 |

每轮从一房开始加倍，最多测到 32 房。客户端通过回环 QUIC 发送输入，
在第 400 步前停止。测试核对输入确认和所有车手的结算收据。短局均以超时退赛结束。
完整验收还会用独立进程跑到冲线，核对录像并检查整步耗时。脚本对双车和八车
动态赛均使用 `process.py` 的 `--release --m6 --check-deadlines`。单独运行
`process.py` 时，省略 `--check-deadlines` 仅报告耗时，不按时间预算判定。

每档峰值 RSS ≤ 1 GiB。整步工作超过 16 ms 的比例 ≤ 0.1%，调度超期 ≤ 1%。
时间预算同时约束单房和整档。低档失败后高档不能补救。进程峰值超过 512 MiB
时停止加倍。Linux 峰值包括装载、同进程客户端和结算。`max_room_over`
和 `max_room_late` 分别记录最差单房的工作超时次数和调度超期次数。

房间结束时，`peak_step` 标出工作耗时最长的一步，从 0 开始编号。
同一行的四项耗时（微秒）依次覆盖连接和输入、权威推进、全场状态提取与录像、
消息准备和排队。各项独立取整。验收按未拆分的整步时间判定。

每条赛道取三轮连续通过档位的最小值 `minimum_rooms`。两条赛道都必须达到
`OPENKART_MIN_ROOMS`，默认至少一房。目标设为零时只测量。改变分配器、绑核或
构建设置的实验单独记录。见[实测和限制](../../docs/engine/multiplayer.zh-CN.md#八车房间容量)。
