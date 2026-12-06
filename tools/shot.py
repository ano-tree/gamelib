"""游戏库界面截图工具。

关键点：必须让 GetWindowRect 与 ImageGrab 使用同一坐标系。
本脚本保持 DPI-unaware（系统虚拟化），两者都返回逻辑像素，坐标一致。
"""
import ctypes
import ctypes.wintypes as wt
import sys
import time

u = ctypes.windll.user32
# 注意：不要调用 SetProcessDpiAwareness，保持默认虚拟化，保证坐标一致

EnumWindowsProc = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)


def enum_windows(keyword):
    res = []

    def cb(h, l):
        b = ctypes.create_unicode_buffer(512)
        u.GetWindowTextW(h, b, 512)
        if keyword in b.value and u.IsWindowVisible(h):
            res.append((h, b.value))
        return True

    u.EnumWindows(EnumWindowsProc(cb), 0)
    return res


def shot(hwnd, out, move=True):
    if move:
        # 固定窗口尺寸并移到屏幕左上角，保证测试坐标稳定
        u.SetWindowPos(hwnd, None, 40, 40, 1240, 800, 0x0004)  # NOZORDER
        u.ShowWindow(hwnd, 9)
        u.SetForegroundWindow(hwnd)
        time.sleep(0.9)

    r = wt.RECT()
    u.GetWindowRect(hwnd, ctypes.byref(r))
    # GetWindowRect 返回逻辑像素，ImageGrab 需要物理像素
    from PIL import ImageGrab
    full = ImageGrab.grab()
    # 物理像素 / 逻辑像素 = 缩放比
    logical_w = u.GetSystemMetrics(0)
    scale = max(1.0, full.width / float(logical_w)) if logical_w else 1.0
    bbox = (
        int(r.left * scale), int(r.top * scale),
        int(r.right * scale), int(r.bottom * scale),
    )
    bbox = (max(0, bbox[0]), max(0, bbox[1]),
            min(full.width, bbox[2]), min(full.height, bbox[3]))
    img = full.crop(bbox)
    img.save(out)
    print(f"saved {out} size={img.size} scale={scale} rect={bbox} full={full.size}")
    return img


if __name__ == "__main__":
    kw = sys.argv[1] if len(sys.argv) > 1 else "游戏库"
    out = sys.argv[2] if len(sys.argv) > 2 else r"C:/Users/Lenovo/AppData/Local/Temp/gl_shot.png"
    wins = enum_windows(kw)
    print("visible:", [(w[0], w[1]) for w in wins])
    if wins:
        shot(wins[0][0], out)
