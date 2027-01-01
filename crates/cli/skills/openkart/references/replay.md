## KSV 录像

| 请求 | 操作 |
| --- | --- |
| 看一段录像 | inspect 核对时长，再用 replay play 打开窗口 |
| 取某一刻的数据 | inspect 核对人数，再用 sample 取样 |
| 和录像里的车手比赛 | 走幽灵挑战，需要预检 |
| 把自己的比赛录下来 | 在比赛预检里加 --record |

### 查看或取样

先用 `openkart api replay inspect --file FILE` 离线读取 riders 和 durationMs。
核对人数和时长再执行有条件的播放。时间换算成毫秒，车手索引从零开始。
`openkart replay play FILE --client DATA --at-ms 12000 --view chase` 从第 12 秒播放。
桌面回放可加 --fps-limit 120 限制绘制帧率，--rate 单独控制播放速度。
--view 只选 chase 或 overview。桌面播放不支持 --rider，需用 Tab 切车手；
`openkart api replay sample --file FILE --at-ms 12000 --rider 1` 只取样，不播放。

### 录制

--record 仅适用于现场桌面比赛。与无窗口、截图、故事、直连和严格计划互斥。
要求冲突就先问，不要擅自只完成一半。--records off 只禁用个人纪录，不影响显式导出。

将目标文件交给预检，已存在时让玩家换文件名。
`openkart run --dry-run --one-shot --client DATA --track TRACK --record FILE`。
单局只导出指定的录像，跳过默认配置和个人纪录。
预检不会测试输出目录写权限。确认 execution.recordRequested 为 true 后，只删除 --dry-run 启动。
同屏时 scope.localDrivers 是参赛人数，scope.recording.riders 是拟导出的车手数。KSV 只录主车手。要求录下双方时说明限制并停下。
首场完成时才尝试导出。核对结算的 recording 为 saved 和实际文件，未完成不能说已保存。

### 幽灵挑战

与幽灵竞速需要读取录像，去掉 --one-shot，先核对将继承的配置。指定 KSV 用 --ghost FILE --records off。
挑战个人最佳用 --ghost best --records local，可能更新个人纪录。玩家禁止写纪录时先说明冲突。
预检不会读取个人最佳，scope.personalBestChecked 为 false，不能确认已有幽灵。scope.launchRecords 表示启动后的访问权限，readWrite 可能写入。只想看录像时用上方的 replay play。
