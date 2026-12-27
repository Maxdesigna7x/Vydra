"""Read the per-launch observations and print group medians."""

import json
import sys
from collections import defaultdict
from pathlib import Path
from statistics import median

groups = defaultdict(list)
source = (
    Path(sys.argv[1])
    if len(sys.argv) > 1
    else Path(__file__).with_name("samples.jsonl")
)
for line in source.read_text().splitlines():
    record = json.loads(line)
    assert record["readable"] == record["processes"]
    assert record["rows"] == (
        min(50, record["n"])
        if record["app"] in ("native", "electron-page", "tauri-page")
        else record["n"]
    )
    groups[record["n"], record["app"]].append(record)

keys = ["interactive_ms", "details", "pss_mib", "cpu_pct", "processes"]
print("n app launches", *keys)
for (n, app), rows in sorted(groups.items()):
    print(n, app, len(rows), *[round(median(r[k] for r in rows), 2) for k in keys])
