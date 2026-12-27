# Optimización y Migración de Artefactos de Runtime (`vydra_core/`)

Este documento explica **cómo se transformaron los artefactos originales de investigación** en los artefactos compactos de producción de `vydra_core/`, para garantizar trazabilidad y reproducibilidad futura.

> **Importante:** Todos los archivos base originales de investigación permanecen intactos en `results/virdetect_compatible_20261021/references/` y `data/03_splits_clustering/FAISS_clustering/`. Los cambios descritos aquí aplican únicamente al paquete de runtime `vydra_core/`.

---

## 1. Migración de Metadatos CSV / CSV.GZ → SQLite Único (`vydra_metadata.sqlite`)

### Qué había antes
El runtime cargaba tres archivos separados en memoria RAM:
1. `cluster_taxonomy_summary.csv` (37.6 MB, 34,524 filas): leído de forma eager al importar `engine.py` usando `pandas.read_csv().iterrows()` (~1.15 s en cada arranque).
2. `prototype_sequence_metadata.csv.gz` (7.9 MB comprimido, 243,126 filas): descomprimido completo en memoria (~1.55 s y >300 MB de RAM) al inicializar los bancos FAISS.
3. `viral_euk_class_metadata.csv` (0.5 MB, 978 filas): leído al importar `engine.py`.

### Cómo se migró
El script reproducible [scripts/build_compact_runtime_artifacts.py](../scripts/build_compact_runtime_artifacts.py) consolida los tres archivos en `vydra_core/artifacts/vydra_metadata.sqlite`:

- **Esquema (`WITHOUT ROWID` para acceso directo por B-tree sin índice secundario):**
  - `meta_info(key TEXT PRIMARY KEY, value BLOB)`: almacena `schema_version='2'`, `encoding='zlib-zdict-sparse-json'` y un diccionario compartido `zdict` (~29 KB) construido a partir de filas representativas.
  - `cluster_taxonomy(dataset_type, class_name, cluster_id, payload BLOB)` con `PRIMARY KEY (dataset_type, class_name, cluster_id)`.
  - `prototype_metadata(dataset_type, class_name, seq_id, payload BLOB)` con `PRIMARY KEY (dataset_type, class_name, seq_id)`.
  - `viral_euk_class_metadata(class_number, payload BLOB)` con `PRIMARY KEY (class_number)`.
- **Codificación de `payload`:** Cada fila se serializa como JSON UTF-8 compacto **omitiendo claves con cadena vacía `""`** y se comprime con `zlib.compressobj(level=6, zdict=zdict)`. Al leer, [vydra_core/metadata_store.py](../vydra_core/metadata_store.py) descomprime la fila individual y rellena con `""` los campos ausentes, devolviendo exactamente el mismo diccionario que el código original.
- **Resultado:**
  - Tiempo de arranque por metadatos: **2.70 s → <0.001 s** (acceso puntual por clave, ~0.05 ms por fila).
  - RAM de metadatos: **~400–600 MB → ~2 MB**.
  - Elimina por completo la dependencia de **`pandas`** en `vydra_core/`.
  - Compatibilidad hacia atrás: si `vydra_metadata.sqlite` no existe (p. ej. en perfiles ESM externos o fixtures de tests), `metadata_store.py` lee automáticamente los CSV/CSV.GZ clásicos usando solo la librería estándar (`csv`, `gzip`).

### Cómo regenerar la base SQLite desde los archivos base
```bash
python scripts/build_compact_runtime_artifacts.py \
  --source-dir results/virdetect_compatible_20261021/references \
  --target-dir vydra_core/artifacts \
  --dtype float16
```

---

## 2. Conversión de Bancos de Prototipos `.pt` → `.fp16.npy` + `.meta.npz`

### Problema original
- `Non_Struct_prototype_bank.pt` (1,343.6 MB) y `Struct_prototype_bank.pt` (160.0 MB) almacenaban arrays NumPy dentro de un único `data.pkl` sin compresión (~50% de inflación respecto al tamaño binario real en `float32`) y tardaban **5.80 s** en cargarse con `torch.load`.

### Evaluación `float32` vs. `float16` sobre embeddings reales de fagos
Evaluado sobre las 286 proteínas reales de `results/assignment_calibration/ncbi_phage_2026/inference/embeddings.npy` (2,860 consultas estructurales across 10 clases + 286 no estructurales):

| Banco | Original `.pt` | Opción 1: `.npy float32` | Opción 2: `.npy float16` | Coincidencia Top-1 `cluster_id` | Error coseno medio / máx |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Struct` (25,891 vecs) | 160.0 MB (590 ms) | 106.1 MB (7.1 ms mmap) | **53.0 MB** (43 ms) | **99.685%** (2851/2860) | 0.000032 / 0.000130 |
| `Non_Struct` (217,235 vecs) | 1,343.6 MB (5,210 ms) | 889.8 MB (1.0 ms mmap) | **444.9 MB** (763 ms) | **100.000%** (286/286) | 0.000033 / 0.000101 |
| **Total** | **1,503.6 MB** | **995.9 MB** | **497.9 MB (-67%)** | **~99.7–100.0%** | **~3×10⁻⁵** |

Se adoptó la **Opción 2 (`float16`)** para producción (`*.fp16.npy` + `*.meta.npz` con `cluster_ids`, `seq_ids` y `slices_json`), ahorrando **~1.0 GB** en disco y reduciendo la carga ~7×. Los `.pt` originales siguen en `results/` y `data/`.

---

## 3. Eliminación de Archivos Muertos en `vydra_core/artifacts/`

Se eliminaron del bundle de runtime (manteniendo copias originales en `results/` y `data/`):
- `canonical_train_metadata.csv` (321 MB)
- `Non_Struct_id_cluster_map.csv` (70 MB) y `Struct_id_cluster_map.csv` (16 MB)
- `Non_Struct_prototype_bank.csv` (32 MB) y `Struct_prototype_bank.csv` (3.6 MB)
- `class_summary.csv` (11 KB)
- `vydra_core/models/mlp_weights/diagnostics/M4_viral_euk_978_clases_batch65536.pth` (3.5 MB)
- Los archivos sustituidos por SQLite y `.fp16.npy`: `Struct_prototype_bank.pt`, `Non_Struct_prototype_bank.pt`, `cluster_taxonomy_summary.csv`, `prototype_sequence_metadata.csv.gz`, `viral_euk_class_metadata.csv`.

---

## 4. Exportación de ProstT5 Solo-Encoder (`safetensors` fp16)

El snapshot `Rostlab/ProstT5_fp16` (5.3 GB) incluye encoder y decoder, pero Vydra solo usa `T5EncoderModel`. Al exportar únicamente el encoder a `models/prostt5_encoder_fp16/model.safetensors`:
- **Peso en disco:** 5.30 GB → **3.22 GB** (**ahorra 2.08 GB**, formato `safetensors` de carga rápida).
- **Uso local inmediato:** `VYDRA_PROSTT5_PATH=models/prostt5_encoder_fp16 ./vydra predict --model prostt5 ...`
- **Distribución recomendada:** Publicar `models/prostt5_encoder_fp16/` en un repositorio propio de **Hugging Face Hub** (por ejemplo `<tu-usuario>/ProstT5-encoder-fp16`) porque Hugging Face soporta archivos >2 GB nativamente con `hf_transfer` / `snapshot_download` y caché compartida (GitHub Releases tiene límite de 2 GB por archivo individual y obligaría a dividirlo en partes).
