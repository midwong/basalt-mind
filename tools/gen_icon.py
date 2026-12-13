#!/usr/bin/env python3
"""生成 assets/basalt.ico（16 & 32 px：深色圆角底 + 青色上升条 + 橙色高光）。

用法: python tools/gen_icon.py
"""
import os
import struct

BG_TOP = (0x1E, 0x1E, 0x28)
BG_BOT = (0x2B, 0x2B, 0x38)
TEAL = [(0x2F, 0x8F, 0x74), (0x3F, 0xB8, 0x92), (0x55, 0xE0, 0xA8)]
ORANGE = (0xFF, 0x8A, 0x4C)


def inside_rounded(x, y, size, r):
    """圆角矩形判定：四个角用半径 r 的圆弧裁掉。"""
    if r <= 0:
        return True
    lo, hi = r, size - 1 - r
    if x < r and y < r:
        return (x - r) ** 2 + (y - r) ** 2 <= r * r
    if x > hi and y < r:
        return (x - hi) ** 2 + (y - r) ** 2 <= r * r
    if x < r and y > hi:
        return (x - r) ** 2 + (y - hi) ** 2 <= r * r
    if x > hi and y > hi:
        return (x - hi) ** 2 + (y - hi) ** 2 <= r * r
    return True


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(len(a)))


def render(size):
    r = 7 if size >= 32 else 4
    if size >= 32:
        bars = [(6, 3, 7), (13, 3, 12), (20, 3, 17)]
        base = 25
    else:
        bars = [(3, 2, 4), (7, 2, 7), (11, 2, 10)]
        base = 12

    px = {}
    for y in range(size):
        t = y / (size - 1)
        bg = lerp(BG_TOP, BG_BOT, t)
        for x in range(size):
            if not inside_rounded(x, y, size, r):
                px[(x, y)] = (0, 0, 0, 0)
                continue
            col = bg
            for i, (bx, bw, bh) in enumerate(bars):
                if bx <= x < bx + bw and base - bh <= y < base:
                    col = ORANGE if (i == len(bars) - 1 and y == base - bh) else TEAL[i]
            px[(x, y)] = (col[0], col[1], col[2], 255)
    return px


def image_blob(size, px):
    """BITMAPINFOHEADER + XOR 位图(自下而上 BGRA) + 全不透明 AND mask。"""
    hdr = struct.pack('<IiiHHIIiiII', 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    xor = bytearray()
    for y in range(size - 1, -1, -1):
        for x in range(size):
            rr, gg, bb, aa = px[(x, y)]
            xor += bytes((bb, gg, rr, aa))
    mask_row = ((size + 31) // 32) * 4
    mask = b'\x00' * (mask_row * size)
    return hdr + bytes(xor) + mask


def build(path):
    sizes = [16, 32]
    blobs = [(s, image_blob(s, render(s))) for s in sizes]
    header = struct.pack('<HHH', 0, 1, len(blobs))
    entries = b''
    data = b''
    offset = len(header) + 16 * len(blobs)
    for s, blob in blobs:
        entries += struct.pack('<BBBBHHII', s % 256, s % 256, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
        data += blob
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, 'wb') as f:
        f.write(header + entries + data)
    print(f'written {path} ({os.path.getsize(path)} bytes)')


if __name__ == '__main__':
    build(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'assets', 'basalt.ico'))