# 直连比赛

两台机器使用相同版本、相同 P3563 资源。在仓库根目录构建，设置各自的资源路径和隔离目录。

```sh
cargo build --locked -p openkart-direct --bins
export OPENKART_GHOST_DIR=/tmp/ok-m3b-ghosts
mkdir -p "$OPENKART_GHOST_DIR"
export OPENKART_TEST_P3563_DATA=/path/to/original/Data
```

主机开放 UDP 4555。最后一个参数是待创建的邀请目录，每局用新目录。

```sh
target/debug/direct-server 0.0.0.0:4555 2 village_R01 "$OPENKART_TEST_P3563_DATA" /tmp/kart-room
```

主机保留 `1.json`，通过私密通道把 `2.json` 交给第二台机器。各端通过可信通道核对主机打印的 `pin=` 后的 SHA-256，填到下面的 PIN。客户端先校验邀请里的证书指纹，再由 rustls 仅信任这张证书并验证 openkart.local。主机也运行一个客户端。

```sh
# 机器 A
target/debug/direct-client 127.0.0.1:4555 village_R01 "$OPENKART_TEST_P3563_DATA" /tmp/kart-room/1.json "$PIN"
# 机器 B，换成 A 的真实地址和本地邀请路径
target/debug/direct-client 192.168.1.10:4555 village_R01 "$OPENKART_TEST_P3563_DATA" ./2.json "$PIN"
```

房间支持 2–8 个自动驾驶客户端，等待加载 120 秒。每次认证后客户端会原子替换本地邀请文件，请保证目录可写。重连时直接重跑同一命令，旧副本失效。竞速阶段连续缺输入超过 250 步（约 4 秒）判 DNF，含重启和重新加载耗时。客户端同步写入并原子替换邀请后发送 Saved。仅在尚未收到 Saved、旧连接已关闭、轮换后 4 秒内且未 DNF 时，上一代可重领同一新凭证一次。该窗口仍需保密旧凭证，网络断开检测过慢或连续崩溃可能错过窗口。主机退出后所有邀请失效。

同一客户端命令换用 watch.json 即可只读观战（一个独立凭证，席位号 0）。Start 和全量基准按序到达，末步 first + end − 1 与 go 决定阶段。随后输出各车快照、可靠事件和相同赛果。观战连接不进入输入或加载列表。

每个邀请目录内 results.wal 独占追加完整赛果及 SHA-256，再追加提交标记，两次均同步落盘。重启后运行 `target/debug/direct-server --recover /tmp/kart-room/results.wal`，自动完成完整的待提交记录并列出可重发的赛果；截断行或校验失败会报错，保留原文件供修复。恢复范围仅为结算，不恢复比赛进程或网络连接。

在 POSIX 主机上运行独立进程验收。每次会打印临时日志目录，包含已失效的测试凭证。服务端的 host_us 依次为模拟步耗时 P50、P95、P99、最大值，包含接入轮询、输入、模拟和快照入队，不含睡眠。流量是 Quinn UDP 统计，重连时服务端另记旧连接。客户端收到一致赛果和收据后回送确认并打印赛果。

```sh
python3 crates/direct/tests/process.py 2
python3 crates/direct/tests/process.py 8
python3 crates/direct/tests/process.py 8 --dnf
cargo test --locked -p openkart-direct --lib -- --include-ignored --test-threads=1
```

进程测试均杀掉 1 号再重连，最后一组还会暂停 8 号进程并检查超时。单元测试中的 TCP/UDP 夹具只用于可重复的延迟、丢包和乱序矩阵。

## 动态赛道、接触、道具和组队

主机、车手和观战端均使用同版本程序。移动路面、EventAnimator、障碍物和 ForceZone 随赛道自动启用。其他地图物件和故事模式仍拒绝准入。以下示例使用 desert_I01 的起点附近作为箱位。将同一配置文件放在各端，邀请和 PIN 仍按上面的步骤分发。

```sh
cat > /tmp/kart-rules.json <<'JSON'
{"contact":true,"teams":[1,2],"items":{"seed":683,"boxes":[[535.3,30.2,-638.59]]}}
JSON
target/debug/direct-server --rules /tmp/kart-rules.json 0.0.0.0:4555 2 desert_I01 "$OPENKART_TEST_P3563_DATA" /tmp/desert-room
# 在另一终端启动。第二名车手用 2.json，观战用 watch.json
target/debug/direct-client --rules /tmp/kart-rules.json 127.0.0.1:4555 desert_I01 "$OPENKART_TEST_P3563_DATA" /tmp/desert-room/1.json "$PIN"
```

三个顶层字段均可省略，默认穿车、个人赛、无道具。teams 按发车位升序提供每车队号（1–8，至少两队）。items 需要 u32 种子和 1–4096 个有限世界坐标三元组，数组下标为箱号。箱位按顺序以小端 f64 计算 SHA-256。清单校验队伍、接触开关、种子和箱位摘要。多房间的 --rules 只在第一个五参数组前指定一次，配置应用于进程内所有房间，队号数量须匹配各房间人数。

静态无接触、无道具个人赛沿用本车预测和输入回放。其他比赛只按可靠流中的完整权威快照更新，每三步一次，并在首步、重连、观战接入和结算时发送基准。车手按主机路线采样自动转向，道具模式每八步尝试按一次换槽键。观战端没有驾驶权限。事件按局和 ID 去重。此模式增加带宽与输入响应延迟，不支持客户端物理回滚。演示驾驶策略无法保证每条赛道完赛。

运行 `python3 crates/direct/tests/process.py 2 --m6` 验证上述配置，包括中途观战、杀掉车手再重连、逐步比对共同快照、接触和道具事件、恢复和篡改拒绝。host_us 统计主机线程整步工作时间，over16 统计工作超过 16 ms，late16 统计超过计划步末时间，tx/rx B/s 为所有连接（含被替换连接）累计 UDP 字节除以模拟时长。恢复命令无需配置文件，按 RaceId 输出含 teams 的完整赛果。

## 多房间与容量复测

同一进程可重复传入五个参数，每组一个新目录和独立 UDP 地址，例如：

```sh
target/debug/direct-server \
  127.0.0.1:4555 2 village_R01 "$OPENKART_TEST_P3563_DATA" /tmp/kart-a \
  127.0.0.1:4556 8 village_R01 "$OPENKART_TEST_P3563_DATA" /tmp/kart-b
cargo test --locked --release -p openkart-direct --lib m5_ -- --include-ignored --test-threads=1 --nocapture
```

每局独占房间线程、Tokio 运行时、证书、世界、邀请和 WAL。某局等待落盘时，其他局照常运行；所有局结束后进程汇总退出状态。进程崩溃会中断所有未完成比赛。

在 macOS 用 ps 取样。SOAK 使用同一份预加载资源轮换 2–8 车，模拟输入后断流至 DNF，按固定步推进，编码快照并排空内存发送队列，结算后释放世界。CAP 使用真实回环 QUIC，8 车一房，逐档运行至 16 房（release 额外测试 32 房）。每档统计所有房间的整步微秒数 P50/P95/P99/max，over 为工作耗时超过 16 ms，late 为从计划步起点算起超期的次数。RSS 和 CPU 包含同进程压测客户端，CPU 按单核 100% 计。结果只适用于该负载，部署前需在目标硬件上复测。
