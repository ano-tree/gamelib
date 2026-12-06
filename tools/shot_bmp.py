"""纯 ctypes 截屏（无第三方依赖），输出 BMP。

用法: python shot_bmp.py 输出路径 [x y w h]   （省略则全屏，物理像素）
"""
import ctypes
import ctypes.wintypes as wt
import struct
import sys

user32 = ctypes.windll.user32
gdi32 = ctypes.windll.gdi32
try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    user32.SetProcessDPIAware()

SRCCOPY = 0x00CC0020
DIB_RGB_COLORS = 0


def grab(x, y, w, h, out, scale=1.0):
    hdc_screen = user32.GetDC(0)
    ow = max(1, int(w * scale))
    oh = max(1, int(h * scale))
    hdc_mem = gdi32.CreateCompatibleDC(hdc_screen)
    hbmp = gdi32.CreateCompatibleBitmap(hdc_screen, ow, oh)
    old = gdi32.SelectObject(hdc_mem, hbmp)
    gdi32.SetStretchBltMode(hdc_mem, 3)  # HALFTONE
    gdi32.StretchBlt(hdc_mem, 0, 0, ow, oh, hdc_screen, x, y, w, h, SRCCOPY)
    w, h = ow, oh

    class BITMAPINFOHEADER(ctypes.Structure):
        _fields_ = [
            ("biSize", wt.DWORD), ("biWidth", wt.LONG), ("biHeight", wt.LONG),
            ("biPlanes", wt.WORD), ("biBitCount", wt.WORD), ("biCompression", wt.DWORD),
            ("biSizeImage", wt.DWORD), ("biXPelsPerMeter", wt.LONG),
            ("biYPelsPerMeter", wt.LONG), ("biClrUsed", wt.DWORD), ("biClrImportant", wt.DWORD),
        ]

    bmi = BITMAPINFOHEADER()
    bmi.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    bmi.biWidth = w
    bmi.biHeight = -h  # top-down
    bmi.biPlanes = 1
    bmi.biBitCount = 32
    bmi.biCompression = 0

    buf = ctypes.create_string_buffer(w * h * 4)
    gdi32.GetDIBits(hdc_mem, hbmp, 0, h, buf, ctypes.byref(bmi), DIB_RGB_COLORS)

    gdi32.SelectObject(hdc_mem, old)
    gdi32.DeleteObject(hbmp)
    gdi32.DeleteDC(hdc_mem)
    user32.ReleaseDC(0, hdc_screen)

    px = buf.raw
    row_size = w * 3
    pad = (4 - row_size % 4) % 4
    out_px = bytearray()
    stride = w * 4
    for i in range(h):
        row = px[i * stride:(i + 1) * stride]
        line = bytearray(row_size)
        line[0::3] = row[0::4]  # B
        line[1::3] = row[1::4]  # G
        line[2::3] = row[2::4]  # R
        out_px += line
        if pad:
            out_px += b"\x00" * pad
    data = bytes(out_px)

    with open(out, "wb") as f:
        f.write(b"BM")
        f.write(struct.pack("<IHHI", 54 + len(data), 0, 0, 54))
        f.write(struct.pack("<IiiHHIIiiII", 40, w, -h, 1, 24, 0, len(data), 2835, 2835, 0, 0))
        f.write(data)
    print("saved", out, w, "x", h)


if __name__ == "__main__":
    out = sys.argv[1]
    if len(sys.argv) >= 6:
        sc = float(sys.argv[6]) if len(sys.argv) >= 7 else 1.0
        grab(int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5]), out, sc)
    else:
        sw = user32.GetSystemMetrics(0)
        sh = user32.GetSystemMetrics(1)
        grab(0, 0, sw, sh, out)
