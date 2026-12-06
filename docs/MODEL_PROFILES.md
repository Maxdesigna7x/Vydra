# Model profiles in Vydra

The GUI selects ESM‑2 150M when installed and offers all installed profiles in **Embedding model**. The CLI defaults to ProstT5 and supports all four profiles via **--model**. M4 uses the same local MMseqs2 sequence reference for every profile. Phage neighbors are retrieved from the frozen structural and non-structural banks.

| Profile | Encoder weights | GPU encoder speed | Embedding dimensions | Profile download |
| --- | ---: | ---: | ---: | ---: |
| ProstT5 | 5.64 GB | 1× | 1024 | Existing install |
| ESM‑2 8M | 31 MB | ≈97× | 320 | ≈0.31 GiB |
| ESM‑2 35M | 136 MB | ≈31× | 480 | ≈0.50 GiB |
| ESM‑2 150M | 595 MB | ≈8.5× | 640 | ≈0.85 GiB |

The ESM archives contain the encoder, six MLPs, both phage banks and group annotations. They do not carry a FAISS M4 bank; M4 uses the shared MMseqs2 reference. Install only the profiles you want. The 150M had the closest global test accuracy to ProstT5 among the ESM profiles, while the 8M is the lightest. There is no single best model for every branch and sequence length.

Speed represents the median of the six throughput ratios at 75, 150, 256, 512, 768 and 1022 residues on one RTX 3060 (12 GiB), using the maximum stable batch per encoder and length. The figures exclude load, file I/O, MLP and FAISS. Short runs, CPU, and other length distributions have different speed. See the [per-length benchmark CSV](model_profile_benchmark.csv) for the underlying batch sizes and timings. Do not use these ratios to predict complete run time.

On the frozen grouped internal test, exact path accuracy with MLP was 92.08% for ProstT5, 85.95% for 8M, 88.40% for 35M and 91.66% for 150M. These are evaluation results for the tested pipelines, not confidence for an individual prediction. The length-stratified review found that ESM-2 could outperform ProstT5 on long proteins despite its lower global accuracy; the differences depended on length, head and classifier.

## Install and use

Vydra Desktop 0.3.9 prepares all four encoders in the selected data directory.
The installer includes MMseqs2 and its shared M4 reference. Open **New task**
to choose an encoder for each run.

Use the standard [Vydra installation](../README.md) and install the Python decompression dependency with `python -m pip install zstandard`. For the standalone CLI or browser GUI, use [MMseqs2 18-8cc5c](https://github.com/soedinglab/MMseqs2/releases/tag/18-8cc5c) on PATH or set `VYDRA_MMSEQS` to its executable. The [model profiles release](https://github.com/Maxdesigna7x/Vydra/releases/tag/model-profiles-m4-v2) provides verified archives. The installer downloads only the selected profile and checks the archive and extracted artifacts before activating it.

```bash
python scripts/install_model_profile.py esm2-8m
./vydra predict --model esm2-8m --fasta proteins.fasta --offline --format json
./vydra gui
```

Repeat the installer with **esm2-35m** or **esm2-150m** for the other models. The existing ProstT5 encoder and group references still use **vydra download-model** and **vydra download-artifacts**. A completely new ESM installation uses its own references. The GUI updates model availability when reloaded. If the system disk is tight, set **VYDRA_PROFILE_ROOT** to a mounted data disk and pass **--downloads** to the installer for staging. Free space is needed for both archive parts and extraction. The default root is **~/.local/share/vydra/profiles**, with parts under **~/.cache/vydra/profile-downloads**. Installed profiles work offline. Outputs with checkpoints can be resumed by repeating the same command with **--resume**. Keep the same input, model profile, classifier and device. The checkpoint verifies that identity before reusing saved vectors and predictions. **--embedding** remains available for the legacy ProstT5 input format.

## Reference identity and output

M4 uses the 195,870 labeled training proteins from the frozen V2 partition. Validation and test records are excluded. MMseqs2 runs on CPU and assigns the class of the best returned alignment. When there is no alignment, the hierarchy ends at `viral/eukariota`.

See `m4_mmseqs` in JSONL and `m4_mmseqs.*` in CSV for status and alignment metrics. The report includes a filter for hits and abstentions. The run metadata records the binary version, reference checksums and search parameters.

The CLI supports `--m4-classifier mlp`, `faiss` and `both` for legacy analyses. ESM profile downloads use v2 by default. To fetch the optional legacy FAISS bank, use `--include-legacy-m4-bank`; the CLI then uses the historical [M4 v1 profile release](https://github.com/Maxdesigna7x/Vydra/releases/tag/model-profiles-m4-v1), which remains available. ProstT5 continues to use its existing package in v1. Phage banks retain 25,891 structural and 217,235 non-structural representatives. [ESM‑2 license](ESM2-LICENSE.txt).
