# Guía de Subida de Modelos y Artefactos a Hugging Face Hub

Los archivos grandes (>50 MB: modelos ONNX, bancos `.fp16.npy`, `vydra_metadata.sqlite` y ProstT5 solo-encoder) **no se suben a GitHub**; se alojan en **Hugging Face Hub** (sin límite de 2 GB por archivo, con descarga resumible y verificación SHA-256).

## Repositorio recomendado en Hugging Face
Crea un repositorio de tipo **Model** en Hugging Face bajo tu cuenta:
- **`Maxdesigna7x/Vydra-models`** (o separado: `Maxdesigna7x/Vydra-runtime-assets` + `Maxdesigna7x/Vydra-ProstT5-encoder-fp16`).

### Estructura recomendada dentro de `Maxdesigna7x/Vydra-models`

| Ruta en Hugging Face | Archivo(s) local(es) a subir | Peso aprox. | Obligatorio |
| --- | --- | ---: | --- |
| `shared/vydra_metadata.sqlite` | `vydra_core/artifacts/vydra_metadata.sqlite` (4 tablas: fagos + vecinos + `viral_euk` + taxonomía) | 68 MB | Sí (compartido por todos los modelos) |
| `shared/m4_reference/` | `vydra_core/m4_reference/m4-reference.zip` + `manifest.json` | 14 MB | Sí (para M4 con MMseqs2) |
| `profiles/esm2-150m/` *(default)* | Exportar con `scripts/export_onnx_models.py --esm-profile-dir ~/.local/share/vydra/profiles/esm2-150m --out-dir ...` (`encoder/`, `heads/`, `Struct/Non_Struct .fp16.npy + .meta.npz`, `label_classes.json`) | ~607–905 MB | Default |
| `profiles/esm2-35m/` | Igual para `esm2-35m` | ~300–368 MB | Opcional |
| `profiles/esm2-8m/` | `~/.local/share/vydra/onnx/esm2-8m/` *(ya exportado y verificado)* | 187 MB | Opcional (ultraligero) |
| `profiles/prostt5/heads/` + bancos | `models/onnx/prostt5/heads/` + `label_classes.json` + `vydra_core/artifacts/{Struct,Non_Struct}_prototype_bank.{fp16.npy,meta.npz}` | ~498 MB | Opcional |
| `profiles/prostt5/encoder/` | `models/prostt5_encoder_fp16/` *(safetensors fp16)* y/o `model.onnx` + `model.onnx_data` | 3.10 GB | Opcional |

## Comandos para subir todo a Hugging Face Hub

```bash
# 1. Iniciar sesión (una sola vez)
huggingface-cli login

# 2. Crear el repositorio de modelos (si no existe)
huggingface-cli repo create Vydra-models --type model

# 3. Subir artefactos compartidos (SQLite 4 tablas + M4 MMseqs2)
huggingface-cli upload Maxdesigna7x/Vydra-models vydra_core/artifacts/vydra_metadata.sqlite shared/vydra_metadata.sqlite
huggingface-cli upload Maxdesigna7x/Vydra-models vydra_core/m4_reference shared/m4_reference

# 4. Subir perfil esm2-8m ya exportado
huggingface-cli upload Maxdesigna7x/Vydra-models ~/.local/share/vydra/onnx/esm2-8m profiles/esm2-8m

# 5. Subir ProstT5 solo-encoder (3.1 GB) + heads ONNX + bancos fp16
huggingface-cli upload Maxdesigna7x/Vydra-models models/prostt5_encoder_fp16 profiles/prostt5/encoder_safetensors
huggingface-cli upload Maxdesigna7x/Vydra-models models/onnx/prostt5/heads profiles/prostt5/heads
huggingface-cli upload Maxdesigna7x/Vydra-models models/onnx/prostt5/label_classes.json profiles/prostt5/label_classes.json
huggingface-cli upload Maxdesigna7x/Vydra-models vydra_core/artifacts/Struct_prototype_bank.fp16.npy profiles/prostt5/Struct_prototype_bank.fp16.npy
huggingface-cli upload Maxdesigna7x/Vydra-models vydra_core/artifacts/Struct_prototype_bank.meta.npz profiles/prostt5/Struct_prototype_bank.meta.npz
huggingface-cli upload Maxdesigna7x/Vydra-models vydra_core/artifacts/Non_Struct_prototype_bank.fp16.npy profiles/prostt5/Non_Struct_prototype_bank.fp16.npy
huggingface-cli upload Maxdesigna7x/Vydra-models vydra_core/artifacts/Non_Struct_prototype_bank.meta.npz profiles/prostt5/Non_Struct_prototype_bank.meta.npz

# 6. Repetir exportación y subida para esm2-150m (default) y esm2-35m una vez descargados:
# python scripts/export_onnx_models.py --esm-profile-dir ~/.local/share/vydra/profiles/esm2-150m --out-dir ~/.local/share/vydra/onnx/esm2-150m
# huggingface-cli upload Maxdesigna7x/Vydra-models ~/.local/share/vydra/onnx/esm2-150m profiles/esm2-150m
```
