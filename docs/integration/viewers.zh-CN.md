# 托管会话与预览

[English](viewers.md) · [共享纹理](preview.zh-CN.md) · [会话通道](session.zh-CN.md)

## 单张 PNG

单图预览、展厅和两种复盘入口均需用 `--client DIR` 或 `--content DIR` 指定一个目录。
内容包使用限定 ID。内容包追车复盘需要单车手录像，赛道、车辆、物理和规则须与竞赛元数据一致。
追车视角使用录像中的角色。刚体模型按座位锚点装配，没有角色动画、车辆特效和涂装表。

```sh
openkart api render preview --client "$PACK" --region "$REGION" --kind kart \
  --id "$KART" --size 640x480 --output "$NEW_PNG"
```

从本地目录选择精确 ID。宽高各为 1–4096 物理像素。车辆可用
`--kart-item-id ROW` 校验目录行与模型的对应关系。车辆和角色按包围盒自动取景，
采用斜侧视角和透明背景。赛道从场景几何生成俯视图，缺少可用场景时返回
`unsupported`。命令不启动比赛或打开个人纪录。目标必须是已有目录下的新 PNG
绝对路径，原子写入且禁止覆盖。`openkart.render-result/1` 返回尺寸、视角、后端和文件信息。

## 无窗托管

```sh
openkart session --host hosted --render-size 960x640 --render-fps 60 \
  --events-v1 "$EVENTS" --control-v1 "$CONTROL" --preview-v1 "$FRAMES" \
  --input-v1 "$INPUT" --config "$CONFIG" --records off
```

宿主创建并发消费的独立端点，指定固定物理尺寸和 15–120 fps。游戏不建窗口，
将画面与 HUD 直接合成到共享槽位。遵循[各平台的导入和归还规则](preview.zh-CN.md)。
每一代先导入首帧，消费端 GPU 读完后归还，作为就绪确认。未确认或持续占满槽位
超过五秒会超时。从控制端 hello 开始每 250 毫秒发送一次心跳。所有者断开或一秒
未收到心跳时清空驾驶输入并结束会话。

统一内存的 Mac 上可运行 [Unix 宿主示例](../../examples/session_control.py)。
它使用临时纪录目录，导入首帧、短按油门、暂停并退出。Windows 可参考
[WinUI 接入骨架](../../examples/preview/windows/WinUI.md)。

```sh
work=$(mktemp -d)
export OPENKART_GHOST_DIR="$work/records"
clang -DHOSTED -dynamiclib -fobjc-arc -framework AppKit -framework Metal \
  -framework QuartzCore -framework IOSurface examples/preview/metal.m -o "$work/host.dylib"
export METAL_HOST="$work/host.dylib"
python3 examples/session_control.py "$OPENKART" --config "$CONFIG"
python3 examples/session_control.py "$OPENKART" --client "$PACK" --region "$REGION" \
  --showroom --kart "$KART" --character "$CHARACTER"
python3 examples/session_control.py "$OPENKART" --client "$PACK" --replay "$KSV"
```

## 展厅与复盘

保留上述选项到 `--preview-v1` 为止，用以下任一组替换驾驶、配置与比赛选项。
两种模式都使用第 0 轮，发送 `displayReady`，禁止驾驶输入且不读写个人纪录。

- `--showroom (--client DIR | --content DIR) --region REGION --kart ID --character ID [--rider-color ROW]`
- `--replay FILE (--client DIR | --content DIR) [--region REGION] [--at-ms N] [--rate R] [--view chase|overview]`

使用[控制消息](session.zh-CN.md#桌面控制与输入)。心跳、退出、离开、暂停和恢复省略 `args`。

| 模式 | 操作 | `args` 字段 |
|---|---|---|
| 展厅 | `setDisplay` | 完整替换，必填 `kart`、`character`，可选数字 `color`、`uniformId`、`plateId`、`decalId` |
| 展厅 | `orbit` | 归一化拖动位置 `x`、`y` 各 0–1，缩放 `zoom` 为 0.5–2 |
| 复盘 | `pause`、`resume` | 无 |
| 复盘 | `seek` | 录像时长内的 `positionMs` |
| 复盘 | `setRate` | `rate` 为 0.1–8 |
| 复盘 | `selectRider` | 从 0 开始的 `rider` |

拖动时宿主只保留最新目标，松手后发送精确定位。定位、切车手和展厅操作会递增
`revision`。用回执中的 `generation` 和 `firstSequence` 过滤已排队的旧帧，
丢弃的帧也需归还。复盘以 `playback` 发送时间、时长、暂停状态、倍率、车手、
速度和修订号。复盘全程静音，不运行竞赛物理。

两个复盘入口都默认使用 `--view chase`。3D 追尾相机跟随所选车手，
`selectRider` 会立即切换跟拍目标。播放器用本地资源包装配录像中的每辆车与角色，
根据相邻位姿推算速度和转向。若缺少车辆或角色，可改用 `--view overview`
查看全赛道和所选车手的位置标记。

只读追车也会核对竞赛身份和物理版本。旧录像缺少身份、多车录像缺少逐车映射，
或本地车辆物理已改变时，可用 `--view overview` 查看位置。

使用内容包俯视时，KSV 赛道键必须唯一匹配本地限定 ID，且场景可读。
若录像带竞赛赛道信息，两者还须一致。缺少竞赛元数据的旧录像及多车录像也能
查看所选车手的位置，无需车手模型或相同物理版本。若赛道几何已改变，标记可能偏离路面。
俯视不能用于认定个人最佳或挑战资格。

追尾回放按录像中的加速和漂移标记触发有对应动画资源的车辆特效。播放器每隔 25 毫秒采样一次，
重建最近 1.5 秒的胎印和漂移粒子。轨迹没有车轮接地数据，胎印位置按车身姿态估算。
回放省略刹车和碰撞特效。气球取自车手装备栏。若录像包含 OpenKart 扩展信息，
还能读取首位车手的炫光、胎印贴图和尾焰装备。

本机窗口可用 `openkart replay play FILE --client DIR` 或
`openkart session --replay FILE --client DIR`。拖动底部进度条定位，
空格暂停或恢复，左右键跳转五秒，上下键变速，Tab 切车手，Esc 关闭。

## 独立录制

实时比赛追加 `--record FILE`，只在首个完整结束轮尝试另存 KSV。即使
`--records off` 或成绩慢于最佳也能保存，重试不会覆盖。结算事件和最终摘要中的
`recording` 可能为 `saved`、`unfinished`、`noSamples`、`exists`、
`encodeFailed` 或 `writeFailed`。个人最佳仍单独由 `recordSaved`、
`ghostSaved` 和 `reasonCode` 表示。
