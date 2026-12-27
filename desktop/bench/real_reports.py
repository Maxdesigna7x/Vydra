"""Read-only integration checks. Exports are local to a throwaway profile."""

import argparse
import csv
import hashlib
import json
import os
import re
import subprocess
import tempfile
import threading
import time
from pathlib import Path

from run import HERE, ROOT, snapshot


def reference(path):
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    if b"const D=" in data:
        obj, _ = json.JSONDecoder().raw_decode(data.split(b"const D=", 1)[1].decode())
        sizes = {k: len(v) for k, v in obj.items()}
    elif b'data-el="data">' in data:
        sizes = {
            "Rows": len(
                json.loads(data.split(b'data-el="data">')[1].split(b"</script>")[0])
            )
        }
    else:
        sizes = {"Rows": len(re.findall(rb"<tr\b", data)) - 1}
    return sizes, digest


def measure(path, expected, digest):
    with tempfile.TemporaryDirectory() as d:
        env = dict(
            os.environ,
            GDK_BACKEND="x11",
            WEBKIT_DISABLE_DMABUF_RENDERER="1",
            LIBGL_ALWAYS_SOFTWARE="1",
            XDG_DATA_HOME=d + "/data",
            XDG_CONFIG_HOME=d + "/config",
            XDG_CACHE_HOME=d + "/cache",
            LAB_TABLE_TEST="1",
            LAB_SAMPLE="3",
            LAB_REPORT=str(path.resolve()),
        )
        env.pop("LAB_BENCH_PORT", None)
        proc = subprocess.Popen(
            [ROOT / "target/release/vydra-lab"],
            env=env,
            stdout=subprocess.PIPE,
            text=True,
        )
        result = {}

        def read():
            for line in proc.stdout:
                if line.startswith("LAB "):
                    result.update(json.loads(line[4:]))
                    break

        reader = threading.Thread(target=read, daemon=True)
        reader.start()
        try:
            start = time.monotonic()
            mem = []
            while reader.is_alive():
                if time.monotonic() - start > 80:
                    raise RuntimeError("Timeout")
                mem.append(snapshot(proc.pid)[0])
                reader.join(0.07)
            if "error" in result:
                raise RuntimeError(result["error"])
            assert result.get("tables") == expected, (expected, result.get("tables"))
            out = Path(d) / "data/com.vydra.desktop.lab"
            with (out / "test.csv").open(newline="") as f:
                csv_rows = sum(1 for _ in csv.reader(f)) - 1
            with (out / "test.jsonl").open() as f:
                json_rows = sum(1 for line in f if isinstance(json.loads(line), dict))
            assert csv_rows == json_rows == result["n"] == max(expected.values())
            assert hashlib.sha256(path.read_bytes()).hexdigest() == digest
            return dict(
                source=path.stat().st_size,
                unchanged=True,
                exported=csv_rows,
                peak_pss=round(max(mem), 2),
                **result,
            )
        finally:
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--results", type=Path, default=ROOT.parent / "Vydra/results")
    p.add_argument("--rounds", type=int, default=1)
    p.add_argument("--out", default="local-reports.jsonl")
    a = p.parse_args()
    paths = sorted(a.results.rglob("informe.html"), key=lambda x: x.stat().st_size)
    assert paths
    with (HERE / a.out).open("x") as f:
        for path in paths:
            sizes, digest = reference(path)
            for i in range(a.rounds):
                r = measure(path, sizes, digest)
                print(json.dumps(r), flush=True)
                print(json.dumps(r), file=f, flush=True)
