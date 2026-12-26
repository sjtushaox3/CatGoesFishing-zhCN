param(
    [Parameter(Mandatory=$true)][string]$CharsFile,
    [Parameter(Mandatory=$true)][string]$OutAtlasPng,
    [Parameter(Mandatory=$true)][string]$OutMetricsJson,
    [string]$BaseRgbaFile = "",
    [int]$BaseWidth = 0,
    [int]$BaseHeight = 0,
    [string]$FontFamily = "Microsoft YaHei",
    [int]$AtlasWidth = 4096,
    [int]$AtlasHeight = 4096,
    [int]$StartY = 2052
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$csharp = @"
using System;
using System.IO;
using System.Text;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public class GlyphInfo {
    public int ch;
    public int x;
    public int y;
    public int w;
    public int h;
    public int shift;
    public int offset;
}

public class FontAtlasResult {
    public string name;
    public int regionX;
    public int regionY;
    public int regionW;
    public int regionH;
    public List<GlyphInfo> glyphs = new List<GlyphInfo>();
}

public class FontSpec {
    public string name;
    public float emPx;
    public bool bold;
    public FontSpec(string n, float e, bool b) { name = n; emPx = e; bold = b; }
}

public static class AtlasBuilder {
    public static void Build(
        string charsFile,
        string outPng,
        string outJson,
        string baseRgbaFile,
        int baseW,
        int baseH,
        string fontFamily,
        int atlasW,
        int atlasH,
        int startY
    ) {
        string raw = File.ReadAllText(charsFile, Encoding.UTF8);
        SortedSet<int> cpSet = new SortedSet<int>();
        for (int cp = 32; cp <= 127; cp++) cpSet.Add(cp);
        // Always include missing-glyph box U+25AF
        cpSet.Add(0x25AF);
        foreach (char c in raw) {
            int cp = (int)c;
            if (cp >= 32 && cp <= 0xFFFF && cp != 0xFEFF) {
                cpSet.Add(cp);
            }
        }
        int[] codepoints = new int[cpSet.Count];
        cpSet.CopyTo(codepoints);

        // Matches Cat Goes Fishing data.win FONT[0..9] em-heights exactly
        FontSpec[] fonts = new FontSpec[] {
            new FontSpec("fnt_babyBig",       64f, true),
            new FontSpec("fnt_babyMedium",    36f, true),
            new FontSpec("fnt_babySmall",     18f, true),
            new FontSpec("fnt_babyVerySmall", 14f, true),
            new FontSpec("fnt_babyTiny",      13f, false),
            new FontSpec("fnt_babyBigOld",    64f, true),
            new FontSpec("fnt_babyMediumOld", 36f, true),
            new FontSpec("fnt_babySmallOld",  18f, true),
            new FontSpec("fnt_babyMoney",     30f, true),
            new FontSpec("fnt_babyQuest",     22f, true),
        };

        using (Bitmap atlas = new Bitmap(atlasW, atlasH, PixelFormat.Format32bppArgb))
        using (Graphics gAtlas = Graphics.FromImage(atlas)) {
            gAtlas.Clear(Color.FromArgb(0, 255, 255, 255));
            gAtlas.CompositingMode = CompositingMode.SourceCopy;

            // Copy original TXTR[1] (preserving EMBI icons at their exact original coords)
            if (!string.IsNullOrEmpty(baseRgbaFile) && File.Exists(baseRgbaFile) && baseW > 0 && baseH > 0) {
                byte[] rgba = File.ReadAllBytes(baseRgbaFile);
                // Convert RGBA -> BGRA in place for Format32bppArgb
                for (int p = 0; p < rgba.Length; p += 4) {
                    byte r = rgba[p];
                    rgba[p] = rgba[p + 2];
                    rgba[p + 2] = r;
                }
                BitmapData bdBase = atlas.LockBits(
                    new Rectangle(0, 0, baseW, baseH),
                    ImageLockMode.WriteOnly,
                    PixelFormat.Format32bppArgb
                );
                int rowBytes = baseW * 4;
                for (int y = 0; y < baseH; y++) {
                    Marshal.Copy(rgba, y * rowBytes, IntPtr.Add(bdBase.Scan0, y * bdBase.Stride), rowBytes);
                }
                atlas.UnlockBits(bdBase);
            }

            // Share identical rendered regions for duplicate font specs (e.g. Big & BigOld)
            var cache = new Dictionary<string, FontAtlasResult>();
            var results = new List<FontAtlasResult>();
            int curY = startY;
            int pad = 2;

            using (StringFormat sf = (StringFormat)StringFormat.GenericTypographic.Clone()) {
                sf.FormatFlags |= StringFormatFlags.MeasureTrailingSpaces | StringFormatFlags.NoWrap;
                sf.Trimming = StringTrimming.None;

                foreach (var spec in fonts) {
                    string key = spec.emPx.ToString("0") + "_" + (spec.bold ? "B" : "R");
                    if (cache.ContainsKey(key)) {
                        var dup = new FontAtlasResult {
                            name = spec.name,
                            regionX = cache[key].regionX,
                            regionY = cache[key].regionY,
                            regionW = cache[key].regionW,
                            regionH = cache[key].regionH,
                            glyphs = cache[key].glyphs
                        };
                        results.Add(dup);
                        continue;
                    }

                    // Scale slightly down from emPx to match GameMaker pixel height visually
                    float pxSize = spec.emPx * 0.86f;
                    FontStyle style = spec.bold ? FontStyle.Bold : FontStyle.Regular;
                    Font font;
                    try {
                        font = new Font(fontFamily, pxSize, style, GraphicsUnit.Pixel);
                    } catch {
                        font = new Font(fontFamily, pxSize, FontStyle.Regular, GraphicsUnit.Pixel);
                    }

                    using (font) {
                        int regionX = 2;
                        int regionY = curY;
                        int shelfX = 2;
                        int shelfY = 2;
                        int maxRowH = 0;
                        int maxUsedX = 2;
                        int cellSize = (int)Math.Ceiling(spec.emPx * 1.8f) + 12;

                        var far = new FontAtlasResult {
                            name = spec.name,
                            regionX = regionX,
                            regionY = regionY,
                        };

                        using (Bitmap scratch = new Bitmap(cellSize, cellSize, PixelFormat.Format32bppArgb))
                        using (Graphics gs = Graphics.FromImage(scratch)) {
                            gs.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
                            gs.SmoothingMode = SmoothingMode.AntiAlias;
                            gs.PixelOffsetMode = PixelOffsetMode.HighQuality;

                            foreach (int cp in codepoints) {
                                string chStr = ((char)cp).ToString();
                                if (cp == 32) {
                                    int spShift = Math.Max(4, (int)Math.Round(spec.emPx * 0.30f));
                                    far.glyphs.Add(new GlyphInfo {
                                        ch = 32, x = 0, y = 0, w = spShift, h = (int)Math.Ceiling(spec.emPx),
                                        shift = spShift, offset = 0
                                    });
                                    continue;
                                }

                                SizeF msz = gs.MeasureString(chStr, font, 1000, sf);
                                int advance = Math.Max(1, (int)Math.Round(msz.Width));
                                if (cp >= 0x2E80) {
                                    advance = Math.Max(advance, (int)Math.Round(pxSize));
                                }

                                gs.Clear(Color.FromArgb(0, 255, 255, 255));
                                using (SolidBrush white = new SolidBrush(Color.White)) {
                                    gs.DrawString(chStr, font, white, 4f, 4f, sf);
                                }

                                // Lock scratch bits to find tight alpha bbox and force pure white RGB
                                BitmapData bd = scratch.LockBits(
                                    new Rectangle(0, 0, cellSize, cellSize),
                                    ImageLockMode.ReadWrite,
                                    PixelFormat.Format32bppArgb
                                );
                                int stride = bd.Stride;
                                byte[] buf = new byte[stride * cellSize];
                                Marshal.Copy(bd.Scan0, buf, 0, buf.Length);
                                int minX = cellSize, minY = cellSize, maxX = -1, maxY = -1;
                                for (int yy = 0; yy < cellSize; yy++) {
                                    int row = yy * stride;
                                    for (int xx = 0; xx < cellSize; xx++) {
                                        byte a = buf[row + xx * 4 + 3];
                                        if (a > 0) {
                                            // Ensure pure white RGB so GameMaker color tinting works cleanly
                                            buf[row + xx * 4 + 0] = 255;
                                            buf[row + xx * 4 + 1] = 255;
                                            buf[row + xx * 4 + 2] = 255;
                                            if (xx < minX) minX = xx;
                                            if (xx > maxX) maxX = xx;
                                            if (yy < minY) minY = yy;
                                            if (yy > maxY) maxY = yy;
                                        }
                                    }
                                }
                                Marshal.Copy(buf, 0, bd.Scan0, buf.Length);
                                scratch.UnlockBits(bd);

                                if (maxX < minX) {
                                    // Blank/whitespace glyph
                                    far.glyphs.Add(new GlyphInfo {
                                        ch = cp, x = 0, y = 0, w = 1, h = 1,
                                        shift = advance, offset = 0
                                    });
                                    continue;
                                }

                                int gw = maxX - minX + 1;
                                int gh = maxY - minY + 1;
                                int targetH = (int)Math.Ceiling(spec.emPx);
                                // Keep baseline consistent by using full vertical band inside cell (4 .. 4+emPx)
                                int yTop = 4;
                                int yBot = Math.Max(maxY, 4 + targetH - 1);
                                int bandH = yBot - yTop + 1;
                                if (shelfX + gw + pad >= atlasW - 4) {
                                    shelfX = 2;
                                    shelfY += maxRowH + pad;
                                    maxRowH = 0;
                                }
                                if (regionY + shelfY + bandH + 4 > atlasH) {
                                    throw new Exception(string.Format("Atlas overflow ({0}x{1}) at font {2} cp={3}", atlasW, atlasH, spec.name, cp));
                                }

                                // Draw glyph at vertical offset preserving baseline!
                                gAtlas.DrawImage(
                                    scratch,
                                    new Rectangle(regionX + shelfX, regionY + shelfY + Math.Max(0, minY - yTop), gw, gh),
                                    new Rectangle(minX, minY, gw, gh),
                                    GraphicsUnit.Pixel
                                );
                                int drawOffset = minX - 4;
                                far.glyphs.Add(new GlyphInfo {
                                    ch = cp,
                                    x = shelfX,
                                    y = shelfY,
                                    w = gw,
                                    h = bandH,
                                    shift = Math.Max(advance, gw + Math.Max(0, drawOffset)),
                                    offset = drawOffset
                                });

                                shelfX += gw + pad;
                                if (shelfX > maxUsedX) maxUsedX = shelfX;
                                if (bandH > maxRowH) maxRowH = bandH;
                            }
                        }

                        far.regionW = maxUsedX + 2;
                        far.regionH = shelfY + maxRowH + 2;
                        curY += far.regionH + 4;
                        cache[key] = far;
                        results.Add(far);
                        Console.WriteLine(string.Format("Font {0}: region=({1},{2},{3},{4}) glyphs={5}",
                            far.name, far.regionX, far.regionY, far.regionW, far.regionH, far.glyphs.Count));
                    }
                }
            }

            atlas.Save(outPng, ImageFormat.Png);
            Console.WriteLine(string.Format("Saved atlas {0} ({1}x{2}), bottomY={3}", outPng, atlasW, atlasH, curY));

            var sb = new StringBuilder();
            sb.Append("{\"atlasW\":").Append(atlasW).Append(",\"atlasH\":").Append(atlasH).Append(",\"fonts\":[");
            for (int i = 0; i < results.Count; i++) {
                if (i > 0) sb.Append(",");
                var f = results[i];
                sb.Append("{\"name\":\"").Append(f.name)
                  .Append("\",\"regionX\":").Append(f.regionX)
                  .Append(",\"regionY\":").Append(f.regionY)
                  .Append(",\"regionW\":").Append(f.regionW)
                  .Append(",\"regionH\":").Append(f.regionH)
                  .Append(",\"glyphs\":[");
                for (int j = 0; j < f.glyphs.Count; j++) {
                    if (j > 0) sb.Append(",");
                    var gl = f.glyphs[j];
                    sb.Append("[").Append(gl.ch).Append(",")
                      .Append(gl.x).Append(",").Append(gl.y).Append(",")
                      .Append(gl.w).Append(",").Append(gl.h).Append(",")
                      .Append(gl.shift).Append(",").Append(gl.offset).Append("]");
                }
                sb.Append("]}");
            }
            sb.Append("]}");
            File.WriteAllText(outJson, sb.ToString(), Encoding.UTF8);
        }
    }
}
"@

Add-Type -TypeDefinition $csharp -ReferencedAssemblies System.Drawing
[AtlasBuilder]::Build($CharsFile, $OutAtlasPng, $OutMetricsJson, $BaseRgbaFile, $BaseWidth, $BaseHeight, $FontFamily, $AtlasWidth, $AtlasHeight, $StartY)
