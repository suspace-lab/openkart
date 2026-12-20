# 启动器共享纹理预览

[English](preview.md) · [事件管道](session.zh-CN.md) · [消息头](../examples/preview/openkart_preview.h) · [Metal 接收端](../examples/preview/metal.m) · [DX12 接收端](../examples/preview/windows/src/main.rs)

想在启动器里嵌入正在玩的比赛时，启动一次 `session`，在自己的窗口里显示游戏提供的 GPU 纹理。画面含 HUD，和游戏窗口使用同一个最终画面合成步骤。游戏把结果另绘到独立纹理，完成后才通知接收端。每帧需要一次额外的 GPU 绘制，无需逐帧读回 CPU 或编码。原游戏窗口仍然存在，键盘焦点和输入归它管理。

## 先运行示例

在包含本接口的发行包根目录执行。示例直接拉起游戏并打开第二个预览窗口。请用自己的配置路径，测试时指定独立的纪录目录。示例不要求修改游戏或安装插件。

macOS 统一内存设备使用以下命令。

```sh
./openkart schema --command session --json
export OPENKART_GHOST_DIR="$(mktemp -d)"
./examples/openkart-preview ./openkart --config "$CONFIG" --windowed
```

Windows 在 PowerShell 中使用以下命令。DX12 接收端还需在 Windows 实机验证。

```powershell
.\openkart.exe schema --command session --json
$env:OPENKART_GHOST_DIR = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
.\examples\openkart-preview.exe .\openkart.exe --config $env:CONFIG --windowed
```

也可将配置参数换成显式的 `--client`、`--region`、`--track`、`--kart` 和 `--character`。参数沿用 `run`，包括存档规则。关闭预览窗口不会替玩家退出游戏。只需车速和圈数时，直接订阅事件即可，避免分配输出纹理。

## 接入自己的启动器

1. 检查离线查询返回的 `preview.schema` 是否为 `openkart.preview/1`，再检查 `preview.backends`。候选后端表示构建具备适配代码，成功收到首帧才算运行时可用。Linux 和 Vulkan 目前没有共享纹理后端，可使用事件管道。无头模式不接受预览选项。
2. 每个子进程创建一个私有端点，执行 `openkart session --preview-v1 ENDPOINT [比赛参数]`。可同时指定 `--events-v1 PIPE` 和事件范围，必须使用不同端点。关闭交互输入，并发消费重定向的标准流。管道传比赛事件，预览端点只传帧通知和归还消息。不要在 JSON 中传像素。
3. 只接受该子进程的消息。先验证长度、版本、来源、槽号、尺寸和格式。每次收到新代号时检查设备和尺寸，重建接收端视图。可按进程、代号、槽号缓存导入的纹理。过期帧也要归还，禁止重新显示。模拟时间和重试轮次用于和事件对齐，帧序号独立于事件序号。
4. 导入并采样纹理。按左上角原点、物理像素、8 位 UNORM 显示，保持宽高比，忽略 alpha，避免额外翻转或重复色彩变换。接收端 GPU 完成读取后才发送归还消息。需要长时间保留时先复制到自有纹理，复制完成后归还。接收端不得向共享输出写入。
5. 游戏最多保留三个槽。全部被占用时跳过预览，连续占满超过五秒且仍在绘制时停止本场预览。无效端点会在开赛前报错。运行中发生断连、导出失败或超时时游戏继续，若启用了事件管道可收到 `previewUnavailable`。不要依赖收到最后一帧或专门的关闭消息。子进程退出时释放所有导入对象和端点。重新连接需要启动新会话。

## 二进制约定

每帧消息的有效载荷固定为 64 字节，小端。偏移单位为字节。参考[头文件](../examples/preview/openkart_preview.h)。

| 偏移 | 类型 | 字段 | 含义 |
|---|---|---|---|
| 0 | 4 字节 | magic | ASCII `OKP1` |
| 4 | u32 | slot | 0 至 2 |
| 8 | u64 | generation | 从 1 开始，设备、尺寸或格式变化时更新 |
| 16 | u64 | sequence | 从 1 开始，允许跳号，跨重试递增 |
| 24 | u64 | episode | 从 0 开始，与事件一致 |
| 32 | f64 | sim_ms | 宿主模拟时间，毫秒 |
| 40、44 | 两个 u32 | width、height | 物理像素 |
| 48 | u32 | format | 1 为 BGRA8Unorm，2 为 RGBA8Unorm |
| 52 | u32 | pid | 游戏进程 ID |
| 56 | u64 | handle | DX12 的子进程句柄值，Metal 为 0 |

归还消息为 24 字节。复制帧的前 24 字节并把 magic 改为 `OKA1`。只会释放代号、槽号和帧序号完全匹配的已就绪槽。重复或过期归还无效。无命令、输入注入、内存访问或素材导出协议。

### macOS

为每场比赛注册以 `org.openkart.preview.` 开头并带 32 位随机十六进制后缀的 Mach 服务，传服务名作为端点。接收 `OKFrameMessage`，核对内核提供的发送者 PID，用随消息传来的端口导入 IOSurface。归还通过消息附带的回复权发送 `OKReleaseMessage`。及时释放每条消息的权利。示例针对非沙盒、统一内存的 Metal 设备和 BGRA 输出，使用兼容旧版的 bootstrap 注册接口。沙盒或受限启动环境可能需要由 launchd 管理服务。

### Windows

若优先选择的 DX12 适配器无法配置呈现表面或创建设备，渲染器会停用预览并按默认设备策略重试一次。重试成功后游戏继续运行。

父进程创建仅本机的双向消息型命名管道，传入子进程继承的同步客户端 HANDLE 十进制值。限制继承范围，启动后立即关闭父进程中的客户端副本。游戏端使用非阻塞模式，帧和归还各占一条消息。用启动时保留的子进程句柄调用 DuplicateHandle 取得共享资源句柄，在同一适配器上调用 OpenSharedHandle，随后关闭副本。交接时 D3D12 资源处于 COMMON 状态，归还前恢复 COMMON 并等待接收端 fence。不要把传来的数值直接当成本进程的有效句柄。示例只应启动可信游戏二进制文件。

## 独立构建与验收

只需复制 `examples/preview`。macOS 用下列命令编译。Windows 在同一目录执行 `cargo build --locked --release --manifest-path windows/Cargo.toml`。

```sh
clang -fobjc-arc -framework AppKit -framework QuartzCore -framework IOSurface \
  -framework Metal metal.m -o openkart-preview
```

验收时检查 HUD 方向和颜色、缩放、暂停、重试、窗口关闭、接收端挂起、设备重建及与遥测共存。退出后确认接收端没有遗留句柄。此版本为本机单人预览，未提供远端传输、无窗口渲染、录制或外部控制。
