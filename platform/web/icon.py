"""Draws the program icon: a hexagon holding a waveform. python icon.py <file.png> <size> [margin]"""
import struct, sys, zlib

def draw(n, margin):
    rows, s = [], 3
    for y in range(n):
        row = bytearray([0])
        for x in range(n):
            t = [0, 0, 0, 0]
            for sy in range(s):
                for sx in range(s):
                    dx = ((x + (sx + .5) / s) / n * 2 - 1) / margin
                    dy = ((y + (sy + .5) / s) / n * 2 - 1) / margin
                    if max(abs(dx) * .866 + abs(dy) * .5, abs(dy)) > .88:
                        continue
                    i = (dx + .66) / .22
                    bar = 0 <= i < 6 and i % 1 < .6 and abs(dy) < [.25, .55, .8, .45, .65, .3][int(i)] * .75
                    for k, v in enumerate((24, 26, 32) if bar else (255, 176, 66)):
                        t[k] += v
                    t[3] += 1
            row += bytes([*(v // max(t[3], 1) for v in t[:3]), t[3] * 255 // (s * s)])
        rows.append(bytes(row))
    chunk = lambda k, d: struct.pack('>I', len(d)) + k + d + struct.pack('>I', zlib.crc32(k + d))
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', n, n, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(b''.join(rows), 9)) + chunk(b'IEND', b'')

open(sys.argv[1], 'wb').write(draw(int(sys.argv[2]), float(sys.argv[3]) if len(sys.argv) > 3 else 1))
