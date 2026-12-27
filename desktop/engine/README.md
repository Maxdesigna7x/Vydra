# `vydra-engine` — Motor Nativo de Inferencia en Rust + ONNX Runtime

Crate independiente dentro de `Vydra-tauri/engine/` para ejecutar la cascada de Vydra (MLPs M1–M6 en ONNX Runtime + búsqueda exacta de prototipos `.fp16.npy`/`.fp32.npy` + metadatos en `vydra_metadata.sqlite`) **sin Python, Conda, PyTorch ni FAISS**.

## Compilación
```bash
# Linux con soporte GPU CUDA (por defecto) + F16C/AVX2
RUSTFLAGS="-C target-cpu=native" cargo build --release

# Solo CPU (sin CUDA EP)
RUSTFLAGS="-C target-cpu=native" cargo build --release --no-default-features
```

## Uso CLI
```bash
# Inferencia completa FASTA -> JSONL (auto|cuda|cpu)
./target/release/vydra-engine predict-fasta <in.fasta> <esm2-150m|esm2-35m|esm2-8m|prostt5> <onnx_dir> <artifacts_dir> <m4_ref_dir> <out.jsonl> auto

# Benchmark de encoder ONNX en CPU o GPU CUDA
./target/release/vydra-engine bench-encoder <in.fasta> esm2-8m <encoder_dir> cuda

# Clasificar embeddings .npy
./target/release/vydra-engine classify <embeddings.npy> <onnx_dir> <artifacts_dir> <out.jsonl> auto

# Benchmark de búsqueda exacta f16 vs f32
./target/release/vydra-engine bench-search <bank.npy> <queries.npy> 20
```
