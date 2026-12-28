# Changelog

## v0.4.0 (Native Rust + Tauri + ONNX Runtime + Web Server) — 2026-12-28

- Replaced the Electron desktop wrapper with the native **Rust + Tauri + ONNX Runtime** application (`desktop/`, including `desktop/engine/`), plus standalone native HTTP server (`vydra-server` + `systemd` service).
- Unified minimalist 3-view UI shared byte-for-byte between Desktop and Web Server (`Runs` with live encoder progress `done/total seqs`, `%`, `seq/s`, `New task`, `Models & installation` wizard, and in-app scientific `informe.html` viewer).
- Upgraded ESM-2 ONNX encoders (`esm2-150m` default, `35m`, `8m`) to **FP16 + fused 1D-FlashAttention (`com.microsoft::MultiHeadAttention`)** (50% smaller, 3.4x–3.9x faster on GPU, 1.37x faster on CPU), plus dynamic token-budget batching, single VRAM probe, automatic OOM backoff, and L1-tiled batched prototype search.
- Native Rust `informe.html` report generator (~1 ms) with 100% visual parity to the original scientific report and embedded offline FASTA/CSV exports.
- Moved the previous Electron app to `legacy/desktop_electron/` and kept `vydra_core/` as the legacy Python runtime / research reference.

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
