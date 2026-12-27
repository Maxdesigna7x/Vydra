# Plan del Motor Nativo en Rust + ONNX Runtime (`Vydra-tauri/engine/`)

**Objetivo:** Migrar el motor de inferencia completo de Vydra a **Rust + ONNX Runtime (`ort`)**, eliminando la dependencia de Conda, Python, PyTorch, `transformers` y FAISS para el usuario final, e integrándolo limpiamente en `Vydra-tauri` sin colisionar con el trabajo de Codex en el visor/UI.

---

## 1. Arquitectura Modular sin Conflictos con Codex

- **Crate independiente:** `Vydra-tauri/engine/` (`vydra-engine`, con su propio `Cargo.toml` y `Cargo.lock`).
  - No modifica `Vydra-tauri/Cargo.toml`, `Cargo.lock`, `src/`, `frontend/` ni `ui/` mientras Codex termina la paridad visual del visor.
  - Expone tanto librería Rust (`vydra_engine`) como binario CLI (`vydra-engine`) para pruebas y benchmarks directos.
  - Cuando el visor esté listo, la integración con Tauri será añadir `vydra-engine = { path = "engine" }` y los comandos IPC correspondientes.

---

## 2. Alcance Completo de Modelos y Bancos

Todos los perfiles de Vydra usan el mismo motor unificado en Rust:

| Perfil | Dim | Encoder ONNX (fp16) | MLPs M1–M6 ONNX | Bancos Prototipos (`.fp16.npy`) | Banco M4 opcional (`.fp16.npy`) |
| --- | ---: | ---: | ---: | ---: | ---: |
| **`esm2-150m` (default)** | 640 | ~300 MB | ~8 MB | Struct 33 MB + Non_Struct 278 MB | 251 MB |
| **`esm2-35m`** | 480 | ~68 MB | ~7 MB | Struct 25 MB + Non_Struct 209 MB | 188 MB |
| **`esm2-8m`** | 320 | ~16 MB | ~6 MB | Struct 17 MB + Non_Struct 139 MB | 125 MB |
| **`prostt5` (opcional)** | 1024 | ~3.22 GB (external data) | ~12 MB | Struct 53 MB + Non_Struct 445 MB | 401 MB |

- **Metadatos compartidos:** todos los perfiles comparten un único `vydra_metadata.sqlite` (67.7 MB, leído directamente en Rust con `rusqlite` + `flate2` usando `zdict`). No se duplican CSVs por perfil.
- **M4 con MMseqs2 (base GitHub `22ba351` / Desktop 0.3.9):** la rama `viral / eukariota` clasifica mediante el binario nativo `mmseqs` (`18-8cc5c`, 17.3 MB) + `m4-reference.zip` (14.2 MB, 195,870 secuencias) invocado desde `src/m4_mmseqs.rs`, **cacheando la base `target` preindexada** en `~/.cache/vydra/mmseqs_target_<sha>/` para no reconstruirla en cada ejecución. Los perfiles `model-profiles-m4-v2` de ESM-2 ya no necesitan el banco `m4_vectors.npy`.

---

## 3. Fases de Implementación

1. **Fase 1 — Exportación a ONNX + Verificación de Paridad (script reproducible en Python):**
   - `Vydra/scripts/export_onnx_models.py`: exporta los 6 MLPs (`M1..M6`) con BatchNorm fusionado y los encoders (`ProstT5` solo-encoder en external data `fp16`, y `ESM-2` 8M/35M/150M) a `.onnx`, verificando error máximo vs. PyTorch.
2. **Fase 2 — Motor Core en Rust (`Vydra-tauri/engine/`):**
   - `fasta.rs`: lectura, cribado de proteínas vs. ADN, limpieza de `*`, chunking con solapamiento y ordenación por longitud.
   - `metadata.rs`: lectura directa de `vydra_metadata.sqlite` (`rusqlite` + `flate2` con `zdict` de `meta_info`).
   - `search.rs`: búsqueda exacta de producto interno (`Top-K`, reemplazo directo de `faiss::IndexFlatIP`) sobre `.fp16.npy` y `.fp32.npy` con `memmap2` + `rayon` + conversión SIMD, evaluando en Rust nativo la velocidad real `f16` vs. `f32`.
   - `onnx.rs`: ejecución de encoders y MLPs M1–M6 mediante `ort` (CPU + CUDA en Linux / DirectML en Windows) con backoff automático ante OOM.
   - `cascade.rs`: orquestación de la cascada jerárquica M1→M2/M3→M4/M5→M6 + vecinos de fagos + salida JSONL idéntica al contrato de `Vydra-tauri`.
3. **Fase 3 — Benchmark Real y Paridad:**
   - Comparar `vydra-engine` (Rust + ONNX) vs. `vydra` (Python optimizado, 9.66 s) sobre las mismas 17 proteínas mixtas en la RTX 3060, y benchmark nativo en Rust de búsqueda `f16` vs. `f32`.
4. **Fase 4 — Integración en `Vydra-tauri`:**
   - Conectar `vydra-engine` a `src/store.rs` y `src/main.rs` en `Vydra-tauri` una vez Codex cierre la paridad del visor.
