#!/usr/bin/env python3
"""
Merges modular translation files in lang/parts/*.json into lang/zh-CN.json
and checks placeholder consistency and duplicate keys.
"""
import glob
import json
import os


def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    parts_dir = os.path.join(root, "lang", "parts")
    out_path = os.path.join(root, "lang", "zh-CN.json")

    merged = {
        "meta": {
            "game": "Cat Goes Fishing",
            "steam_build": "15262279",
            "language": "zh-CN",
            "version": "1.0.0",
        },
        "templates": {},
        "prefix": {},
        "exact": {},
    }

    for path in sorted(glob.glob(os.path.join(parts_dir, "*.json"))):
        with open(path, "r", encoding="utf-8") as f:
            data = json.load(f)
        for sec in ("templates", "prefix", "exact"):
            if sec not in data:
                continue
            for k, v in data[sec].items():
                if sec == "templates" and k.count("{}") != v.count("{}"):
                    raise ValueError(f"Placeholder mismatch in {path}: {k!r} -> {v!r}")
                if k in merged[sec] and merged[sec][k] != v:
                    print(f"[WARN] Duplicate key in {os.path.basename(path)} ({sec}): {k!r} overridden")
                merged[sec][k] = v
        print(f"Loaded {os.path.basename(path)}")

    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(merged, f, ensure_ascii=False, indent=2)
    print(
        f"Merged -> {out_path}: "
        f"{len(merged['exact'])} exact, {len(merged['prefix'])} prefix, {len(merged['templates'])} templates"
    )


if __name__ == "__main__":
    main()
