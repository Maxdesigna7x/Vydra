"""Summarize real report UI measurements, without displaying cell contents."""

import json
import sys
from collections import defaultdict
from pathlib import Path
from statistics import median

source = (
    Path(sys.argv[1])
    if len(sys.argv) > 1
    else Path(__file__).with_name("real-series.jsonl")
)
groups = defaultdict(list)
for line in source.read_text().splitlines():
    row = json.loads(line)
    assert row["unchanged"] and row["exported"] == row["n"] == max(
        row["tables"].values()
    )
    groups[row["source"]].append(row)
print(
    "| Bytes | Tablas | Filas totales | Filas de prueba | Vista (ms) | Índice (ms) | Gráfico (ms) | Orden (ms) | PSS (MiB) |"
)
print("|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
for size, records in sorted(groups.items()):
    r = records[0]
    assert all(row["tables"] == r["tables"] for row in records)
    metrics = [
        median(row[key] for row in records)
        for key in ["first_ms", "index_ms", "chart_ms", "sort_ms", "peak_pss"]
    ]
    print(
        "| "
        + " | ".join(
            [
                f"{size:,}".replace(",", "."),
                str(len(r["tables"])),
                f"{sum(r['tables'].values()):,}".replace(",", "."),
                f"{r['n']:,}".replace(",", "."),
                *[str(n).replace(".", ",") for n in metrics],
            ]
        )
        + " |"
    )
