## 查看和录制 KSV

先用 `openkart api replay inspect --file FILE` 离线查看 KSV。车手序号从 0 开始，
时间单位为毫秒。要求播放时用 `openkart replay play FILE --client DATA`。

仅在要求录制时用 `openkart run --client DATA --track TRACK --record FILE --ghost off --records off`。

录制时不要加 --one-shot。确认输出路径，结束后检查生成的文件。
