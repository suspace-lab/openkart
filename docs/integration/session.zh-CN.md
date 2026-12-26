# 本机比赛事件接口

[English](session.md) · [Python 示例](../../examples/session.py)

需要嵌入实时画面时，单独使用[共享纹理预览](preview.zh-CN.md)，也可以和本页的事件管道一起启用。

启动器可直接启动发行包中的程序，订阅本场比赛。IPC 指进程间通信。这里用父进程传给游戏的专用管道，游戏只写事件。无需改源码、加载插件或开放端口。普通 `run` 没有事件流。已经运行的游戏不接受事后连接。

## 快速接入

先在离线环境查询 `eventStream`。如果查询失败、缺少该字段或版本不兼容，可以继续使用 `run`。下例用 Python 3.9 以上的标准库，环境变量由调用方提供。

```sh
openkart schema --command session --json
python3 examples/session.py "$OPENKART" --config "$CONFIG" --events-scope lifecycle
python3 examples/session.py "$OPENKART" --client "$PACK" --region "$REGION" \
  --track "$TRACK" --kart "$KART" --character "$CHARACTER" --headless --ticks 400
```

省略 `--headless --ticks 400` 即可启动桌面比赛。示例通过 `watch(binary, args, on_event)` 回调交付事件，并行排空标准输出、错误流和事件管道。未指定 `--config` 时使用临时配置。示例隔离继承的纪录目录，默认 `--records off`，如需保留桌面成绩，显式传 `--records local --records-dir DIR`。回调或协议失败单独报告，保留子进程退出码。默认六小时超时，超时不会终止游戏。lifecycle 只要求匹配会话主版本。


| 需求 | 接口 | 数据和权限 |
|---|---|---|
| 查目录、改配置或档案 | `api` | 每次调用返回一个 JSON，沿用文件校验和修订检查 |
| 只看比赛状态 | `session --events-scope lifecycle` | 只发状态事件，跳过驾驶和路线采样 |
| 仪表盘、赛后分析 | `session --events-scope drive`（默认） | 另发逻辑动作、观测和区间统计 |
| 精确逐步推进、并行训练 | `openkart-rl` | 调用方驱动无头环境，保留原有批处理和快照接口 |

## 管道约定

1. 每次启动创建独立匿名管道。执行 `openkart session --events-v1 PIPE [run 参数]`。Unix 传入十进制写端文件描述符，至少为 3。Windows 传入可继承的写端 HANDLE 十进制值，使用继承白名单。不要传文件名、标准流或其副本。
2. 父进程在启动后立即关闭自己的写端，持续读取 UTF-8 JSON Lines。若重定向 stdout 或 stderr，需并行读取两者。比赛参数、配置、存档、结算 JSON、诊断和退出码与 `run` 相同。无人值守时将 stdin 接到空设备。
3. 校验首条 `hello`、版本、子进程 ID 和序号。同一主版本可以增加字段和事件，应忽略未知项。缺失 `end`、残行或序号跳变表示订阅不完整。不能据此判断比赛失败，应检查进程退出码和结算。

每条记录都有 `schema=openkart.session/1`、`type`、`sessionId`（当前子进程 ID，只在本次启动有效）、`seq`（从 0 连续递增）及宿主在产生时标记的 `episode`（初始为 0）、`simMs`。暂停菜单和结果页重开均清空本轮计数，模拟钟可以延续。`end.hostCalls` 统计本轮驾驶调用，含首次和同刻输入，`episodeAdvances` 统计首次之后时间增加的次数，不含完赛动画。无头 `--ticks 1` 为 1 次调用、0 次推进，模拟钟为 0。

`end` 独立取得最终轮次。`observationComplete` 说明观察是否持续到结束，`observationReason` 为空、`engineRead` 或 `lifecycleOverflow`，`coalescedSteps` 累计因采样间隔或积压合并的普通步。比赛正常结束但 `summaryWritten=false` 表示标准输出回执失败，重试前应核对退出码与存档。生命周期队列独立保留最近 1,024 条状态事件。溢出时丢弃最早的排队事件，累计到 `end.lifecycleGaps` 并标记观察不完整。即使关闭存档，`settled.raceMetadata` 也包含本次配装及 `performanceModified`。

