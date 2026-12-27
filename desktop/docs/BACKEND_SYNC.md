# Sincronización Backend / Core ↔ Vydra-tauri (Nota para Codex)

**Fecha:** 2026-12-27  
**Contexto:** Este documento coordina el trabajo entre la optimización del motor/artefactos en `/home/randy/Projects/Tesis/Vydra` y el desarrollo del frontend/visor en `/home/randy/Projects/Tesis/Vydra-tauri`. **No se ha modificado ningún archivo de código ni documentación existente de `Vydra-tauri`** (`src/`, `frontend/`, `ui/`, `docs/PLAN.md`, `docs/INFORMES.md`).

---

## 1. Qué ya está optimizado en `/home/randy/Projects/Tesis/Vydra`

- **Artefactos de runtime compactados (`vydra_core/`):** bajó de **1.99 GB → 563 MB** (-72%).
  - Eliminados 446 MB de CSVs/diagnósticos no usados en runtime (originales intactos en `results/` y `data/`).
  - Metadatos consolidados en un único SQLite de solo lectura: `vydra_core/artifacts/vydra_metadata.sqlite` (67.7 MB, tablas `WITHOUT ROWID` `cluster_taxonomy`, `prototype_metadata`, `viral_euk_class_metadata` con `payload` JSON disperso comprimido con `zlib` + diccionario `zdict` en `meta_info`).
  - Bancos de prototipos convertidos a `Struct_prototype_bank.fp16.npy` (53 MB) + `.meta.npz` y `Non_Struct_prototype_bank.fp16.npy` (445 MB) + `.meta.npz` (99.7%–100% de coincidencia exacta en `cluster_id`, error coseno ~3×10⁻⁵).
  - `canonical_reference_manifest.json` actualizado a `artifact_format: "compact_v2"`.
- **ProstT5 solo-encoder:** exportado en `models/prostt5_encoder_fp16/` (**3.22 GB** `safetensors` fp16 en vez de 5.30 GB enc+dec).
- **Modelo por defecto:** `esm2-150m` configurado como perfil predeterminado (con `esm2-35m`, `esm2-8m` y `prostt5` disponibles e instalación modular vía `scripts/setup_vydra.py`).
- **Rendimiento Python + acelerador Rust:** inferencia real en 17 proteínas mixtas pasó de **30.19 s → 9.66 s** (3.13× más rápido, 17/17 paridad exacta). Eliminado `pandas`, `matplotlib` ahora es opcional. Compilado binario Rust sin crates externos `vydra_core/rust_prep/target/release/vydra-prep` (317 KB) para `fasta-stats`, `screen-fasta` y `sha256`.
- **Tests:** 103/103 tests de `Vydra/tests/` pasan en verde.

---

## 2. Motor Nativo en Rust + ONNX Runtime + MMseqs2 implementado (`Vydra-tauri/engine/`)

- Ver plan completo en [RUST_ONNX_ENGINE_PLAN.md](RUST_ONNX_ENGINE_PLAN.md).
- Alineado con **GitHub `Maxdesigna7x/Vydra` commit `22ba351` (Desktop 0.3.9)**:
  - **M4 con MMseqs2 (`src/m4_mmseqs.rs`)**: invoca el binario nativo `mmseqs` (`18-8cc5c`, 17.3 MB) con `vydra_core/m4_reference/m4-reference.zip` (14.2 MB, 195,870 secuencias) y **cachea la base `target` preindexada** en `~/.cache/vydra/mmseqs_target_<sha>/` (apertura baja de `0.385 s` → `0.022 s`).
  - **GPU CUDA + Backoff OOM inteligente (`src/device.rs` + `src/encoder.rs`)**: soporte `auto | cuda | cpu` con `ort::ep::CUDA` (`ArenaExtendStrategy::SameAsRequested`, `TF32`), sondeo real de VRAM libre (`nvidia-smi`) / RAM (`/proc/meminfo`), buckets de longitud de 128 aa con curva de activación calibrada por modelo (`ProstT5`, `ESM-2 150M/35M/8M`), detección precisa de errores OOM (sin reintentar errores de forma) y techo aprendido (`learned_ceiling`) propagado a buckets más largos.
  - **Encoders ONNX (`src/encoder.rs` + `src/fasta.rs`)**: soporta ESM-2 (`vocab.txt` ASCII rápido) y ProstT5 (`tokenizer.json` vía `tokenizers`). Exportador `Vydra/scripts/export_onnx_models.py` verificado con ESM-2 8M (`29.8 MB`, `max_emb_diff = 5.51e-7` vs. PyTorch `EsmModel`).
  - **Cascada completa (`src/cascade.rs` + `src/search.rs` + `src/metadata.rs`)**: binario único de **30 MB** con `ort`, `rusqlite`, `flate2`/`zlib-rs`, `memmap2`, `rayon`, `half`, `tokenizers` — **cero Python, cero Conda, cero PyTorch, cero FAISS**.
- **Frontera limpia:** NO se ha modificado ningún archivo de Codex (`Vydra-tauri/Cargo.toml`, `Cargo.lock`, `src/`, `frontend/`, `ui/`, `docs/PLAN.md`, `docs/INFORMES.md`).
## 3. Integración completada en `Vydra-tauri` (`target/release/vydra-lab`, 39 MB)

- `vydra-engine = { path = "engine" }` conectado en `Vydra-tauri/Cargo.toml`, `src/runner.rs`, `src/store.rs` y `src/main.rs`.
- Tareas reales (archivo FASTA o carpeta existente) ejecutan inferencia nativa en Rust + ONNX Runtime + MMseqs2 + `.fp16.npy` + `vydra_metadata.sqlite` y escriben `predicciones.jsonl` directamente abrible en el visor de `Vydra-tauri`; las tareas `/demo/` y `LAB_SAMPLE` conservan la simulación y pasan **10/10 tests**.
- **Benchmark real en 500 proteínas reales (`bench_500.fasta`, 185,390 aa, perfil `esm2-8m`):**
  - Python CPU (baseline): **43.50 s** → **Rust + ONNX CPU: 31.08 s (1.40× más rápido)**
  - Python GPU RTX 3060 (baseline): **8.46 s** → **Rust + ONNX GPU RTX 3060: 4.20 s (2.01× más rápido, 119 prot/s)**
  - Paridad: **500/500 (100%) en ruta jerárquica**, **496/500 (99.2%) en `cluster_id`** (`max_sim_diff = 0.00027` por `fp16`).


## Actualización — Generador nativo `informe.html` y servidor web `vydra-server`
- `engine/src/report_html.rs`: generador nativo en Rust que embebe la plantilla científica original (`engine/assets/interactive.html`) sin modificar su CSS/HTML, serializa `__VYDRA_DATA__`, comprime el FASTA en `gzip-base64-jsonl` (`__VYDRA_FASTA__`) y genera `informe.html` + `tiempos.csv` (~1 ms para 17 proteínas).
- `engine/src/server.rs` (`vydra-server`): servidor HTTP nativo en Rust (`tiny_http`) con UI web embebida (`engine/assets/web_ui.html`), cola serializada de inferencia, API REST (`/api/status`, `/api/runs`, `/reports/<id>/informe.html`) y unidad `systemd` en `web/server/vydra-server.service`.
- `src/runner.rs` + `frontend/queue.ts`: las corridas reales en Tauri generan `informe.html` y el botón **Report** abre el informe científico exacto vía `open_scientific_report`, manteniendo el visor virtual `viewer.open(true)` para los datos demo y las 10 pruebas unitarias existentes.
