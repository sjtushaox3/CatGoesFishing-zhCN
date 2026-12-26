#!/usr/bin/env python3
"""
Read-only string extractor for Cat Goes Fishing (Steam Build 15262279).
Dumps candidate display strings from the game's .rdata segment (0xbf2400..0xc24000)
to help translators achieve complete localization coverage.
Never outputs copyrighted binary assets; outputs plain string lists for local review.
"""
import argparse
import json
import os
import re


def extract_game_strings(exe_path: str) -> list[dict]:
    with open(exe_path, "rb") as f:
        exe = f.read()

    start = 0xBF2400
    end = 0xC24000
    rdata = exe[start:end]

    results = []
    seen = set()
    # Extract NUL-terminated printable ASCII/UTF-8 strings (including \r, \n)
    for m in re.finditer(rb"(?<=\x00)([\x20-\x7e\r\n]{1,600})(?=\x00)", rdata):
        raw_off = start + m.start()
        try:
            s = m.group(1).decode("utf-8")
        except UnicodeDecodeError:
            continue
        if not s or not any(ch.isalpha() for ch in s):
            continue
        if s in seen:
            continue
        seen.add(s)
        results.append({"offset": hex(raw_off), "text": s})
    return results


def is_likely_internal(s: str) -> bool:
    if s.startswith((
        "gml_", "s_", "o_", "obj_", "spr_", "fnt_", "snd_", "mus_", "bg_", "rm_", "scr_",
        "shader", "http", "steam_", "TMC_", "Steam_", "YY", "__", "D3D", "API", "GL_",
        "META", "SaveData", "sdata", "meta.ini",
    )):
        return True
    # Pure snake_case identifiers with underscores and no spaces
    if " " not in s and "_" in s and re.fullmatch(r"[A-Za-z0-9_]+", s):
        return True
    # Single-word CamelCase object/script names or short garbage
    if len(s) <= 2 and s not in ("No", "OK", "Go", "Up", "XP", "HP", "On", "To", "By", "x2", "x3"):
        return True
    # File extensions or paths
    if s.endswith((".ini", ".png", ".ogg", ".wav", ".dat", ".txt", ".json", ".win", ".dll")):
        return True
    # Debug logs often containing "loaded in" / "Problem:" / "associated" / "Trying to"
    if any(p in s for p in (
        "Trying to associate", "Perfect match found", "was already associated",
        "True start distance", "object_id", "Beginning object ID", "Stalker found invalid",
        "Stalker targetted", "died in place", "respawned.", "No cached Orwellian",
        "loaded in floating", "loaded in bombed", "has a respawn delay", "and its scale is",
        "divide by zero", "unable to add a number", "unable to mod by",
    )):
        return True
    # Single hex-like or float-like constants
    if re.fullmatch(r"[0-9a-fA-F]{6,}", s):
        return True
    return False


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", required=True)
    ap.add_argument("--out-dir", required=True)
    args = ap.parse_args()

    os.makedirs(args.out_dir, exist_ok=True)
    all_items = extract_game_strings(args.exe)
    candidates = [x for x in all_items if not is_likely_internal(x["text"])]

    with open(os.path.join(args.out_dir, "all_game_strings.txt"), "w", encoding="utf-8") as f:
        for x in all_items:
            esc = x["text"].replace("\r", "\\r").replace("\n", "\\n")
            f.write(f"{x['offset']}\t{esc}\n")

    with open(os.path.join(args.out_dir, "candidate_strings.txt"), "w", encoding="utf-8") as f:
        for x in candidates:
            esc = x["text"].replace("\r", "\\r").replace("\n", "\\n")
            f.write(f"{x['offset']}\t{esc}\n")

    print(f"Total unique strings: {len(all_items)}")
    print(f"Candidate display strings: {len(candidates)}")


if __name__ == "__main__":
    main()
