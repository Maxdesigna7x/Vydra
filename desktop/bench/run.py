import argparse
import json
import os
import signal
import statistics
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HERE = ROOT / "bench"
original = HERE / "original"
probe = (HERE / "probe.js").read_bytes()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_POST(self):
        if self.path != "/ready":
            return self.send_error(404)
        self.server.result = json.loads(
            self.rfile.read(int(self.headers["Content-Length"]))
        )
        self.send_response(204)
        self.end_headers()
        self.server.done.set()

    def do_GET(self):
        mime = "application/json"
        if self.path == "/api/config":
            data = json.dumps(
                dict(
                    home="/demo",
                    models=[
                        dict(
                            id="demo", name="Demo", size="0", speed="—", installed=True
                        )
                    ],
                    default_model="demo",
                )
            ).encode()
        elif self.path == "/api/runs":
            data = self.server.rows
        elif self.path.startswith("/page?") and self.server.paged:
            from urllib.parse import parse_qs

            q = parse_qs(self.path.partition("?")[2])
            search = q.get("search", [""])[0].lower()
            offset = max(0, int(q.get("offset", ["0"])[0]))
            rows = [
                r
                for r in self.server.history
                if search in r["input"].lower() or search in r["output"].lower()
            ]
            data = json.dumps(
                dict(rows=rows[offset : offset + 50], offset=offset, total=len(rows))
            ).encode()
        elif self.path == "/probe.js":
            data = probe
            mime = "application/javascript"
        elif self.path in (
            "/",
            "/gui.js",
            "/lab.js",
            "/run-queue.js",
            "/gui.css",
            "/run-queue.css",
            "/vydra.png",
        ):
            if self.path == "/lab.js" and not self.server.paged:
                return self.send_error(404)
            path = (HERE / "paged" if self.server.paged else original) / (
                self.path[1:] or "index.html"
            )
            data = path.read_bytes()
            if self.path == "/lab.js":
                start = data.index(b"  const call=")
                end = data.index(b"  let offset=", start)
                data = (
                    data[:start]
                    + b"  const call=(action,data)=>action==='page'?fetch('/page?'+new URLSearchParams(data)).then(r=>r.json()):Promise.reject(Error('Read-only benchmark'));\n"
                    + data[end:]
                )
            mime = {
                ".js": "application/javascript",
                ".css": "text/css",
                ".html": "text/html",
                ".png": "image/png",
            }[path.suffix]
            if self.path == "/":
                data = data.replace(
                    b"</head>", b'<script defer src="/probe.js"></script></head>'
                )
        else:
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)


def snapshot(pid):
    # Include descendants even if they switch process groups.
    stats = {}
    for f in Path("/proc").glob("[0-9]*/stat"):
        try:
            x = f.read_text().rsplit(")", 1)[1].split()
            stats[int(f.parent.name)] = (int(x[1]), int(x[11]) + int(x[12]))
        except OSError:
            pass
    ids = {pid}
    while True:
        children = {i for i, (parent, _) in stats.items() if parent in ids}
        if children <= ids:
            break
        ids.update(children)
    mem = []
    for i in ids:
        try:
            fields = {
                s.split(":")[0]: int(s.split()[1])
                for s in Path(f"/proc/{i}/smaps_rollup").read_text().splitlines()[1:]
            }
            mem.append(fields["Pss"])
        except (OSError, KeyError):
            pass
    return (
        sum(mem) / 1024,
        sum(stats[i][1] for i in ids if i in stats) / os.sysconf("SC_CLK_TCK"),
        len(mem),
        len(ids),
    )


def trial(app, n, seconds, warmup=1):
    with (
        tempfile.TemporaryDirectory() as d,
        ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server,
    ):
        server.rows = json.dumps(
            [
                dict(
                    id=str(i),
                    input=f"/demo/Task {i}",
                    output=f"/demo/Output {i}",
                    model="demo",
                    device="cpu",
                    created_at="2026-01-01T00:00:00Z",
                    started_timestamp=1767225600,
                    status="completed",
                    stage="Completed",
                    report_path="demo",
                )
                for i in range(n, 0, -1)
            ]
        ).encode()
        server.paged = app.endswith("-page")
        if server.paged:
            server.history = json.loads(server.rows)
        server.done = threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        env = dict(
            os.environ,
            XDG_CONFIG_HOME=d + "/config",
            XDG_CACHE_HOME=d + "/cache",
            XDG_DATA_HOME=d + "/data",
            GDK_BACKEND="x11",
            WEBKIT_DISABLE_DMABUF_RENDERER="1",
            LIBGL_ALWAYS_SOFTWARE="1",
        )
        for key in ("LAB_SAMPLE", "LAB_BENCH_PORT"):
            env.pop(key, None)
        if app == "native":
            env["LAB_SAMPLE"] = str(n)
        else:
            env["LAB_BENCH_PORT"] = str(server.server_port)
        cmd = [ROOT / "target/release/vydra-lab"]
        if app.startswith("electron"):
            cmd = [
                ROOT / ".tools/electron/electron",
                "--disable-gpu",
                "--ozone-platform=x11",
                HERE / "electron.cjs",
            ]
        t = time.monotonic()
        proc = subprocess.Popen(
            cmd, env=env, start_new_session=True, stdout=subprocess.PIPE, text=True
        )
        try:
            if app == "native":

                def read():
                    for line in proc.stdout:
                        if line.startswith("LAB "):
                            server.result = json.loads(line[4:])
                            server.done.set()
                            return

                threading.Thread(target=read, daemon=True).start()
            while not server.done.wait(0.05):
                if proc.poll() is not None or time.monotonic() - t > 25:
                    raise RuntimeError(f"{app} timeout or exit {proc.poll()}")
            total = (time.monotonic() - t) * 1000
            result = server.result
            if "error" in result:
                raise RuntimeError(result)
            time.sleep(warmup)
            samples = [snapshot(proc.pid)]
            start = time.monotonic()
            for _ in range(seconds * 2):
                time.sleep(0.5)
                samples.append(snapshot(proc.pid))
            cpu = 100 * (samples[-1][1] - samples[0][1]) / (time.monotonic() - start)
            if not samples[-1][2] or proc.poll() is not None:
                raise RuntimeError("lost process")
            return dict(
                app=app,
                n=n,
                seconds=seconds,
                warmup=warmup,
                interactive_ms=round(total, 2),
                pss_mib=round(statistics.median(x[0] for x in samples), 2),
                cpu_pct=round(cpu, 2),
                readable=samples[-1][2],
                processes=samples[-1][3],
                **result,
            )
        finally:
            try:
                proc.terminate()
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait()
            except ProcessLookupError:
                pass
            server.shutdown()


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument(
        "--apps",
        nargs="+",
        default=["electron", "tauri", "native"],
        choices=["electron", "tauri", "native", "electron-page", "tauri-page"],
    )
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--seconds", type=int, default=4)
    p.add_argument("--sizes", type=int, nargs="+", default=[10, 1000])
    p.add_argument("--warmup", type=int, default=1)
    p.add_argument("--out", default="repeat.jsonl")
    a = p.parse_args()
    with (HERE / a.out).open("x") as f:
        for i in range(a.rounds):
            for n in a.sizes:
                for app in a.apps[i % len(a.apps) :] + a.apps[: i % len(a.apps)]:
                    line = json.dumps(trial(app, n, a.seconds, a.warmup))
                    print(line, flush=True)
                    print(line, file=f, flush=True)
