#!/usr/bin/env python3
"""
Builds a patched zhCN/data.win from the user's original Cat Goes Fishing data.win
without redistributing any game assets.

Strategy (zero chunk-relocation risk):
  1. Decode original TXTR[1] (2048x2048 2zoq/fioq) to preserve the 14 EMBI icons intact
     at their original pixel coordinates in the top-left (0, 0)-(2048, 2048) area.
  2. Render all 10 FONTs (ASCII 32..127 + all glyphs used in zh-CN.json) into the
     lower/right area of a 4096x4096 PNG via Windows System.Drawing (render_font_atlas.ps1).
  3. Append the new PNG and new FONT[0..9] structures (sorted glyph tables for binary search)
     to the end of a COPY of data.win.
  4. Patch only the 10 fixed-size FONT pointers, 10 font TPAG entries, TXTR[1] entry,
     and FORM/AUDO sizes in place. All other game chunks and pointers stay bit-identical.
"""
import argparse
import bz2
import json
import os
import struct
import subprocess
import tempfile
import zlib


# ---------------------------------------------------------------------------
# Pure-Python GameMaker QOIF ("fioq" / "2zoq") decoder
# Op constants match UndertaleModTool QoiConverter.cs
# ---------------------------------------------------------------------------
def decode_2zoq_to_rgba(blob: bytes) -> tuple[int, int, bytearray]:
    magic, w, h, _hdr_val = struct.unpack_from("<4sHHI", blob, 0)
    if magic != b"2zoq":
        raise ValueError(f"Expected 2zoq magic, got {magic!r}")
    dec = bz2.decompress(blob[12:])
    fmagic, fw, fh, flen = struct.unpack_from("<4sHHI", dec, 0)
    if fmagic != b"fioq" or fw != w or fh != h:
        raise ValueError(f"Unexpected fioq header: {fmagic!r} {fw}x{fh}")
    src = dec[12:12 + flen]
    total = w * h
    out = bytearray(total * 4)
    idx = [(0, 0, 0, 0)] * 64
    r = g = b = a = 0
    run = 0
    p = 0
    n = len(src)

    def sx(v: int, bits: int) -> int:
        sign = 1 << (bits - 1)
        return (v ^ sign) - sign

    for px in range(total):
        if run > 0:
            run -= 1
        elif p < n:
            b1 = src[p]; p += 1
            if (b1 & 0xC0) == 0x00:  # QOI_INDEX
                r, g, b, a = idx[b1 & 0x3F]
            elif (b1 & 0xE0) == 0x40:  # QOI_RUN_8
                run = b1 & 0x1F
            elif (b1 & 0xE0) == 0x60:  # QOI_RUN_16
                b2 = src[p]; p += 1
                run = (((b1 & 0x1F) << 8) | b2) + 32
            elif (b1 & 0xC0) == 0x80:  # QOI_DIFF_8
                r = (r + sx((b1 >> 4) & 3, 2)) & 0xFF
                g = (g + sx((b1 >> 2) & 3, 2)) & 0xFF
                b = (b + sx(b1 & 3, 2)) & 0xFF
            elif (b1 & 0xE0) == 0xC0:  # QOI_DIFF_16
                b2 = src[p]; p += 1
                m = (b1 << 8) | b2
                r = (r + sx((m >> 8) & 0x1F, 5)) & 0xFF
                g = (g + sx((m >> 4) & 0x0F, 4)) & 0xFF
                b = (b + sx(m & 0x0F, 4)) & 0xFF
            elif (b1 & 0xF0) == 0xE0:  # QOI_DIFF_24
                b2 = src[p]; b3 = src[p + 1]; p += 2
                m = (b1 << 16) | (b2 << 8) | b3
                r = (r + sx((m >> 15) & 0x1F, 5)) & 0xFF
                g = (g + sx((m >> 10) & 0x1F, 5)) & 0xFF
                b = (b + sx((m >> 5) & 0x1F, 5)) & 0xFF
                a = (a + sx(m & 0x1F, 5)) & 0xFF
            elif (b1 & 0xF0) == 0xF0:  # QOI_COLOR
                if b1 & 8: r = src[p]; p += 1
                if b1 & 4: g = src[p]; p += 1
                if b1 & 2: b = src[p]; p += 1
                if b1 & 1: a = src[p]; p += 1
            else:
                raise ValueError(f"Unknown fioq opcode {b1:#x} at {p-1}")
            # GM QOI hash: ((r ^ g ^ b ^ a) & 63)
            hpos = (r ^ g ^ b ^ a) & 63
            idx[hpos] = (r, g, b, a)
        o = px * 4
        out[o] = r; out[o + 1] = g; out[o + 2] = b; out[o + 3] = a
    return w, h, out


