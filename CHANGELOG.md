# Changelog

## Desktop 0.4.0 (Native Rust + Tauri + ONNX Runtime) — 2026-12-27

- Replaced the Electron desktop wrapper with the native **Rust + Tauri + ONNX Runtime** application (`desktop/`, including `desktop/engine/`).
- Moved the previous Electron app to `legacy/desktop_electron/` and kept `vydra_core/` as the legacy Python runtime / research reference.
- Native engine runs ESM-2 (`esm2-150m` default, `35m`, `8m`) and ProstT5 encoders via ONNX Runtime (CPU + CUDA GPU with VRAM-aware length-bucketed OOM backoff), M4 via bundled MMseqs2 with cached target DB, phage exact Top-5 search over `.fp16.npy` banks, and unified 4-table `vydra_metadata.sqlite` (`zlib` + `zdict`).
- Added reproducible conversion/export scripts (`scripts/build_compact_runtime_artifacts.py`, `scripts/export_onnx_models.py`, `scripts/setup_vydra.py`) and Hugging Face distribution guide (`docs/HUGGINGFACE_UPLOAD_GUIDE.md`).

## Unreleased

- Added selectable ProstT5, ESM‑2 8M, 35M and 150M profiles, profile-specific MLP and FAISS classification, and reference evidence from the frozen phage groups.

## Desktop 0.3.9

- New tasks select ESM‑2 150M by default. M4 uses MMseqs2.
- Windows and Linux installers include MMseqs2 and the shared M4 reference. Setup verifies the packaged dependency and prepares all four model profiles.
- Desktop downloads the compact ESM‑2 profile archives and shows model package sizes and remaining downloads in the setup assistant.

## 0.4.0 — 2026-10-13

- Phage results now include up to five nearest prototypes, individual source
  annotations, and descriptive agreement/coverage summaries. The previous
  nearest-cluster assignment is preserved, including ties.
- Reports prioritize neighbor evidence and keep whole-cluster context as a
  separate view. Published M4 class metadata is displayed directly.
- CSV outputs use numbered neighbor columns; complete JSON/JSONL retain
  structured evidence. Generic and candidate functional descriptions are
  distinguished without rewriting the source annotation.
- Filtered FASTA export preserves original headers and residues across all
  matching table pages, using a compressed snapshot embedded in the offline HTML.
- Inference and total processing times are recorded in metadata, reports, and
  timing tables.
- `run_vydra_ui.sh` locates Conda, activates the chosen environment, and opens the
  local interface. CPU users can select `VYDRA_CONDA_ENV=vydra-cpu`.
- English and Spanish README guides now follow installation, GUI use,
  interpretation, exports, and troubleshooting. A results screenshot is included.

This update does not retrain models or replace reference embeddings/clusters.
Eukaryotic viruses retain M4 group classification; cellular proteins retain M2
classification. The model/reference downloads remain pinned to their existing
versions. Software regression and export tests do not establish biological accuracy.
