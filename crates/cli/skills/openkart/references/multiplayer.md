## 加入直连房间

先确认房主提供的地址、赛道、邀请文件和证书指纹。不要把邀请内容贴进聊天。

直连房间用 `openkart run --client DATA --track TRACK --connect HOST:PORT --invite FILE --pin HEX`。
使用独立确认的指纹。房间提供规则文件时加 --rules FILE。

直连需要桌面窗口。不要加 --one-shot、--headless 或用 check 代替连接。
