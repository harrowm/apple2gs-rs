#!/bin/sh
# Fails if any module is below its floor in coverage-floors.txt. Needs cargo-llvm-cov.
set -e
cargo llvm-cov --json --summary-only > target/cov.json
python3 - <<'P'
import json
d = json.load(open("target/cov.json"))["data"][0]["files"]
bad = 0
for line in open("coverage-floors.txt"):
    if line.startswith("#") or not line.strip():
        continue
    mod, floor = line.split()
    for f in d:
        if f["filename"].endswith("src/" + mod):
            pct = f["summary"]["lines"]["percent"]
            ok = pct >= float(floor)
            print(f"{'ok ' if ok else 'LOW'} {mod}: {pct:.1f}% (floor {floor})")
            bad += not ok
raise SystemExit(bad)
P