# ---------------------------------------------------------------------------
# Pure-Python PNG reader/writer (8-bit RGBA, non-interlaced)
# ---------------------------------------------------------------------------
def read_png_rgba(path: str) -> tuple[int, int, bytearray]:
    with open(path, "rb") as f:
        data = f.read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    pos = 8
    idat = bytearray()
    w = h = color_type = bit_depth = 0
    while pos < len(data):
        ln = struct.unpack_from(">I", data, pos)[0]
        ctype = data[pos + 4:pos + 8]
        payload = data[pos + 8:pos + 8 + ln]
        pos += 12 + ln
        if ctype == b"IHDR":
            w, h, bit_depth, color_type, _, _, _ = struct.unpack(">IIBBBBB", payload)
            if bit_depth != 8 or color_type != 6:
                raise ValueError(f"Expected 8-bit RGBA PNG, got depth={bit_depth} type={color_type}")
        elif ctype == b"IDAT":
            idat.extend(payload)
        elif ctype == b"IEND":
            break
    raw = zlib.decompress(bytes(idat))
    stride = w * 4
    out = bytearray(w * h * 4)
    p = 0
    for y in range(h):
        flt = raw[p]; p += 1
        row_start = y * stride
        for x in range(stride):
            v = raw[p]; p += 1
            a = out[row_start + x - 4] if x >= 4 else 0
            b = out[row_start - stride + x] if y > 0 else 0
            c = out[row_start - stride + x - 4] if (y > 0 and x >= 4) else 0
            if flt == 0:
                out[row_start + x] = v
            elif flt == 1:
                out[row_start + x] = (v + a) & 0xFF
            elif flt == 2:
                out[row_start + x] = (v + b) & 0xFF
            elif flt == 3:
                out[row_start + x] = (v + ((a + b) >> 1)) & 0xFF
            elif flt == 4:
                pa = abs(b - c)
                pb = abs(a - c)
                pc = abs(a + b - 2 * c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                out[row_start + x] = (v + pr) & 0xFF
            else:
                raise ValueError(f"Unsupported PNG filter {flt}")
    return w, h, out


def write_png_rgba(w: int, h: int, rgba: bytes) -> bytes:
    def chunk(ctype: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(ctype + payload) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + ctype + payload + struct.pack(">I", crc)

    stride = w * 4
    raw = bytearray((stride + 1) * h)
    dst = 0
    for y in range(h):
        raw[dst] = 0
        raw[dst + 1:dst + 1 + stride] = rgba[y * stride:(y + 1) * stride]
        dst += 1 + stride
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=6)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")


def collect_chars_from_json(json_path: str) -> str:
    with open(json_path, "r", encoding="utf-8") as f:
        obj = json.load(f)
    chars = set()

    def walk(v):
        if isinstance(v, str):
            chars.update(v)
        elif isinstance(v, dict):
            for val in v.values():
                walk(val)
        elif isinstance(v, list):
            for val in v:
                walk(val)

    for sec in ("exact", "prefix", "templates"):
        if sec in obj:
            walk(obj[sec])
    # Always sort for deterministic output
    return "".join(sorted(c for c in chars if ord(c) >= 32 and ord(c) <= 0xFFFF))


def align_up(buf: bytearray, align: int = 16) -> int:
    rem = len(buf) % align
    if rem:
        buf.extend(b"\x00" * (align - rem))
    return len(buf)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--input", required=True, help="Original data.win path")
    ap.add_argument("--lang", required=True, help="Translation JSON path (e.g. lang/zh-CN.json)")
    ap.add_argument("--output", required=True, help="Output patched data.win path")
    ap.add_argument("--font", default="Microsoft YaHei", help="Windows font family name")
    ap.add_argument("--atlas-width", type=int, default=4096, help="New TXTR[1] width")
    ap.add_argument("--atlas-height", type=int, default=0, help="New TXTR[1] height (0 = auto-pick 4096/8192)")
    ap.add_argument("--save-preview-png", default="", help="Optional debug PNG path")
    args = ap.parse_args()

    script_dir = os.path.dirname(os.path.abspath(__file__))
    render_ps1 = os.path.join(script_dir, "render_font_atlas.ps1")

    with open(args.input, "rb") as f:
        orig = f.read()
    buf = bytearray(orig)

    # Parse chunks
    pos = 8
    chunks = {}
    while pos < len(buf):
        name = buf[pos:pos + 4].decode("ascii")
        size = struct.unpack_from("<I", buf, pos + 4)[0]
        chunks[name] = (pos + 8, size)
        pos += 8 + size

    # 1. Decode original TXTR[1] (2048x2048) to preserve EMBI icons at their exact pixels
    tx_off, _ = chunks["TXTR"]
    tx_cnt = struct.unpack_from("<I", buf, tx_off)[0]
    tx_ptrs = struct.unpack_from(f"<{tx_cnt}I", buf, tx_off + 4)
    tx1_entry = tx_ptrs[1]
    scaled, mips, orig_len, orig_w, orig_h, orig_idx, orig_ptr = struct.unpack_from("<7I", buf, tx1_entry)
    print(f"Original TXTR[1]: {orig_w}x{orig_h}, len={orig_len}, ptr={orig_ptr:#x}")
    ow, oh, orig_rgba = decode_2zoq_to_rgba(bytes(buf[orig_ptr:orig_ptr + orig_len]))
    print(f"Decoded original TXTR[1]: {ow}x{oh} ({len(orig_rgba)} bytes)")

    # 2. Collect characters and render font atlas via PowerShell System.Drawing
    chars = collect_chars_from_json(args.lang)
    print(f"Unique chars in {args.lang}: {len(chars)} (CJK={sum(1 for c in chars if ord(c) >= 0x2E80)})")

    with tempfile.TemporaryDirectory() as td:
        chars_file = os.path.join(td, "chars.txt")
        base_rgba_file = os.path.join(td, "base_txtr1.rgba")
        atlas_png = os.path.join(td, "atlas.png")
        metrics_json = os.path.join(td, "metrics.json")
        with open(chars_file, "w", encoding="utf-8") as f:
            f.write(chars)
        with open(base_rgba_file, "wb") as f:
            f.write(orig_rgba)

        atlas_h = args.atlas_height
        if atlas_h <= 0:
            # Estimate conservatively: >250 unique glyphs needs 4096x8192 headroom for all 7 font sizes
            atlas_h = 8192 if len(chars) > 250 else 4096
        cmd = [
            "powershell", "-NoProfile", "-ExecutionPolicy", "Bypass",
            "-File", render_ps1,
            "-CharsFile", chars_file,
            "-OutAtlasPng", atlas_png,
            "-OutMetricsJson", metrics_json,
            "-BaseRgbaFile", base_rgba_file,
            "-BaseWidth", str(ow),
            "-BaseHeight", str(oh),
            "-FontFamily", args.font,
            "-AtlasWidth", str(args.atlas_width),
            "-AtlasHeight", str(atlas_h),
            "-StartY", str(oh + 4),
        ]
        subprocess.run(cmd, check=True)

        with open(atlas_png, "rb") as f:
            png_bytes = f.read()
        with open(metrics_json, "r", encoding="utf-8-sig") as f:
            metrics = json.load(f)

    aw, ah = metrics["atlasW"], metrics["atlasH"]
    if args.save_preview_png:
        os.makedirs(os.path.dirname(os.path.abspath(args.save_preview_png)), exist_ok=True)
        with open(args.save_preview_png, "wb") as f:
            f.write(png_bytes)
        print(f"Saved preview PNG: {args.save_preview_png}")
    print(f"Encoded new TXTR[1] PNG: {aw}x{ah}, {len(png_bytes)} bytes")

    # 3. Append PNG to end of data.win copy and patch TXTR[1] table entry in place
    png_off = align_up(buf, 128)
    buf.extend(png_bytes)
    struct.pack_into("<7I", buf, tx1_entry, scaled, mips, len(png_bytes), aw, ah, orig_idx, png_off)

    # 4. Append rebuilt FONT[0..9] structures and patch FONT pointer table + TPAG entries in place
    f_off, _ = chunks["FONT"]
    f_cnt = struct.unpack_from("<I", buf, f_off)[0]
    f_ptrs = struct.unpack_from(f"<{f_cnt}I", buf, f_off + 4)
    by_name = {entry["name"]: entry for entry in metrics["fonts"]}

    def read_str(ptr: int) -> str:
        ln = struct.unpack_from("<I", orig, ptr - 4)[0]
        return orig[ptr:ptr + ln].decode("utf-8", "replace")

    for i, old_fp in enumerate(f_ptrs):
        name_p, disp_p, em_u, bold, italic, rstart, charset, aa, rend, tpag_p, sx, sy, asc_off, asc, sdf, old_gcnt = struct.unpack_from(
            "<IIIIIHBBIIffiiII", orig, old_fp
        )
        fname = read_str(name_p)
        if fname not in by_name:
            raise ValueError(f"Font {fname} missing from metrics.json")
        m = by_name[fname]
        glyphs = sorted(m["glyphs"], key=lambda g: g[0])  # sorted for binary search!
        min_ch = glyphs[0][0]
        max_ch = glyphs[-1][0]

        # Update TPAG entry in place (11 uint16s)
        rx, ry, rw, rh = m["regionX"], m["regionY"], m["regionW"], m["regionH"]
        struct.pack_into("<11H", buf, tpag_p, rx, ry, rw, rh, 0, 0, rw, rh, rw, rh, 1)

        # Write new FONT struct at end of file
        new_fp = align_up(buf, 4)
        gcnt = len(glyphs)
        header = struct.pack(
            "<IIIIIHBBIIffiiII",
            name_p, disp_p, em_u, bold, italic,
            min_ch, charset, aa, max_ch,
            tpag_p, sx, sy, asc_off, asc, sdf, gcnt,
        )
        buf.extend(header)
        ptrs_pos = len(buf)
        buf.extend(b"\x00" * (gcnt * 4))
        for gi, (ch, gx, gy, gw, gh, gshift, goff) in enumerate(glyphs):
            g_pos = len(buf)
            struct.pack_into("<I", buf, ptrs_pos + gi * 4, g_pos)
            # 16 bytes per glyph: ch, x, y, w, h, shift, int16 offset, uint16 kerning_count=0
            buf.extend(struct.pack("<HHHHHhh", ch, gx, gy, gw, gh, max(-32768, min(32767, gshift)), max(-32768, min(32767, goff))))
            buf.extend(b"\x00\x00")
        # Patch FONT pointer table entry in place
        struct.pack_into("<I", buf, f_off + 4 + i * 4, new_fp)
        print(f"Patched FONT[{i}] {fname}: ptr {old_fp:#x} -> {new_fp:#x}, range={min_ch}..{max_ch}, glyphs={gcnt}")

    # 5. Update FORM total size and AUDO chunk size to encompass appended bytes
    struct.pack_into("<I", buf, 4, len(buf) - 8)
    audo_data_off, _audo_orig_sz = chunks["AUDO"]
    struct.pack_into("<I", buf, audo_data_off - 4, len(buf) - audo_data_off)

    os.makedirs(os.path.dirname(os.path.abspath(args.output)), exist_ok=True)
    with open(args.output, "wb") as f:
        f.write(buf)
    print(f"Done! Wrote {args.output} ({len(buf):,} bytes, +{len(buf) - len(orig):,} bytes)")


if __name__ == "__main__":
    main()
