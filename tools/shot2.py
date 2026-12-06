"""窗口内容截图（使用 PrintWindow，可靠地抓取完整窗口，不受屏幕裁切影响）。"""
import ctypes
import ctypes.wintypes as wt
import sys
import time

u = ctypes.windll.user32
gdi = ctypes.windll.gdi32
user32 = ctypes.windll.user32

try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    pass


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", wt.DWORD), ("biWidth", ctypes.c_long), ("biHeight", ctypes.c_long),
        ("biPlanes", wt.WORD), ("biBitCount", wt.WORD), ("biCompression", wt.DWORD),
        ("biSizeImage", wt.DWORD), ("biXPelsPerMeter", ctypes.c_long),
        ("biYPelsPerMeter", ctypes.c_long), ("biClrUsed", wt.DWORD), ("biClrImportant", wt.DWORD),
    ]


class BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", BITMAPINFOHEADER), ("bmiColors", wt.DWORD * 3)]


def enum_windows(keyword):
    proc = ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    res = []

    def cb(h, l):
        b = ctypes.create_unicode_buffer(512)
        u.GetWindowTextW(h, b, 512)
        if keyword in b.value and u.IsWindowVisible(h):
            res.append((h, b.value))
        return True

    u.EnumWindows(proc(cb), 0)
    return res


def grab(hwnd, out):
    r = wt.RECT()
    u.GetWindowRect(hwnd, ctypes.byref(r))
    w, h = r.right - r.left, r.bottom - r.top
    if w <= 0 or h <= 0:
        print("bad size")
        return

    hdc = u.GetWindowDC(hwnd)
    memdc = gdi.CreateCompatibleDC(hdc)
    bmp = gdi.CreateCompatibleBitmap(hdc, w, h)
    gdi.SelectObject(memdc, bmp)

    # PW_RENDERFULLCONTENT = 2
    ok = u.PrintWindow(hwnd, memdc, 2)

    bi = BITMAPINFO()
    bi.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    bi.bmiHeader.biWidth = w
    bi.bmiHeader.biHeight = -h  # 负数 = 自上而下
    bi.bmiHeader.biPlanes = 1
    bi.bmiHeader.biBitCount = 32
    bi.bmiHeader.biCompression = 0

    buf = ctypes.create_string_buffer(w * h * 4)
    gdi.GetDIBits(memdc, bmp, 0, h, buf, ctypes.byref(bi), 0)

    from PIL import Image
    img = Image.frombuffer("RGBA", (w, h), buf, "raw", "BGRA", 0, 1).convert("RGB")
    img.save(out)

    gdi.DeleteObject(bmp)
    gdi.DeleteDC(memdc)
    u.ReleaseDC(hwnd, hdc)
    print(f"saved {out} size={img.size} printwindow_ok={ok}")


if __name__ == "__main__":
    kw = sys.argv[1] if len(sys.argv) > 1 else "游戏库"
    out = sys.argv[2] if len(sys.argv) > 2 else r"C:/Users/Lenovo/AppData/Local/Temp/gl_pw.png"
    wins = enum_windows(kw)
    print("visible windows:", [(w[0], w[1]) for w in wins])
    if wins:
        u.ShowWindow(wins[0][0], 9)
        u.SetForegroundWindow(wins[0][0])
        time.sleep(0.8)
        grab(wins[0][0], out)
