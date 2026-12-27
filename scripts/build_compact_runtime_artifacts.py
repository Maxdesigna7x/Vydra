#!/usr/bin/env python3
"""Build compact production runtime artifacts for vydra_core/artifacts/.

Converts:
1. Uncompressed/gzipped metadata CSVs -> single indexed SQLite DB (`vydra_metadata.sqlite`):
   - cluster_taxonomy_summary.csv -> table `cluster_taxonomy`
   - prototype_sequence_metadata.csv.gz -> table `prototype_metadata`
   - viral_euk_class_metadata.csv -> table `viral_euk_class_metadata`
2. Pickled PyTorch prototype banks (.pt) -> L2-normalized contiguous `.fp16.npy` + `.meta.npz`:
   - Struct_prototype_bank.pt -> Struct_prototype_bank.fp16.npy + Struct_prototype_bank.meta.npz
   - Non_Struct_prototype_bank.pt -> Non_Struct_prototype_bank.fp16.npy + Non_Struct_prototype_bank.meta.npz

Original canonical base files in results/ and data/ are never modified.
"""
from __future__ import annotations

import argparse
import csv
import gzip
import hashlib
import json
import sqlite3
import time
import zlib
from pathlib import Path

import numpy as np
import torch


PROJECT_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_SOURCE_DIR = PROJECT_ROOT / "results" / "virdetect_compatible_20261021" / "references"
DEFAULT_TARGET_DIR = PROJECT_ROOT / "vydra_core" / "artifacts"

CLUSTER_COLUMNS = [
    "dataset_type", "class_name", "cluster_id", "n_sequences", "metadata_coverage",
    "representative_seq_id", "representative_accession", "representative_product",
    "representative_organism", "representative_virus_name", "representative_genus",
    "representative_family", "representative_host", "representative_source_fasta",
    "length_known", "min_length", "max_length", "mean_length", "std_length",
    "families_in_cluster", "genera_in_cluster", "hosts_in_cluster",
    "virus_names_in_cluster", "products_in_cluster", "organisms_in_cluster",
    "best_taxonomic_level", "confidence", "dominant_virus_name", "virus_name_purity",
    "virus_name_coverage", "dominant_genus", "genus_purity", "genus_coverage",
    "dominant_family", "family_purity", "family_coverage", "dominant_host",
    "host_purity", "host_coverage",
]

PROTOTYPE_META_COLUMNS = [
    "dataset_type", "class_name", "seq_id",
    "accession", "phrog_id", "local_protein_id", "vi_id", "product",
    "organism", "virus_name", "genus", "family", "host",
    "length", "sequence_length", "country", "collection_date",
    "source_fasta", "header_format", "header",
]

VIRAL_EUK_COLUMNS = [
    "class_number", "cluster_rep_sequence_accession", "family_label_ncbi_2021",
    "families_in_class_2021", "family_label_ncbi_2023", "sequences_per_class",
    "inventory_scope", "canonical_train_sequences", "canonical_validation_sequences",
    "canonical_test_sequences", "biological_description_source", "sequences_percent",
    "max_length", "mean_length", "std_length", "kmers_per_class", "kmers_percent",
    "protein_description", "protein_function_class", "host", "molecule_type", "genus",
]


