<div align="center">
  <img src="docs/images/vydra-icon.webp" width="88" alt="Vydra logo">
  <h1>Vydra</h1>
  <p><strong>Classify protein sequences and inspect the biological evidence behind their predictions.</strong></p>
  <p><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="https://github.com/Maxdesigna7x/Vydra/issues">Report a problem</a></p>
  <p>Native Rust Desktop &amp; Web Server · CPU or NVIDIA GPU · Interactive reports · CSV and FASTA exports</p>
</div>

Vydra analyzes **amino-acid sequences** in protein FASTA files. It distinguishes cellular and viral proteins, separates bacteriophages from eukaryotic viruses, and predicts ten structural components of phages. For phage proteins, it also retrieves nearby reference proteins and their annotations so you can inspect the evidence.

**Research software:** predictions and reference annotations support biological interpretation. They do not establish a query's species, host, or experimentally confirmed function.

[Download Vydra v0.4.0 (Latest Release)](https://github.com/Maxdesigna7x/Vydra/releases/latest) · [Quick install](#install-once) · [Run the interface](#analyze-your-proteins) · [Web Server](#web-server-mode) · [Read the results](#understand-the-results) · [Export proteins](#filter-and-export) · [Troubleshooting](#troubleshooting)

**Choose an embedding model.** Vydra defaults to **ESM‑2 150M** (FP16 + fused FlashAttention ONNX, ~1.1 GB total profile). You can also install **ESM‑2 35M** (~640 MB), **ESM‑2 8M** (~540 MB), or **ProstT5 Encoder fp16** (~3.6 GB) directly from the built-in **Models &amp; installation** view (hosted on Hugging Face: [`RandyA7X/Vydra-models`](https://huggingface.co/RandyA7X/Vydra-models)). All profiles share the compact `vydra_metadata.sqlite` database and bundled **MMseqs2** M4 reference (~82 MB).

## What you receive

| Result | What it tells you |
|---|---|
| Cellular classification | Bacteria, Archaea, or Eukaryota. |
| Viral classification | Phage or eukaryotic-virus protein. |
| Eukaryotic-virus group | One of 978 protein groups, with published VirDetect-AI class annotations. These are not 978 species or 978 distinct functions. |
| Phage structural category | Baseplate, collar, head–tail joining, major/minor capsid, major/minor tail, portal, tail fiber, or tail sheath. |
| Phage reference evidence | Up to five nearest prototypes within the predicted class, their similarities and individual annotations, plus context from the assigned cluster. |
| Saved report and files | An interactive HTML report, complete prediction tables, input provenance, run timings, and filtered exports. |

All inference runs on your computer. Internet access is needed only to obtain software, models, and reference banks when they are not already installed.

## Before you start

- **Input:** protein FASTA files containing amino acids (`.faa`, `.fasta`, `.fa`, `.fas`). DNA/RNA must first be translated with a gene-prediction workflow; Vydra does not translate nucleotide sequences.
- **Zero Python / Conda required (v0.4.0+):** Vydra Desktop (`vydra-desktop`), Web Server (`vydra-server`), and CLI (`vydra-engine`) run natively in **Rust + ONNX Runtime + bundled MMseqs2**.
- **Storage:** ~110 MB compressed bundle + ~82 MB shared SQLite/M4 reference + your chosen model(s) (~1.1 GB for the recommended `ESM-2 150M` profile; ~3.6 GB if you also install `ProstT5`).

| Execution | Hardware guidance |
|---|---|
| CPU | No GPU needed; runs natively with multi-threaded ONNX Runtime and Rayon. |
| NVIDIA GPU | Automatic CUDA acceleration with FP16 Tensor Cores, fused 1D-FlashAttention, token-budget batching, and automatic OOM backoff (validated on RTX 3060 12 GB). |
| Viewing a saved report | Built directly into Vydra or open `informe.html` offline in any modern browser. |

**16 GB RAM** is comfortable for typical runs; **32 GB RAM** is recommended for very large datasets or `ProstT5` on CPU.

## Install once

### Native Linux (Recommended — v0.4.0)

Download `vydra-0.4.0-linux-x86_64.tar.gz` from [GitHub Releases](https://github.com/Maxdesigna7x/Vydra/releases/latest), extract, and run the installer:

```bash
tar -xzf vydra-0.4.0-linux-x86_64.tar.gz
cd vydra-0.4.0-linux-x86_64
./install.sh
```

Then launch the Desktop app (`vydra-desktop` or **Vydra** from your app menu). On first launch, the built-in **Models &amp; installation** assistant lets you pick your storage folder and download the core metadata + your chosen ONNX model(s) from Hugging Face.

<details>
<summary><strong>Build from source (Rust) or run Legacy Python / Conda runtime</strong></summary>

**Build native Rust binaries from source:**
```bash
git clone https://github.com/Maxdesigna7x/Vydra.git
cd Vydra/desktop/engine && cargo build --release --bin vydra-engine --bin vydra-server
cd .. && cargo build --release
```

**Legacy Python / Conda CLI (`vydra_core/`):**
```bash
conda env create -f environment.yml   # or environment-cpu.yml
conda activate vydra
./vydra doctor
```

</details>

## Analyze your proteins

Vydra Desktop (`vydra-desktop`) and Vydra Web Server (`vydra-server`) share the **exact same minimalist interface**:

![Vydra unified minimalist interface showing Runs queue and completed report](docs/images/local-gui-dark.png)

1. Click **New task** to open the processing view — drop a FASTA file, pick a local file/folder, or paste protein sequences directly.
2. Select an installed **Model** (`esm2-150m` by default) and **Device** (`Automatic`, `CUDA`, or `CPU`), plus an optional output folder (Desktop).
3. Click **Start processing**. Vydra returns to **Runs**, where the active task shows live encoder progress (`done / total seqs`, `%`, `seq/s`, and elapsed time) and additional tasks wait cleanly in a FIFO queue with **Cancel** support.
4. Click **Report** on any completed run to inspect the interactive scientific `informe.html` directly inside Vydra (with an **Open in browser** button and `Esc` to return).
5. Use **Models** in the header anytime to change your installation folder or download additional ONNX models.

### Web Server Mode

Run Vydra as a standalone 24/7 HTTP server on any Linux machine (zero Python/Conda):

```bash
vydra-server --host 0.0.0.0 --port 8732
```

Open `http://<server-ip>:8732/` in any browser. A ready-to-use `systemd` user unit is provided in [`web/server/vydra-server.service`](web/server/vydra-server.service) (see [`web/server/README.md`](web/server/README.md)).

## Understand the results

The report separates **model predictions**, **annotations of nearby references**, and **context of the reference group**.

<p align="center">
  <a href="docs/images/inference-results.jpg"><img src="docs/images/inference-results.jpg" width="560" alt="Vydra results report showing hierarchical classification, phage reference evidence, timings, and a filterable protein table with CSV and FASTA export"></a>
</p>

*Example saved report with 293 protein records. Counts and timings describe this particular run; they are not an accuracy benchmark. Click the image to view it at full resolution.*

- **Classification overview:** counts of predicted proteins at each step. Percentages use the corresponding parent category; they do not measure organism or virus abundance.
- **Phage reference evidence:** five nearest prototypes from the predicted class, including other clusters as alternatives. The initial reference view shows a genus/family label only when all retrieved neighbors with that field agree. Open a protein's detail to see how many annotations are available and where they disagree.
- **Cluster context:** a secondary view of the whole assigned cluster, which may be larger and more diverse than the local neighborhood.
- **Eukaryotic-virus class context:** published group annotations, including representative accession, protein description, function category, and taxonomic context when available. The report can filter proteins by MMseqs2 hit status.
- **Timing:** inference time and total processing time, including report generation when enabled; these are whole-run times, not per-protein timings.

Three quantities must be read separately:

| Quantity | Interpretation |
|---|---|
| Classifier score | Softmax preference for a category at one classification step; not calibrated biological accuracy. |
| Reference similarity | Cosine similarity between embeddings; not amino-acid identity or probability of a shared function. |
| Annotation agreement | Agreement among references with known annotations, accompanied by coverage; not independent evidence from five unrelated organisms. |

A construction threshold is reported for phage clusters. Being above it does **not** validate the new query; the engine retains the nearest-cluster assignment even below it. `Hypothetical protein` or `uncharacterized protein` means the source annotation supplies no specific function. Vydra preserves this text as reference information instead of claiming it as a known function of the query.

## Filter and export

Use the final protein table to combine filters such as **Collar + reference genus + reference family**. Choose whether phage taxonomy refers to the five nearest prototypes or the assigned cluster.

- **Export filtered CSV:** exports every matching row, with reference evidence and annotations.
- **Export filtered FASTA:** exports every matching original protein, including matches on other pages. Complete original headers, repeated original IDs, residue spelling, and terminal `*` are preserved; line wrapping is normalized.

The HTML embeds compressed original sequences for portable offline FASTA export. Export requires a modern browser and available original sequences. Embedding-only inputs and older runs without original-sequence snapshots cannot supply FASTA. Old predictions also cannot acquire five saved neighbors simply by regenerating the report; a new inference is needed.

### Files to keep

GUI runs save these files inside the selected output folder:

| File | Purpose |
|---|---|
| `informe_inferencia/informe.html` | Open to explore the results; works offline. |
| `predicciones_completas.csv` / `.jsonl` | Complete per-protein predictions and evidence. CSV contains numbered columns for the five neighbors. |
| `manifest_secuencias.csv` | Maps internal IDs to original headers, files, and lengths. |
| `secuencias_excluidas.csv` | Records excluded during input preparation and their reasons. |
| `original_sequences.jsonl` | Original headers and residues used for FASTA export and report regeneration. |
| `metadata_inferencia.json` | Settings, paths, models, run status, and timings. |
| `informe_inferencia/tiempos.csv` | Inference, report, and total processing times. |
| `informe_inferencia/secuencias.csv.gz` | Additional complete table, compressed without data loss. |

CSV files grow with the annotations of five neighbors; gzip saves space because reference text often repeats. The HTML size also grows with its embedded evidence and compressed sequences. Keep predictions, source inputs, snapshots, and metadata together for reproducibility. [Complete output guide](vydra_core/SALIDAS.md).

## Troubleshooting

| Problem | What to do |
|---|---|
| `conda` is not found | Install Conda, reopen the terminal, then follow its initialization instructions. The launcher also accepts `VYDRA_CONDA_ROOT=/path/to/conda`. |
| The launcher cannot activate the environment | Finish installation; CPU users must set `VYDRA_CONDA_ENV=vydra-cpu`. |
| Models or reference banks are missing | Activate the chosen environment; run `download-artifacts`, `download-model`, then `doctor`. |
| CUDA is unavailable | Select CPU or Automatic; CPU inference does not require CUDA. |
| Memory is insufficient | Close other heavy workloads and try Batch size = 1. Large inputs may need more RAM. |
| Input records were excluded | Check `secuencias_excluidas.csv`; verify that the input contains protein sequences. |
| FASTA export is unavailable | Check for original sequence snapshots and use a modern browser. Embeddings alone contain no recoverable residues. |
| The browser does not open | Run `./run_vydra_ui.sh --no-browser --port 8732` and open the printed local URL. Add the CPU environment override if needed. |

For offline operation, disable **Allow model downloads** after the models and banks are installed. This prohibits missing-model downloads, not local model use. [Usage FAQ](docs/GUI_FAQ.md).

## Command-line use

For automation or larger workflows, activate the appropriate Conda environment and use:

```bash
./vydra predict --fasta proteins.faa --format csv --output results/predictions.csv
./vydra predict --offline --device cpu --fasta proteins.faa --format jsonl --output results/predictions.jsonl
./vydra predict --embedding embeddings.npy --offline --format json
```

With `--output`, the CLI generates a report by default; `--no-report` disables it. Without `--output`, predictions go to the terminal and no report is created. CLI report folders are named `informe_inferencia_<output_stem>/`. [CLI guide](vydra_core/CLI.md).

<details>
<summary><strong>Technical overview and validation</strong></summary>

The selected encoder produces one embedding for the six model-specific heads (1,024 dimensions for ProstT5 or 320, 480 or 640 for ESM‑2). A protein visits only the decisions on its predicted route.

| Head | Decision |
|---|---|
| M1 | Cellular / viral |
| M2 | Bacteria / Archaea / Eukaryota |
| M3 | Phage / eukaryotic virus |
| M4 | 978 eukaryotic viral protein groups |
| M5 | Structural / non-structural phage |
| M6 | Ten structural categories |

Phage assignments use exact FAISS inner-product search on normalized reference embeddings within the predicted class. Five retrieved prototypes provide descriptive evidence; the first preserves the existing nearest-cluster assignment. Long proteins use overlapping windows, with a window of 2,048 residues for ProstT5 and 1,022 for ESM‑2.

CPU/GPU execution checks and RAM measurements are documented separately from biological performance. Internal head evaluations do not establish end-to-end accuracy on arbitrary external samples. Reference coverage, annotation quality, short fragments, and earlier classification errors affect interpretation. Additional taxonomic or functional transfer rules require independent evaluation.

- [Biological evidence and export design](docs/EVIDENCIA_BIOLOGICA_Y_EXPORTACION.md)
- [CPU/GPU validation](docs/CPU_GPU_VALIDATION.md)
- [RTX 3060 batch benchmark](docs/BATCH_BENCHMARK_RTX3060.md)
- [Historical classifier evaluation figure](docs/images/classifiers-en.png)

Run software regression checks with `python -m unittest discover -s tests -p 'test_*.py'` in the installed environment. Software tests do not certify biological accuracy.

</details>

## Documentation and support

Current CLI: **0.4.0**. [Changes in this version](CHANGELOG.md).

- [GUI guide](vydra_core/GUI.md) and [usage FAQ](docs/GUI_FAQ.md)
- [CLI guide](vydra_core/CLI.md) and [output dictionary](vydra_core/SALIDAS.md)
- [Reference evidence, FASTA export, and timings](docs/EVIDENCIA_BIOLOGICA_Y_EXPORTACION.md)
- [Report guide](docs/INFORMES_INFERENCIA.md)
- [Report an issue](https://github.com/Maxdesigna7x/Vydra/issues): include your command/settings, error log, device, and software revision; a small reproducible input helps when it can be shared.

Vydra is part of an ongoing thesis project. Until a formal publication is available, cite this repository and record its commit, model/reference versions, and analysis settings. Do not cite the results screenshot as evidence of predictive accuracy.