| 事件 | 时机和含义 |
|---|---|
| `hello` | 管道就绪，尚未保证资源加载成功。含协议描述、所选 `scope`、`capabilities`、`driveSchema` 和 `clock`。无头为 `fixed` 并附 `tickMs`，窗口为 `desktop` |
| `ready` | 加载成功，报告实际时代、速度、模式、圈数、记录策略和能力 |
| `started` | 本轮首次推进，包含起跑前阶段 |
| `paused`、`resumed` | 暂停或恢复，清空之前的持键状态 |
| `reset` | 接受了手动回到检查点的请求，轮次不变 |
| `retry` | 重新开跑成功，先递增轮次并清空本轮状态，随后可收到新的 `started` |
| `step` | 仅 drive，见下节 |
| `finished` | 本轮冲线，窗口可能仍在展示结算或接受重试 |
| `settled` | 每轮冲线后的存档回执，禁用纪录时也发送 |
| `resultsReady` | 桌面展示和音频完成，可重试或关闭结果 |
| `previewUnavailable` | 可选画面预览失败或断开，继续推送事件 |
| `unavailable` | 驾驶采样失败，生命周期事件和比赛继续 |
| `end` | 本次进程的比赛结果。字段 `outcome` 为 `finished`、`quit`、`tickLimit` 或 `error` |

参数或管道校验失败可能没有事件。加载失败可以直接从 `hello` 到 `end`。读取线程应尽快返回，把耗时绘制交给其他线程。游戏使用有界队列，常规采样间隔为 50 毫秒模拟时间。消费者繁忙时合并观测，保留区间统计。末步和回位动作可提前采样。写管道由单独线程负责，退出时最多等 200 毫秒。断连、阻塞或进程异常时允许丢失尾部。

## 与 RL 共用的驾驶数据

`openkart.drive/1` 由运行时定义。每个 `step` 包含以下数据。

- `simMs` 是宿主模拟时钟。重试按 `episode` 分段，计时成绩使用 `elapsedMs` 和 `finishMs`。
- `actionMask` 表示采样时提交给宿主的逻辑持键。位 0 到 7 依次为前进、刹车、左、右、漂移、加速、瞬间加速、切换槽位。采样间的短按可能不可见。
- `observation` 含位置、速度向量、车体坐标轴、车速、圈数、路段、距离、道具槽、能量、加速状态、接地、逆行、冲线、漂移、碰撞累计、阶段、计时和回位。按 `aheadDistances` 排列的 `ahead` 为车体右、上、前方向的位移，路线缺口为 `null`。
- `status` 的 `advanced`、`collisions` 和 `driftStarts` 统计距上次交付的推进、碰撞及漂移开始次数。`ticks` 累计本轮时间前进的调用次数，首帧为原点。桌面帧长可变，不可将其直接换算成 RL 固定步数。`terminated` 代表冲线，优先于达到上限的 `truncated`。未冲线时 `finishMs` 为 `null`。

示例的 `raw_row(hello, step)` 按声明顺序还原 RL 原始 48 个观测值和 7 个状态值。桌面会合并相邻采样，训练和精确回放应使用 RL 的逐步接口。管道不接收指令，不提供画面、共享纹理、资源导出或回放写入。后续扩展应单独声明权限和版本，现有订阅不会自动获得新权限。

## 每轮结算与按需遥测

加载成功会在首次 `started` 前发出 `ready`。按 `episode` 区分轮次。冲线时先发
`finished`，再发 `settled`。后者的 `eligibility` 表示比赛规则资格。分别检查
`saveAttempted`、`recordSaved`、`ghostSaved`、`newRecord`、`reasonCode` 与
`finishMs`。个人纪录成功后，影子文件仍可能写入失败。桌面完赛后等待
`resultsReady: true` 再重试或关闭，已完赛的无头比赛在 `settled` 内直接标记。
提前退出、未冲线重开或达到步数上限都不会产生新的结算。

```sh
python3 examples/session.py "$OPENKART" --config "$CONFIG" --events-scope lifecycle \
  --events-extra hud --events-extra edges --events-extra wheels --events-hz wheels=30
openkart schema --protocol openkart.wheels/1 --json
```

`hello.topics` 列出实际主题、版本、稳定级、时基、速率和上限。事件仍用
`openkart.session/1` 信封，扩展事件携带 `topicSchema`。每个主题只能选择一次。
仅已订阅的 HUD 和轮组接受 1–60 Hz，默认 20 Hz。未知、重复和越界请求均会报错。
每行含换行最多 16384 字节。

- 稳定版 `openkart.hud/1` 直接使用生命周期和驾驶反馈。阶段、倒计时步数或小喷
  窗口变化时立即发快照。按模拟钟插值 `countdownRemainingMs`，暂停时冻结。
  未知的锚点、最佳圈速或就绪状态为 null。`gaugeFull` 为满槽回执。
