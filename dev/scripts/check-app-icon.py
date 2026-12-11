"""Check ICO alpha/gradient and exact executable resources with native loading.

Run with a Windows Python containing Pillow (Inkscape's bundled Python suffices).
This opens the PE only as resource data; it does not start the application.
"""
import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import io
import json
from pathlib import Path
import struct

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
SIZES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)


class IconInfo(c.Structure):
    _fields_ = [("icon", w.BOOL), ("x", w.DWORD), ("y", w.DWORD),
                ("mask", w.HBITMAP), ("color", w.HBITMAP)]


class Bitmap(c.Structure):
    _fields_ = [("type", w.LONG), ("width", w.LONG), ("height", w.LONG),
                ("stride", w.LONG), ("planes", w.WORD), ("bits", w.WORD),
                ("pixels", c.c_void_p)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--executable", type=Path, required=True)
    args = parser.parse_args()
    ico = (ROOT / "assets/icons/app-icon-grad.ico").read_bytes()
    assert struct.unpack_from("<HHH", ico) == (0, 1, len(SIZES))
    pngs = []
    result = []
    for index, edge in enumerate(SIZES):
        width, height, colors, reserved, planes, depth, length, offset = struct.unpack_from(
            "<BBBBHHII", ico, 6 + index * 16)
        assert (width or 256, height or 256, colors, reserved, planes, depth) == (edge, edge, 0, 0, 1, 32)
        png = ico[offset:offset + length]
        image = Image.open(io.BytesIO(png))
        assert image.mode == "RGBA" and image.size == (edge, edge)
        pixels = list(image.getdata())
        # At 16 px the SVG's two-unit margin occupies less than one pixel;
        # edge antialiasing legitimately gives the corners partial alpha.
        assert all(image.getpixel(point)[3] < 255 for point in
                   ((0, 0), (edge - 1, 0), (0, edge - 1), (edge - 1, edge - 1)))
        assert any(p[3] == 0 for p in pixels), "Missing transparent negative space"
        assert any(0 < p[3] < 255 for p in pixels), "Missing antialiased alpha"
        colors = {p[:3] for p in pixels if p[3] == 255}
        assert len(colors) > 8, "Gradient lost"
        pngs.append(png)
        result.append({"edge": edge, "opaque_colors": len(colors),
                       "transparent": sum(p[3] == 0 for p in pixels),
                       "partial_alpha": sum(0 < p[3] < 255 for p in pixels)})

    kernel = c.WinDLL("kernel32", use_last_error=True)
    user = c.WinDLL("user32", use_last_error=True)
    gdi = c.WinDLL("gdi32", use_last_error=True)
    kernel.LoadLibraryExW.argtypes = [w.LPCWSTR, w.HANDLE, w.DWORD]
    kernel.LoadLibraryExW.restype = w.HMODULE
    kernel.FindResourceW.argtypes = [w.HMODULE, c.c_void_p, c.c_void_p]
    kernel.FindResourceW.restype = w.HANDLE
    kernel.SizeofResource.argtypes = [w.HMODULE, w.HANDLE]
    kernel.SizeofResource.restype = w.DWORD
    kernel.LoadResource.argtypes = [w.HMODULE, w.HANDLE]
    kernel.LoadResource.restype = w.HANDLE
    kernel.LockResource.argtypes = [w.HANDLE]
    kernel.LockResource.restype = c.c_void_p
    kernel.FreeLibrary.argtypes = [w.HMODULE]
    user.LoadImageW.argtypes = [w.HINSTANCE, c.c_void_p, w.UINT, c.c_int, c.c_int, w.UINT]
    user.LoadImageW.restype = w.HANDLE
    user.GetIconInfo.argtypes = [w.HICON, c.POINTER(IconInfo)]
    user.DestroyIcon.argtypes = [w.HICON]
    gdi.GetObjectW.argtypes = [w.HANDLE, c.c_int, c.c_void_p]
    gdi.DeleteObject.argtypes = [w.HANDLE]
    module = kernel.LoadLibraryExW(str(args.executable.resolve()), None, 0x22)
    assert module, c.WinError(c.get_last_error())
    try:
        def resource(kind, identity):
            found = kernel.FindResourceW(module, identity, kind)
            assert found, c.WinError(c.get_last_error())
            length = kernel.SizeofResource(module, found)
            loaded = kernel.LoadResource(module, found)
            assert loaded
            address = kernel.LockResource(loaded)
            assert address
            return c.string_at(address, length)

        group = resource(14, 1)
        assert struct.unpack_from("<HHH", group) == (0, 1, len(SIZES))
        assert len(group) == 6 + len(SIZES) * 14
        for index, (edge, png) in enumerate(zip(SIZES, pngs)):
            entry = struct.unpack_from("<BBBBHHIH", group, 6 + index * 14)
            assert (entry[0] or 256, entry[1] or 256, entry[4], entry[5], entry[6]) == (edge, edge, 1, 32, len(png))
            assert resource(3, entry[7]) == png, "PE icon differs from generated ICO"
            icon = user.LoadImageW(module, 1, 1, edge, edge, 0)
            assert icon, c.WinError(c.get_last_error())
            info = IconInfo()
            try:
                assert user.GetIconInfo(icon, c.byref(info))
                bitmap = Bitmap()
                assert gdi.GetObjectW(info.color, c.sizeof(bitmap), c.byref(bitmap))
                assert (bitmap.width, bitmap.height, bitmap.bits) == (edge, edge, 32)
                result[index]["native_loaded"] = True
            finally:
                if info.color:
                    assert gdi.DeleteObject(info.color)
                if info.mask:
                    assert gdi.DeleteObject(info.mask)
                assert user.DestroyIcon(icon)
    finally:
        assert kernel.FreeLibrary(module)
    print(json.dumps({"executable": str(args.executable.resolve()),
                      "exe_sha256": hashlib.sha256(args.executable.read_bytes()).hexdigest(),
                      "ico_sha256": hashlib.sha256(ico).hexdigest(), "checks": result}, indent=2))


if __name__ == "__main__":
    main()
