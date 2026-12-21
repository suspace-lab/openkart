# 静态直连比赛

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

房间支持 2–8 个自动驾驶客户端，等待加载 120 秒。每次认证后客户端会原子替换本地邀请文件，请保证目录可写。重连时直接重跑同一命令，旧副本失效。竞速阶段连续缺输入超过 250 步（约 4 秒）判 DNF，含重启和重新加载耗时。主机只在内存结算一场，退出后凭证失效。若在主机轮换成功到客户端落盘之间被杀，客户端可能丢失新凭证。

在 POSIX 主机上运行独立进程验收。每次会打印临时日志目录，包含已失效的测试凭证。服务端的 host_us 依次为模拟步耗时 P50、P95、P99、最大值，包含接入轮询、输入、模拟和快照入队，不含睡眠。流量是 Quinn UDP 统计，重连时服务端另记旧连接。客户端收到一致赛果和收据后回送确认并打印赛果。

```sh
python3 crates/direct/tests/process.py 2
python3 crates/direct/tests/process.py 8
python3 crates/direct/tests/process.py 8 --dnf
cargo test --locked -p openkart-direct --lib -- --include-ignored --test-threads=1
```

进程测试均杀掉 1 号再重连，最后一组还会暂停 8 号进程并检查超时。单元测试中的 TCP/UDP 夹具只用于可重复的延迟、丢包和乱序矩阵。
