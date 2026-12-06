"""游戏库交互自动化测试：真实鼠标点击 + 状态验证。"""
import ctypes
import ctypes.wintypes as wt
import json
import os
import sys
import time

u = ctypes.windll.user32
EnumWindowsProc = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)

# 设为 Per-Monitor DPI aware：所有坐标 API 返回物理像素，与游戏库一致
try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    u.SetProcessDPIAware()

CONFIG = r"D:\游戏列表\.gamelibrary.json"


def find_window(keyword="游戏库"):
    res = []

    def cb(h, l):
        b = ctypes.create_unicode_buffer(512)
        u.GetWindowTextW(h, b, 512)
        if keyword in b.value and u.IsWindowVisible(h):
            res.append(h)
        return True

    u.EnumWindows(EnumWindowsProc(cb), 0)
    return res


def client_rect(hwnd):
    """返回逻辑尺寸（设计单位，与游戏库内部一致）"""
    r = wt.RECT()
    u.GetClientRect(hwnd, ctypes.byref(r))
    scale = (u.GetDpiForWindow(hwnd) if hasattr(u, "GetDpiForWindow") else 96) / 96.0
    return (r.right - r.left) / scale, (r.bottom - r.top) / scale


def client_origin(hwnd):
    """客户区在屏幕上的位置（逻辑坐标）"""
    r = wt.RECT()
    u.GetWindowRect(hwnd, ctypes.byref(r))
    # 减去边框
    return r.left, r.top


def logical_to_screen(hwnd, lx, ly):
    """逻辑坐标(设计单位) → 屏幕物理坐标"""
    dpi = u.GetDpiForWindow(hwnd) if hasattr(u, "GetDpiForWindow") else 96
    scale = dpi / 96.0
    # 客户区原点的物理屏幕坐标
    pt = wt.POINT(0, 0)
    u.ClientToScreen(hwnd, ctypes.byref(pt))
    return int(pt.x + lx * scale), int(pt.y + ly * scale), scale


def click_logical(hwnd, lx, ly, delay=0.6):
    sx, sy, scale = logical_to_screen(hwnd, lx, ly)
    u.SetCursorPos(sx, sy)
    time.sleep(0.25)
    u.mouse_event(0x0002, 0, 0, 0, 0)  # LEFTDOWN
    time.sleep(0.06)
    u.mouse_event(0x0004, 0, 0, 0, 0)  # LEFTUP
    time.sleep(delay)
    return sx, sy


def load_config():
    try:
        with open(CONFIG, encoding="utf-8") as f:
            return json.load(f)
    except Exception:
        return {}


def save_config(c):
    with open(CONFIG, "w", encoding="utf-8") as f:
        json.dump(c, f, ensure_ascii=False, indent=2)


def shot(hwnd, out):
    from PIL import ImageGrab
    r = wt.RECT()
    u.GetWindowRect(hwnd, ctypes.byref(r))
    img = ImageGrab.grab(bbox=(r.left, r.top, r.right, r.bottom))
    img.save(out)
    return out


def click_phys(hwnd, cx_phys, cy_phys, delay=0.6):
    """使用客户区物理坐标点击（与程序内部命中区域坐标系一致）"""
    pt = wt.POINT(0, 0)
    u.ClientToScreen(hwnd, ctypes.byref(pt))
    sx, sy = pt.x + int(cx_phys), pt.y + int(cy_phys)
    u.SetCursorPos(sx, sy)
    time.sleep(0.25)
    u.mouse_event(0x0002, 0, 0, 0, 0)
    time.sleep(0.06)
    u.mouse_event(0x0004, 0, 0, 0, 0)
    time.sleep(delay)
    return sx, sy