- 稳定版 `openkart.edges/1` 按宿主实际提交分批，每批最多 32 个边沿。
  同刻按下和抬起按 `edgeSeq` 顺序处理。清键记录含 `clearReason`。
  根据来源 `inputSource`、最终 `heldMask` 和累计遗漏边沿数 `gaps` 重新同步。
- 实验版 `openkart.wheels/1` 按驾驶员视角给出 frontLeft、frontRight、rearLeft、
  rearRight。缺样的轮为 null，离地轮的 `contact` 为 false，测量值为空。
  压缩比为 0–1，差分取单次物理更新，按 `deltaTimeMs` 换算为每秒变化率。
  法线和接触点用世界坐标及原生单位，倾角为法线与世界 +Y 轴的夹角，单位为度。
  漂移持续时间和加速剩余时间用毫秒。

生命周期独立保留。普通 HUD 与轮组各保留最新值，HUD 变化和输入批次各保留 32 条。
普通扩展采样的墙钟预算为每秒 512 KiB。末条报告 `coalescedHud`、
`coalescedWheels`、`edgeGaps` 和 `throttledSamples`。

## 桌面控制与输入

[Unix 示例](../../examples/session_control.py) 启动窗口、短按油门、暂停再退出。
运行 `python3 examples/session_control.py "$OPENKART" --config "$CONFIG"`。
事件管道始终单向。启用事件后可用 `--control-v1 ENDPOINT`，再用
`--input-v1 ENDPOINT` 授予独占驾驶权。[无窗托管比赛](viewers.zh-CN.md)要求同时提供这两个端点。复盘与展厅禁止驾驶输入。
分别传入 Unix 无名阻塞式流 socketpair 的文件描述符或 Windows 本机私有双向消息
管道的客户端句柄，均用十进制。Windows 启动器应只允许当前用户、拒绝远程客户端，
每条消息发一行。不可复用标准流、预览确认或事件端点。限制子进程继承范围，
父进程随后关闭子端。

两个实验通道均为 UTF-8 JSONL，每行含换行最多 4096 字节。分别持续读取。
核对各通道和事件 hello 的 `launchId` 一致，每个请求都带上该值。整数上限为
2⁵³−1。未知字段、操作或主版本将被拒绝。通过 `schema --protocol openkart.control/1`
或 `openkart.input/1` 查询示例。将下方 `fromHello` 替换为实际值。

```json
{"schema":"openkart.control/1","launchId":"fromHello","id":1,"episode":0,"op":"heartbeat"}
{"schema":"openkart.input/1","launchId":"fromHello","inputSeq":1,"episode":0,"focusEpoch":1,"timeMs":0,"event":{"kind":"focusGained","heldMask":0}}
```

从启动起每 250 毫秒发一次心跳，加载和暂停期间也要发送。命令 ID 为递增正整数。
最近 64 个结果可按相同请求重取，包括重试后已换轮的原请求。过期 ID、冲突 ID 和
旧轮请求均会拒绝。应答含 `id`、`applied`、`code`、`episode`、`state`、
`simMs`、`generation` 和 `resultsReady`。32 条命令队列满时返回 `busy`。
`pause` 和 `resume` 设置目标状态，`reset` 在比赛中回位，`retry` 重开，
`leave` 放弃当前比赛，`dismiss` 关闭已就绪的结果，`exit` 退出。
任一授权通道 EOF 或控制心跳缺失一秒即撤销授权、清键、暂停，交回本地玩家，
不自动重连。单独关闭事件读端不影响控制。

`inputSeq` 为跨轮连续正整数，`timeMs` 是单调相对时间。新焦点代从空按键开始。
`logicalAction` 传动作位名称，`keyCode` 传规范绑定键名，`down` 为布尔值。
游戏按自身时钟应用，按批次反馈 `appliedThrough` 与 `appliedSimMs`。
指针传左上角原点的归一化 `x`、`y`、`inside` 与当前预览 `generation`
（无预览为 0）。点击同时传 `button: "left"` 和 `down`。越界也要发送释放。
序号缺口、旧代、无效输入、256 条队列溢出、`focusLost`、`releaseAll`、暂停
或重试均清掉持键和待提交输入。恢复时递增焦点代，重新按键。

受控比赛默认 `--records off`。显式选择 `--records local` 仍按相同规则判断资格，
在结果和存档元数据标记 `host`、`inputSource` 和 `controlUsed`。
可用 `--records-dir` 进一步隔离目录。