def file_sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(8 * 1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def _pack_row(row: dict, keys: list[str], int_keys: set[str] | None = None, zdict: bytes = b"") -> bytes:
    """Store only non-empty fields as zlib-compressed UTF-8 JSON (optionally with shared zdict)."""
    payload = {}
    int_keys = int_keys or set()
    for k in keys:
        v = row.get(k, "")
        if v is None or v == "":
            continue
        payload[k] = int(float(v)) if k in int_keys else str(v)
    raw = json.dumps(payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if zdict:
        comp = zlib.compressobj(level=6, zdict=zdict)
        return comp.compress(raw) + comp.flush()
    return zlib.compress(raw, level=6)


def _build_zdict(samples: list[bytes], max_bytes: int = 32768) -> bytes:
    """Concatenate representative JSON rows into a shared zlib preset dictionary."""
    buf = bytearray()
    for s in samples:
        if len(buf) + len(s) > max_bytes:
            break
        buf.extend(s)
    return bytes(buf)


def build_sqlite(source_dir: Path, fallback_dir: Path, db_path: Path) -> None:
    def find_file(name: str) -> Path:
        for d in (source_dir, fallback_dir):
            p = d / name
            if p.is_file():
                return p
        raise FileNotFoundError(f"Could not find {name} in {source_dir} or {fallback_dir}")

    cluster_csv = find_file("cluster_taxonomy_summary.csv")
    proto_gz = find_file("prototype_sequence_metadata.csv.gz")
    viral_euk_csv = find_file("viral_euk_class_metadata.csv")

    cluster_value_cols = [c for c in CLUSTER_COLUMNS if c not in ("dataset_type", "class_name", "cluster_id")]
    proto_value_cols = [c for c in PROTOTYPE_META_COLUMNS if c not in ("dataset_type", "class_name", "seq_id")]
    ve_value_cols = [c for c in VIRAL_EUK_COLUMNS if c != "class_number"]

    # Build a 32 KiB shared zlib dictionary from representative rows for cross-row compression
    samples: list[bytes] = []
    with cluster_csv.open("r", encoding="utf-8", newline="") as f:
        for i, row in enumerate(csv.DictReader(f)):
            if i % 200 == 0:
                samples.append(json.dumps({k: row[k] for k in cluster_value_cols if row.get(k)}, separators=(",", ":")).encode("utf-8"))
                if len(samples) >= 40:
                    break
    with gzip.open(proto_gz, "rt", encoding="utf-8", newline="") as f:
        for i, row in enumerate(csv.DictReader(f)):
            if i % 1500 == 0:
                samples.append(json.dumps({k: row[k] for k in proto_value_cols if row.get(k)}, separators=(",", ":")).encode("utf-8"))
                if len(samples) >= 140:
                    break
    zdict = _build_zdict(samples, 32768)

    tmp = db_path.with_suffix(".sqlite.tmp")
    if tmp.exists():
        tmp.unlink()

    conn = sqlite3.connect(str(tmp))
    try:
        conn.execute("PRAGMA journal_mode = OFF")
        conn.execute("PRAGMA synchronous = OFF")
        conn.execute("PRAGMA page_size = 4096")

        conn.execute("CREATE TABLE meta_info (key TEXT PRIMARY KEY, value BLOB) WITHOUT ROWID")
        conn.execute("INSERT INTO meta_info VALUES ('schema_version', '2')")
        conn.execute("INSERT INTO meta_info VALUES ('encoding', 'zlib-zdict-sparse-json')")
        conn.execute("INSERT INTO meta_info VALUES ('zdict', ?)", (zdict,))

        # 1. cluster_taxonomy
        conn.execute(
            "CREATE TABLE cluster_taxonomy ("
            "dataset_type TEXT NOT NULL, class_name TEXT NOT NULL, cluster_id INTEGER NOT NULL, "
            "payload BLOB NOT NULL, "
            "PRIMARY KEY (dataset_type, class_name, cluster_id)) WITHOUT ROWID"
        )
        with cluster_csv.open("r", encoding="utf-8", newline="") as f:
            batch = []
            for row in csv.DictReader(f):
                batch.append((
                    str(row["dataset_type"]),
                    str(row["class_name"]),
                    int(float(row["cluster_id"])),
                    _pack_row(row, cluster_value_cols, {"n_sequences"}, zdict),
                ))
                if len(batch) >= 5000:
                    conn.executemany("INSERT OR REPLACE INTO cluster_taxonomy VALUES (?,?,?,?)", batch)
                    batch.clear()
            if batch:
                conn.executemany("INSERT OR REPLACE INTO cluster_taxonomy VALUES (?,?,?,?)", batch)

        # 2. prototype_metadata
        conn.execute(
            "CREATE TABLE prototype_metadata ("
            "dataset_type TEXT NOT NULL, class_name TEXT NOT NULL, seq_id TEXT NOT NULL, "
            "payload BLOB NOT NULL, "
            "PRIMARY KEY (dataset_type, class_name, seq_id)) WITHOUT ROWID"
        )
        with gzip.open(proto_gz, "rt", encoding="utf-8", newline="") as f:
            batch = []
            for row in csv.DictReader(f):
                batch.append((
                    str(row["dataset_type"]),
                    str(row["class_name"]),
                    str(row["seq_id"]),
                    _pack_row(row, proto_value_cols, None, zdict),
                ))
                if len(batch) >= 10000:
                    conn.executemany("INSERT OR REPLACE INTO prototype_metadata VALUES (?,?,?,?)", batch)
                    batch.clear()
            if batch:
                conn.executemany("INSERT OR REPLACE INTO prototype_metadata VALUES (?,?,?,?)", batch)

        # 3. viral_euk_class_metadata
        conn.execute(
            "CREATE TABLE viral_euk_class_metadata ("
            "class_number TEXT NOT NULL PRIMARY KEY, payload BLOB NOT NULL) WITHOUT ROWID"
        )
        with viral_euk_csv.open("r", encoding="utf-8", newline="") as f:
            batch = [
                (str(int(float(row["class_number"]))), _pack_row(row, ve_value_cols, None, zdict))
                for row in csv.DictReader(f)
            ]
            conn.executemany("INSERT OR REPLACE INTO viral_euk_class_metadata VALUES (?,?)", batch)

        # 4. viral_euk_taxonomy_summary (optional reconstructed taxonomic summary for reports)
        ve_tax_csv = PROJECT_ROOT / "results" / "viral_euk_class_metadata" / "viral_euk_class_taxonomy_summary.csv"
        if ve_tax_csv.is_file():
            conn.execute(
                "CREATE TABLE viral_euk_taxonomy_summary ("
                "fine_class TEXT NOT NULL PRIMARY KEY, payload BLOB NOT NULL) WITHOUT ROWID"
            )
            with ve_tax_csv.open("r", encoding="utf-8", newline="") as f:
                reader = csv.DictReader(f)
                tax_cols = [c for c in (reader.fieldnames or []) if c != "fine_class"]
                batch = [
                    (str(row["fine_class"]).strip(), _pack_row(row, tax_cols, None, zdict))
                    for row in reader
                    if row.get("fine_class") not in (None, "")
                ]
                conn.executemany("INSERT OR REPLACE INTO viral_euk_taxonomy_summary VALUES (?,?)", batch)

        conn.commit()
        conn.execute("VACUUM")
    finally:
        conn.close()

    tmp.replace(db_path)
    print(f"Built {db_path.name}: {db_path.stat().st_size / 1e6:.2f} MB (zdict={len(zdict)} B)")


def convert_prototype_bank(pt_path: Path, target_dir: Path, stem: str, dtype: str = "float16") -> tuple[Path, Path]:
    raw = torch.load(pt_path, map_location="cpu", weights_only=False)
    np_dtype = np.float16 if dtype == "float16" else np.float32
    suffix = "fp16" if dtype == "float16" else "fp32"

    all_vectors = []
    all_cluster_ids = []
    all_seq_ids = []
    class_slices = {}
    offset = 0

    for class_name in sorted(raw.keys(), key=str):
        entry = raw[class_name]
        if not isinstance(entry, dict):
            continue
        vectors = np.asarray(entry.get("prototypes", entry.get("centroids")), dtype=np.float32)
        cluster_ids = np.asarray(entry["cluster_ids"], dtype=np.int32)
        seq_ids = entry.get("seq_ids", [])
        if len(seq_ids) == 0:
            seq_ids = [f"{class_name}_prototype_{i}" for i in range(len(vectors))]
        seq_ids = np.asarray([str(s) for s in seq_ids], dtype=str)

        valid = cluster_ids >= 0
        vectors = vectors[valid]
        cluster_ids = cluster_ids[valid]
        seq_ids = seq_ids[valid]
        if len(vectors) == 0:
            continue

        norms = np.linalg.norm(vectors, axis=1, keepdims=True)
        vectors = (vectors / np.clip(norms, 1e-12, None)).astype(np_dtype)

        n = len(vectors)
        all_vectors.append(vectors)
        all_cluster_ids.append(cluster_ids)
        all_seq_ids.append(seq_ids)
        class_slices[str(class_name)] = {
            "start": offset,
            "end": offset + n,
            "prototype_threshold": entry.get("prototype_threshold", ""),
            "prototype_source": entry.get("prototype_source", ""),
        }
        offset += n

    merged_vecs = np.ascontiguousarray(np.concatenate(all_vectors, axis=0), dtype=np_dtype)
    merged_cids = np.ascontiguousarray(np.concatenate(all_cluster_ids, axis=0), dtype=np.int32)
    merged_sids = np.concatenate(all_seq_ids, axis=0)

    vec_path = target_dir / f"{stem}.{suffix}.npy"
    meta_path = target_dir / f"{stem}.meta.npz"
    np.save(vec_path, merged_vecs)
    np.savez_compressed(
        meta_path,
        cluster_ids=merged_cids,
        seq_ids=merged_sids,
        slices_json=np.array(json.dumps(class_slices, sort_keys=True)),
    )
    print(
        f"Converted {pt_path.name} ({pt_path.stat().st_size / 1e6:.1f} MB) -> "
        f"{vec_path.name} ({vec_path.stat().st_size / 1e6:.1f} MB) + "
        f"{meta_path.name} ({meta_path.stat().st_size / 1e6:.2f} MB)"
    )
    return vec_path, meta_path


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-dir", type=Path, default=DEFAULT_SOURCE_DIR)
    parser.add_argument("--target-dir", type=Path, default=DEFAULT_TARGET_DIR)
    parser.add_argument("--dtype", choices=("float16", "float32"), default="float16")
    args = parser.parse_args()

    t0 = time.perf_counter()
    args.target_dir.mkdir(parents=True, exist_ok=True)
    build_sqlite(args.source_dir, args.target_dir, args.target_dir / "vydra_metadata.sqlite")

    for stem in ("Struct_prototype_bank", "Non_Struct_prototype_bank"):
        pt_path = args.source_dir / f"{stem}.pt"
        if not pt_path.is_file():
            pt_path = args.target_dir / f"{stem}.pt"
        convert_prototype_bank(pt_path, args.target_dir, stem, dtype=args.dtype)

    print(f"Completed in {time.perf_counter() - t0:.2f}s")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
