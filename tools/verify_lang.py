#!/usr/bin/env python3
"""
Validates lang/zh-CN.json integrity:
  - Valid UTF-8 JSON
  - Placeholder ({}) counts match in all templates
  - Coverage against extracted research/ lists (if present locally)
  - No control-character or broken escape issues
"""
import json
import os
import sys


def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    lang_path = os.path.join(root, "lang", "zh-CN.json")
    with open(lang_path, "r", encoding="utf-8") as f:
        data = json.load(f)

    exact = data.get("exact", {})
    prefix = data.get("prefix", {})
    templates = data.get("templates", {})

    errors = []
    for k, v in templates.items():
        if k.count("{}") != v.count("{}"):
            errors.append(f"Template placeholder mismatch: {k!r} -> {v!r}")
    for sec_name, sec in (("exact", exact), ("prefix", prefix), ("templates", templates)):
        for k, v in sec.items():
            if not isinstance(k, str) or not isinstance(v, str):
                errors.append(f"Non-string entry in {sec_name}: {k!r}")
            if v == "":
                errors.append(f"Empty translation in {sec_name}: {k!r}")

    chars = set()
    for sec in (exact, prefix, templates):
        for v in sec.values():
            chars.update(v)
    cjk_count = sum(1 for c in chars if ord(c) >= 0x2E80)
    non_bmp = [c for c in chars if ord(c) > 0xFFFF]
    if non_bmp:
        errors.append(f"Non-BMP characters found (unsupported by GameMaker uint16 glyphs): {non_bmp[:10]}")

    print(f"exact={len(exact)}, prefix={len(prefix)}, templates={len(templates)}")
    print(f"unique chars in translations={len(chars)} (CJK={cjk_count})")

    # Optional coverage check against locally extracted research dumps
    r2_path = os.path.join(root, "research", "r2_0xc055_0xc15c.txt")
    if os.path.isfile(r2_path):
        missing = []
        with open(r2_path, "r", encoding="utf-8") as f:
            for i, ln in enumerate(f, 1):
                if i > 568:
                    break
                _, txt = ln.rstrip("\n").split("\t", 1)
                if txt.startswith("gml_"):
                    continue
                if txt not in exact:
                    missing.append((i, txt[:80]))
        print(f"r2 fish description coverage: {568 - 4 - len(missing)} checked, missing={len(missing)}")
        for i, t in missing[:10]:
            print(f"  missing line {i}: {t!r}")

    if errors:
        print("ERRORS:")
        for e in errors:
            print(" ", e)
        sys.exit(1)
    print("Verification PASSED.")


if __name__ == "__main__":
    main()
