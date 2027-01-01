"""Exercise the no-argument player in an isolated terminal, without opening a race."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import sys
import termios
import time

master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 25, 92, 0, 0))
before = termios.tcgetattr(slave)
config = Path.cwd() / "session.yaml"
env = dict(PATH=os.environ["PATH"], HOME=os.getcwd(), OPENKART_CONFIG=str(config),
           NO_COLOR="1", TERM="xterm-256color")
child = subprocess.Popen([sys.argv[1]], env=env, stdin=slave, stdout=slave, stderr=slave)


def screen(keys, *labels, direct=False):
    if keys:
        os.write(master, keys.encode())
    data = bytearray()
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        if select.select([master], [], [], 0.1)[0]:
            data.extend(os.read(master, 65536))
        elif child.poll() is not None:
            break
        elif all(label.encode() in data for label in labels):
            assert "保存为默认".encode() not in data
            if direct:
                assert "小屋 · 玩家档案".encode() not in data
            if "小屋 · 玩家档案" in labels:
                for field in ("赛道", "速度档", "圈数", "影子车", "导入旧版计时赛设置"):
                    assert field.encode() not in data, (field, data[-1024:])
            return
    raise AssertionError((labels, data[-1024:]))


try:
    screen("", "输入资源目录", "回车确认")
    if len(sys.argv) > 2:
        screen(sys.argv[2] + "\r", "仅本次使用")
        screen("\r", "主菜单", "计时赛", "驾照考试", "故事模式", "多人游戏", "小屋", "车辆改装", "设置")
        screen("6", "车系", "回车进入改装", "迅  V1  X  9  New  HT  Z7  SR  PRO  R4  G3  E2  C1  其他")
        screen("\x1b", "主菜单")
        screen("1", "影子车")
        screen("7", "个人最佳")
        screen("2", "开启（个人最佳）", "开始比赛")
        screen("7", "个人最佳")
        screen("0", "开始比赛")
        screen("1", "主题", "难度")
        screen("village_R01", "高速公路")
        screen("\r", "高速公路", "开始比赛")
        screen("2", "车系", "竞速", "道具", "Ctrl+G", direct=True)
        screen("cotton4", "棉花糖")
        screen("\r", "高速公路", "棉花糖", "开始比赛", direct=True)
        screen("5", "输入正整数")
        screen("3\r", "高速公路", "棉花糖", "开始比赛")
        screen("\x1b[3~", "已撤销", "棉花糖")
        screen("3", "角色", direct=True)
        screen("brodi", "神秘工头", direct=True)
        screen("\r", "高速公路", "棉花糖", "神秘工头", "开始比赛", direct=True)
        screen("6", "胎印", "护目镜", "喷漆", direct=True)
        screen("\x1b", "自动记住", "高速公路", "棉花糖", "神秘工头", direct=True)
        screen("\x1b", "主菜单")
        screen("1", "高速公路", "棉花糖", "开始比赛")
        cached=json.loads(next(Path(".openkart/cache").glob("*/time-trial.json")).read_text())
        assert cached["track"]=="village_R01" and "laps" not in cached and "ghost" not in cached
        screen("\x1b", "主菜单")
        screen("4", "快速竞速赛", "快速道具赛", "车辆", "角色", "装备")
        for key, label in (("7", "回车选车"), ("8", "角色"), ("9", "胎印")):
            screen(key, label, direct=True)
            screen("\x1b", "快速竞速赛", "快速道具赛", direct=True)
        screen("\x1b", "主菜单")
    os.write(master, b"\x1b")
    assert child.wait(timeout=10) == 0
    assert termios.tcgetattr(slave) == before
    assert not config.exists()
    if len(sys.argv)>2:
        profile=Path.cwd()/"player.json"
        profile.write_text(json.dumps({"format":"openkart.profile/1","character":"brodi","freeRace":{"track":"village_R01","speed":"standard","laps":3},"kart":"GstormXUN","equipment":{"kartItemId":1602,"xunParts":{"engine":30},"colorId":1}}))
        config.write_text("profile: player.json\n")
        child=subprocess.Popen([sys.argv[1],"play","--client",sys.argv[2]],env=env,stdin=slave,stdout=slave,stderr=slave)
        screen("", "主菜单")
        screen("7", "游戏配置", "查看当前配置", "更换资源目录")
        screen("\x1b", "主菜单")
        screen("5", "小屋 · 玩家档案", "修改昵称", "车辆", "角色", "装备", "故事与驾照进度", "神秘工头", "已改装")
        screen("2", "Ctrl+G", "回车选车")
        screen("\x1b", "小屋", "修改昵称")
        screen("3", "角色", "名称后缀")
        screen("\x1b", "小屋", "修改昵称")
        screen("1", "输入昵称")
        screen("青柠 racer\r", "青柠 racer", "档案已保存")
        assert json.loads(profile.read_text())["equipment"]=={"colorId":1}
        garage=profile.with_name("player.json.garage.json")
        assert json.loads(garage.read_text())["GstormXUN"]["equipment"]["xunParts"]["engine"]==30
        screen("\x1b", "主菜单")
        screen("1", "赛道", "速度档", "圈数", "影子车", "城镇 高速公路")
        screen("6", "胎印", "红色喷漆", direct=True)
        screen("\x1b", "开始比赛", "城镇 高速公路", direct=True)
        screen("3", "角色", direct=True)
        screen("\x1b", "开始比赛", "神秘工头", direct=True)
        screen("2", "Ctrl+G", direct=True)
        screen("GstormXUN", "已改装", "稀有", "引擎")
        screen("\x07", "性能部件", "档位")
        screen("2", "可分配性能点 15")
        screen("\x1b[F\r", "性能加点", "0/15")
        screen("4", "普通行驶加速度", "最高速度")
        screen("\r", "选择点数", "+5")
        screen("\x1b[F\r", "5/15", "剩余 10")
        build=json.loads(garage.read_text())["GstormXUN"]["equipment"]
        assert build["xunProgression"]["skills"][0] == {"id":1,"points":5}
        assert build["xunParts"]["engine"] == 30
        screen("0", "将当前车辆的性能和外观")
        screen("y", "性能部件", "原厂")
        screen("\x1b", "GstormXUN", "Ctrl+G", "Gstorm 迅")
        screen("\r", "Gstorm 迅", "开始比赛")
        screen("\x1b", "主菜单")
        saved=json.loads(profile.read_text())
        assert saved["nickname"]=="青柠 racer" and saved["equipment"]=={"colorId":1,"kartItemId":1602} and saved["kart"]=="GstormXUN"
        assert json.loads(garage.read_text()) == {}
        screen("5", "小屋 · 玩家档案")
        screen("4", "胎印", "红色喷漆")
        other = Path.cwd() / "other.json"
        other.write_bytes(profile.read_bytes())
        config.write_text("profile: other.json\n")
        screen("0", "卸下全部装备？")
        screen("y", "修改后自动保存到档案", "卸下全部装备")
        assert json.loads(profile.read_text())["equipment"] == {"kartItemId": 1602}
        assert json.loads(other.read_text()) == saved
        config.write_text("profile: player.json\n")
        profile.write_bytes(other.read_bytes())
        screen("\x1b", "小屋 · 玩家档案")
        screen("4", "胎印", "红色喷漆")
        # A concurrent edit of the garage changes the joint revision.
        garage.write_text("{ }")
        screen("0", "卸下全部装备？")
        screen("y", "stale_revision", "小屋 · 玩家档案")
        assert json.loads(profile.read_text()) == saved
        assert garage.read_text() == "{ }"
        # Progress must use the same player as the cabin even if another
        # process switches the YAML reference while this menu is open.
        pack = hashlib.sha256((Path(sys.argv[2]) / "aaa.pk").read_bytes()).hexdigest()
        saved["progress"] = {pack: {"story": {"passed": ["extra1:11"]},
                                    "lessons": {"exams": {}, "school": {}}}}
        profile.write_text(json.dumps(saved))
        config.write_text("profile: other.json\n")
        screen("5", "extra1:11")
        screen("\x1b", "小屋 · 玩家档案")
        screen("\x1b", "主菜单")
        os.write(master,b"\x1b")
        assert child.wait(timeout=10)==0
        assert termios.tcgetattr(slave)==before
finally:
    if child.poll() is None:
        child.kill()
        child.wait()
    os.close(master)
    os.close(slave)
