"""Compare a synthetic, inert HTML/JSON table in two WebKitGTK processes."""

import argparse
import json
import os
import shutil
import statistics
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from run import HERE, ROOT, snapshot


def create(path, n):
    with path.open("wb") as f:
        f.write(
            b'<!doctype html><meta charset="utf-8"><script type="application/json" data-el="data">['
        )
        filler = "Example plain text. " * 10
        for i in range(n):
            if i:
                f.write(b",")
            entry = dict(
                item=f"Row {i + 1:08d}",
                group=i % 57,
                tag="needle-final" if i == n - 1 else "regular",
                note=filler,
                extra={"a": [i, 2, 3]},
            )
            f.write(json.dumps(entry, separators=(",", ":")).encode())
        f.write(
            b']</script><script type="application/json" data-el="other">[]</script>'
        )


# Only used on the generated dummy fixture, never files selected by a user.
baseline = b"""<main></main><script>
const data=JSON.parse(document.querySelector('[data-el=data]').textContent);
const area=document.querySelector('main');
for(const row of data.slice(0,30)){
 const div=document.createElement('div');div.textContent=row.item+' '+row.group+' '+row.tag+' '+row.note;area.append(div)
}
requestAnimationFrame(()=>requestAnimationFrame(()=>{
 fetch('/ready',{method:'POST',body:JSON.stringify({n:data.length,first_ms:performance.now()})})
}))
</script>"""


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        if self.path != "/":
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        with self.server.path.open("rb") as f:
            shutil.copyfileobj(f, self.wfile)
        self.wfile.write(baseline)

    def do_POST(self):
        if self.path != "/ready":
            return self.send_error(404)
        self.server.data = json.loads(
            self.rfile.read(int(self.headers["Content-Length"]))
        )
        self.send_response(204)
        self.end_headers()
        self.server.done.set()


def measure(path, n, variant):
    with (
        tempfile.TemporaryDirectory() as d,
        ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server,
    ):
        env = dict(
            os.environ,
            GDK_BACKEND="x11",
            WEBKIT_DISABLE_DMABUF_RENDERER="1",
            LIBGL_ALWAYS_SOFTWARE="1",
            XDG_DATA_HOME=d + "/data",
            XDG_CONFIG_HOME=d + "/config",
            XDG_CACHE_HOME=d + "/cache",
        )
        for key in ["LAB_REPORT", "LAB_SAMPLE", "LAB_E2E", "LAB_BENCH_PORT"]:
            env.pop(key, None)
        server.done = threading.Event()
        server.path = path
        threading.Thread(target=server.serve_forever, daemon=True).start()
        if variant == "eager":
            env["LAB_BENCH_PORT"] = str(server.server_port)
        else:
            env.update(LAB_SAMPLE="3", LAB_REPORT=str(path))
        proc = subprocess.Popen(
            [ROOT / "target/release/vydra-lab"],
            env=env,
            stdout=subprocess.PIPE,
            text=True,
        )

        def read():
            for line in proc.stdout:
                if line.startswith("LAB "):
                    server.data = json.loads(line[4:])
                    server.done.set()
                    return

        if variant != "eager":
            threading.Thread(target=read, daemon=True).start()
        try:
            start = time.monotonic()
            memory = []
            while not server.done.wait(0.05):
                if proc.poll() is not None or time.monotonic() - start > 65:
                    raise RuntimeError("failed or timeout")
                memory.append(snapshot(proc.pid)[0])
            result = server.data
            if "error" in result:
                raise RuntimeError(result)
            assert result["n"] == n
            for _ in range(5):
                time.sleep(0.1)
                pss, _, seen, all_procs = snapshot(proc.pid)
                assert seen == all_procs and proc.poll() is None
                memory.append(pss)
            if "jumps" in result:
                result["median_jump_ms"] = statistics.median(result["jumps"])
            return dict(
                variant=variant,
                mib=round(path.stat().st_size / 2**20, 2),
                peak_sample_mib=round(max(memory), 2),
                **result,
            )
        finally:
            proc.terminate()
            proc.wait(timeout=5)
            server.shutdown()


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--sizes", type=int, nargs="+", default=[100000, 1000000])
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--only-viewer", action="store_true")
    p.add_argument("--out", default="repeat-reports.jsonl")
    args = p.parse_args()
    with tempfile.TemporaryDirectory() as tmp, (HERE / args.out).open("x") as output:
        path = Path(tmp) / "table.html"
        for n in args.sizes:
            create(path, n)
            for i in range(args.rounds):
                variants = ["windowed"] if args.only_viewer else ["windowed", "eager"]
                for variant in variants if i % 2 == 0 else reversed(variants):
                    line = json.dumps(measure(path, n, variant))
                    print(line, flush=True)
                    print(line, file=output, flush=True)
