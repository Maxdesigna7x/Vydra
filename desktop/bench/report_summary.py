"""Summarize report benchmark JSONL, including per-launch median jump latency."""

import json
import sys
from collections import defaultdict
from pathlib import Path
from statistics import median

groups = defaultdict(list)
path = (
    Path(sys.argv[1])
    if len(sys.argv) > 1
    else Path(__file__).with_name("report-results.jsonl")
)
for line in path.read_text().splitlines():
    r = json.loads(line)
    groups[r["n"], r["variant"]].append(r)
keys = [
    "mib",
    "first_ms",
    "full_ms",
    "median_jump_ms",
    "search_ms",
    "peak_sample_mib",
    "rows_dom",
]
print("rows mode launches", *keys)
for (n, mode), runs in sorted(groups.items()):
    print(
        n,
        mode,
        len(runs),
        *[round(median(r[k] for r in runs), 2) if k in runs[0] else "–" for k in keys],
    )
