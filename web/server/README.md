# Vydra Native Web Server (`vydra-server`)

Standalone native Rust HTTP server for Vydra (ONNX Runtime + MMseqs2, zero Python/Conda runtime required).

Serves:
- Interactive Web UI at `GET /` (upload or paste FASTA, pick model profile and device, track run queue)
- Exact scientific interactive reports at `GET /reports/<run_id>/informe.html` (identical to Vydra's original `interactive.html`, with embedded offline FASTA/CSV exports, hierarchical SVG diagram, and 5-neighbor evidence cards)
- REST API:
  - `GET /api/status` — engine, CUDA VRAM, installed ONNX profiles, M4 MMseqs2 reference status
  - `GET /api/runs` — list recent runs and statuses
  - `POST /api/runs` — JSON `{ "fasta": "...", "filename": "sample.fasta", "model": "esm2-150m", "device": "auto" }`
  - `GET /reports/<run_id>/{informe.html,predicciones.jsonl,tiempos.csv}`

## Quick Start

```bash
# Default: listens on 0.0.0.0:8732
vydra-server

# Custom host/port/data dir
vydra-server --host 0.0.0.0 --port 8732 --data-dir ~/.local/share/vydra/server-runs
```

Open `http://<server-ip>:8732/` in any browser.

## Run as a 24/7 `systemd` User Service

```bash
mkdir -p ~/.config/systemd/user
cp vydra-server.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now vydra-server.service
systemctl --user status vydra-server.service
```

## Build from Source

```bash
cd desktop/engine
RUSTFLAGS="-C target-cpu=native" cargo build --release --bin vydra-server
```
