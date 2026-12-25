## 查看和录制 KSV

先用 `openkart api replay inspect --file FILE` 离线读取 riders 和 durationMs。
核对人数和时长再执行有条件的播放。时间换算成毫秒，车手索引从零开始。
`openkart replay play FILE --client DATA --at-ms 12000 --view chase` 从第 12 秒播放。
--view 只选 chase 或 overview。桌面播放不支持 --rider，需用 Tab 切车手；
`openkart api replay sample --file FILE --at-ms 12000 --rider 1` 只取样，不播放。

### 录制

--record 仅适用于现场桌面比赛。与无窗口、截图、故事、直连和严格计划互斥。
要求冲突就先问，不要擅自只完成一半。--records off 只禁用个人纪录，不影响显式导出。

将目标文件交给预检，已存在时让玩家换文件名。
`openkart run --dry-run --one-shot --client DATA --track TRACK --record FILE`。
单局只导出指定的录像，跳过默认配置和个人纪录。
预检不会测试输出目录写权限。确认 execution.recordRequested 为 true 后，只删除 --dry-run 启动。
首场完成时才尝试导出。核对结算的 recording 为 saved 和实际文件，未完成不能说已保存。
