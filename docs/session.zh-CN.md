# 本机比赛事件接口

[English](session.md) · [Python 示例](../examples/session.py)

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

`end` 独立取得最终轮次。`observationComplete` 说明观察是否持续到结束，`observationReason` 为空、`queueFull` 或 `engineRead`，`coalescedSteps` 累计因采样间隔或积压合并的普通步。比赛正常结束但 `summaryWritten=false` 表示标准输出回执失败，重试前应核对退出码与存档。

| 事件 | 时机和含义 |
|---|---|
| `hello` | 管道就绪，尚未保证资源加载成功。含协议描述、所选 `scope`、`capabilities`、`driveSchema` 和 `clock`。无头为 `fixed` 并附 `tickMs`，窗口为 `desktop` |
| `started` | 本轮首次推进，包含起跑前阶段 |
| `paused`、`resumed` | 暂停或恢复，清空之前的持键状态 |
| `reset` | 接受了手动回到检查点的请求，轮次不变 |
| `retry` | 重新开跑成功，先递增轮次并清空本轮状态，随后可收到新的 `started` |
| `step` | 仅 drive，见下节 |
| `finished` | 本轮冲线，窗口可能仍在展示结算或接受重试 |
| `previewUnavailable` | 可选画面预览失败或断开，继续推送事件 |
| `unavailable` | 采样失败或队列溢出，停止观察，比赛继续 |
| `end` | 本次进程的比赛结果。字段 `outcome` 为 `finished`、`quit`、`tickLimit` 或 `error` |

参数或管道校验失败可能没有事件。加载失败可以直接从 `hello` 到 `end`。读取线程应尽快返回，把耗时绘制交给其他线程。游戏使用有界队列，常规采样间隔为 50 毫秒模拟时间。消费者繁忙时合并观测，保留区间统计。末步和回位动作可提前采样。写管道由单独线程负责，退出时最多等 200 毫秒。断连、阻塞或进程异常时允许丢失尾部。

## 与 RL 共用的驾驶数据

`openkart.drive/1` 由运行时定义。每个 `step` 包含以下数据。

- `simMs` 是宿主模拟时钟。重试按 `episode` 分段，计时成绩使用 `elapsedMs` 和 `finishMs`。
- `actionMask` 表示采样时提交给宿主的逻辑持键。位 0 到 7 依次为前进、刹车、左、右、漂移、加速、瞬间加速、切换槽位。采样间的短按可能不可见。
- `observation` 含位置、速度向量、车体坐标轴、车速、圈数、路段、距离、道具槽、能量、加速状态、接地、逆行、冲线、漂移、碰撞累计、阶段、计时和回位。按 `aheadDistances` 排列的 `ahead` 为车体右、上、前方向的位移，路线缺口为 `null`。
- `status` 的 `advanced`、`collisions` 和 `driftStarts` 统计距上次交付的推进、碰撞及漂移开始次数。`ticks` 累计本轮时间前进的调用次数，首帧为原点。桌面帧长可变，不可将其直接换算成 RL 固定步数。`terminated` 代表冲线，优先于达到上限的 `truncated`。未冲线时 `finishMs` 为 `null`。

示例的 `raw_row(hello, step)` 按声明顺序还原 RL 原始 48 个观测值和 7 个状态值。桌面会合并相邻采样，训练和精确回放应使用 RL 的逐步接口。管道不接收指令，不提供画面、共享纹理、资源导出或回放写入。后续扩展应单独声明权限和版本，现有订阅不会自动获得新权限。
