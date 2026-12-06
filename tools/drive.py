"""界面交互验证驱动：启动游戏库、移动鼠标/点击、截图。

用法: python drive.py <场景名>
场景在 SCENES 中定义，每个场景是一串 (动作, 参数) + 截图。
"""
import ctypes
import ctypes.wintypes as wt
import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from shot_bmp import grab  # noqa: E402

u = ctypes.windll.user32
try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    pass

TMP = r"C:\Users\Lenovo\AppData\Local\Temp"
EXE = r"D:////游戏列表////游戏库.exe"

EnumWindowsProc = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)


def find_window(keyword="游戏库"):
    res = []

    def cb(h, l):
        b = ctypes.create_unicode_buffer(512)
        u.GetWindowTextW(h, b, 512)
        if keyword in b.value and u.IsWindowVisible(h):
            res.append(h)
        return True

    u.EnumWindows(EnumWindowsProc(cb), 0)
    return res[0] if res else None


def win_rect(h):
    r = wt.RECT()
    u.GetWindowRect(h, ctypes.byref(r))
    return r


def move(x, y):
    u.SetCursorPos(int(x), int(y))
    time.sleep(0.25)


def click(x, y, button="left"):
    u.SetCursorPos(int(x), int(y))
    time.sleep(0.2)
    if button == "left":
        down, up = 0x0002, 0x0004
    else:
        down, up = 0x0008, 0x0010
    u.mouse_event(down, 0, 0, 0, 0)
    time.sleep(0.05)
    u.mouse_event(up, 0, 0, 0, 0)
    time.sleep(0.45)


def shot(name, h, scale=0.5, region=None):
    r = win_rect(h)
    if region:
        x, y, w, hh = region
        grab(r.left + x, r.top + y, w, hh, os.path.join(TMP, name), scale)
    else:
        grab(r.left, r.top, r.right - r.left, r.bottom - r.top, os.path.join(TMP, name), scale)


def launch():
    subprocess.Popen([EXE])
    time.sleep(4.0)
    h = find_window()
    assert h, "窗口未启动"
    u.SetForegroundWindow(h)
    time.sleep(0.6)
    return h


def kill():
    subprocess.run(["taskkill", "/F", "/IM", "gamelib.exe"],
                   capture_output=True)
    time.sleep(0.5)


# DPI 144 → 逻辑 1pt = 1.5 物理像素
S = 1.5


def L(v):
    """逻辑 pt → 物理像素"""
    return v * S


def main():
    scene = sys.argv[1] if len(sys.argv) > 1 else "traffic"
    kill()
    h = launch()
    r = win_rect(h)
    ox, oy = r.left, r.top

    if scene == "traffic":
        # 灯中心：红 26pt / 黄 46pt / 绿 66pt（left 20 + d/2 6 + (d+gap) 20*i）
        move(ox + L(66), oy + L(26))
        shot("t_hover.bmp", h, 1.0, (0, 0, 420, 150))
        # 悬停红灯
        move(ox + L(26), oy + L(26))
        shot("t_hover_red.bmp", h, 1.0, (0, 0, 420, 150))
        # 移出 → 符号消失
        move(ox + L(400), oy + L(300))
        shot("t_out.bmp", h, 1.0, (0, 0, 420, 150))
        print("traffic ok")

    elif scene == "select":
        # 点击第一张卡片 → 出现检查器
        click(ox + L(280), oy + L(200))
        shot("s_select.bmp", h, 0.5)
        # 悬停第二张卡片 → 播放按钮
        move(ox + L(430), oy + L(200))
        shot("s_hover.bmp", h, 1.0, (200, 60, 700, 400))
        print("select ok")

    elif scene == "menu":
        click(ox + L(280), oy + L(200), "right")
        shot("m_context.bmp", h, 0.5)
        # 点空白关闭
        click(ox + L(700), oy + L(600))
        # 打开排序菜单（排序按钮中心 ≈ 1109pt）
        click(ox + L(1109), oy + L(26))
        move(ox + L(1109), oy + L(90))
        shot("m_sort.bmp", h, 0.5)
        print("menu ok")

    elif scene == "dark":
        # 点击主题按钮（中心 ≈ 1075pt）→ 深色
        click(ox + L(1075), oy + L(26))
        time.sleep(0.5)
        shot("d_dark.bmp", h, 0.5)
        click(ox + L(280), oy + L(200))
        shot("d_dark_sel.bmp", h, 0.5)
        print("dark ok")

    elif scene == "dialog":
        # 先点侧栏让窗口获得焦点
        click(ox + L(100), oy + L(100))
        time.sleep(0.3)
        # 列表/网格都居中，x 取 400pt 才落在内容上
        click(ox + L(400), oy + L(200))
        time.sleep(0.5)
        # 检查器分组列表第三行「从库中移除…」中心 y ≈ 611pt
        click(ox + L(1240 - 146), oy + L(611))
        shot("g_dialog.bmp", h, 0.5)
        print("dialog ok")

    elif scene == "list":
        # 切到列表视图（分段控件右半 ≈ 1035pt）
        click(ox + L(1035), oy + L(26))
        time.sleep(0.4)
        click(ox + L(400), oy + L(120))
        shot("l_list.bmp", h, 0.5)
        print("list ok")

    elif scene == "resize":
        # 拖右边缘缩放
        u.SetCursorPos(int(ox + r.right - r.left - 2), int(oy + 400))
        time.sleep(0.2)
        u.mouse_event(0x0002, 0, 0, 0, 0)
        time.sleep(0.1)
        for i in range(10):
            u.SetCursorPos(int(ox + r.right - r.left - 2 - i * 20), int(oy + 400))
            time.sleep(0.05)
        u.mouse_event(0x0004, 0, 0, 0, 0)
        time.sleep(0.6)
        r2 = win_rect(h)
        print("after resize:", r2.right - r2.left, r2.bottom - r2.top)
        shot("r_resize.bmp", h, 0.5)
        print("resize ok")

    elif scene == "max":
        click(ox + L(66), oy + L(26))  # 绿灯 → 最大化
        time.sleep(0.8)
        r2 = win_rect(h)
        print("maximized:", r2.left, r2.top, r2.right, r2.bottom)
        work = wt.RECT()
        u.SystemParametersInfoW(0x0030, 0, ctypes.byref(work), 0)
        print("workarea:", work.left, work.top, work.right, work.bottom)
        shot("x_max.bmp", h, 0.4)
        print("max ok")

    print("done")


if __name__ == "__main__":
    main()
