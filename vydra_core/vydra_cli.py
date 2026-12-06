"""Command line interface for the self-contained Vydra inference bundle."""

from __future__ import annotations

import argparse
import contextlib
import csv
import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Iterable
from urllib.error import HTTPError
from urllib.request import urlopen


BASE_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(BASE_DIR))
from inference_i18n import language_from_argv, localize_parser
from biological_context import flatten_output
from report_payloads import original_records, write_original_snapshot, update_report_timing
ARTIFACTS_DIR = BASE_DIR / "artifacts"
BANKS_DIR = Path(os.environ.get("VYDRA_DESKTOP_BANKS", ARTIFACTS_DIR))
WEIGHTS_DIR = BASE_DIR / "models" / "mlp_weights"
BUNDLED_PROSTT5_DIR = BASE_DIR / "models" / "prostt5"

MODEL_NAMES = (
    "M1_L1_viral_vs_cellular",
    "M2_cellular_3_clases",
    "M3_viral_phage_vs_euk",
    "M4_viral_euk_978_clases",
    "M5_phage_structural_vs_non",
    "M6_structural_10_clases",
)

REQUIRED_ARTIFACTS = (
    "label_classes.json",
    "Struct_prototype_bank.pt",
    "Non_Struct_prototype_bank.pt",
    "cluster_taxonomy_summary.csv",
    "viral_euk_class_metadata.csv",
    "recommended_thresholds_config.json",
    "prototype_sequence_metadata.csv.gz",
)

RELEASE_TAG = "artifacts-v1"
RELEASE_BASE_URL = f"https://github.com/Maxdesigna7x/Vydra/releases/download/{RELEASE_TAG}"
DOWNLOADABLE_ARTIFACTS = {
    "Struct_prototype_bank.pt": "30958545dee5e5e10483b682ef438bb6a950699c25936782ff6ae0b5b8fe286a",
    "Non_Struct_prototype_bank.pt": "889302cc05074090ccb908a27957d0b383438475d246f54ff4779ee99d83aed8",
}


def eprint(*values: object) -> None:
    print(*values, file=sys.stderr)


def import_engine(device_name: str, offline: bool):
    """Import the existing inference engine while keeping stdout machine-readable."""

    if str(BASE_DIR) not in sys.path:
        sys.path.insert(0, str(BASE_DIR))
    with contextlib.redirect_stdout(sys.stderr):
        import engine

    from gpu_faiss import faiss_device, select_device
    with contextlib.redirect_stdout(sys.stderr):
        engine.device = select_device(device_name)
        print(f"Inference devices: models={engine.device}, FAISS={faiss_device(engine.device)}")

    model_dir = os.environ.get("VYDRA_PROSTT5_PATH")
    if model_dir:
        resolved = Path(model_dir).expanduser().resolve()
        if not resolved.exists():
            raise FileNotFoundError(f"VYDRA_PROSTT5_PATH no existe: {resolved}")
        engine.MODEL_NAME = str(resolved)
    elif BUNDLED_PROSTT5_DIR.exists():
        engine.MODEL_NAME = str(BUNDLED_PROSTT5_DIR)
    return engine


def rows_from_records(engine, records, embeddings, progress_callback=None, checkpoint=None,
                      *, m4=None, originals=(), stage_callback=None) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = checkpoint.predictions() if checkpoint else []
    saved = len(rows)
    if progress_callback:
        progress_callback(saved, len(records))
    routes, hits = [], {}
    if m4 and saved < len(records):
        engine.release_prost_t5()
        if stage_callback:
            stage_callback("Routing proteins with M1 and M3")
        eprint("Routing proteins with M1 and M3...")
        routes = [engine.route_m4(embeddings[index]) for index in range(saved, len(records))]
        euk = {index: originals[index][1] for index, route in enumerate(routes, saved)
               if route.get(MODEL_NAMES[2], (None,))[0] == "eukariota"}
        if euk:
            if stage_callback:
                stage_callback("Searching the M4 reference with MMseqs2")
            eprint(f"Searching {len(euk):,} eukaryotic viral protein(s) against the local M4 reference...")
            hits = m4.search(euk)
    first_unsaved = saved
    for index, (record, embedding) in enumerate(zip(records, embeddings), 1):
        if index <= first_unsaved:
            if rows[index - 1]["seq_id"] != record.seq_id:
                raise ValueError("Checkpoint record order differs")
            continue
        prediction = (engine.run_hierarchy(embedding, routed=routes[index - first_unsaved - 1],
                                           m4_hit=hits.get(index - 1))
                      if m4 else engine.run_hierarchy(embedding))
        rows.append(
            {
                "seq_id": record.seq_id,
                "length": record.original_length,
                "chunked": record.chunked,
                **prediction,
            }
        )
        if checkpoint:
            checkpoint.save_predictions(json_safe(rows[saved:]), saved)
            saved = len(rows)
            checkpoint.save_progress(stage="classification", sequences_done=saved, sequences_total=len(records))
        if progress_callback:
            progress_callback(index, len(records))
    return rows


def flatten_row(row: dict[str, Any]) -> dict[str, Any]:
    return flatten_output(row)


def json_safe(value: Any) -> Any:
    try:
        import numpy as np

        if isinstance(value, np.generic):
            return value.item()
        if isinstance(value, float) and (np.isnan(value) or np.isinf(value)):
            return None
    except ImportError:
        pass
    if isinstance(value, dict):
        return {str(k): json_safe(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [json_safe(v) for v in value]
    return value


def write_csv(rows: list[dict[str, Any]], stream) -> None:
    flat_rows = [flatten_row(json_safe(row)) for row in rows]
    fields: list[str] = []
    for row in flat_rows:
        for key in row:
            if key not in fields:
                fields.append(key)
    writer = csv.DictWriter(stream, fieldnames=fields)
    writer.writeheader()
    writer.writerows(flat_rows)


def render_table(rows: Iterable[dict[str, Any]], stream, language='en') -> None:
    rows = list(rows)
    headers = ("ID", "LENGTH", "PATH", "CLUSTER", "SIMILARITY") if language == 'en' else ("ID", "LONGITUD", "RUTA", "CLUSTER", "SIMILITUD")
    values = []
    for row in rows:
        cluster = row.get("cluster_id", -1)
        similarity = row.get("cluster_similarity")
        similarity_text = "-"
        if isinstance(similarity, (int, float)) and similarity == similarity:
            similarity_text = f"{similarity:.4f}"
        values.append(
            (
                str(row.get("seq_id", "")),
                str(row.get("length", "")),
                str(row.get("path_text", "")),
                "-" if cluster in (-1, None, "") else str(cluster),
                similarity_text,
            )
        )
    widths = [len(header) for header in headers]
    for row in values:
        widths = [max(width, len(value)) for width, value in zip(widths, row)]
    print("  ".join(header.ljust(width) for header, width in zip(headers, widths)), file=stream)
    print("  ".join("-" * width for width in widths), file=stream)
    for row in values:
        print("  ".join(value.ljust(width) for value, width in zip(row, widths)), file=stream)


def emit(rows: list[dict[str, Any]], output_format: str, output: str | None, language='en') -> None:
    stream = open(output, "w", encoding="utf-8", newline="") if output else sys.stdout
    try:
        safe_rows = json_safe(rows)
        if output_format == "json":
            json.dump(safe_rows, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
        elif output_format == "jsonl":
            for row in safe_rows:
                stream.write(json.dumps(row, ensure_ascii=False) + "\n")
        elif output_format == "csv":
            write_csv(safe_rows, stream)
        else:
            render_table(safe_rows, stream, language)
    finally:
        if output:
            stream.close()
            eprint(f"Results saved to {Path(output).resolve()}" if language == 'en' else f"Resultados guardados en {Path(output).resolve()}")


def command_predict(args: argparse.Namespace) -> int:
    with contextlib.ExitStack() as stack:
        return _command_predict(args, stack)


def _command_predict(args, stack):
    from checkpoints import Checkpoint, estimate_storage, identity_for, human_bytes, check_space
    from model_profiles import PROFILES
    checkpoint = None
    if getattr(args, "checkpoint_dir", None) and not getattr(args, "checkpoint", True):
        raise ValueError("--checkpoint-dir cannot be combined with --no-checkpoint")
    use_checkpoint = bool(args.output and getattr(args, "checkpoint", True)) or bool(getattr(args, "checkpoint_dir", None))
    if getattr(args, "resume", False) and not use_checkpoint:
        raise ValueError("--resume requires --output or --checkpoint-dir and checkpoints enabled")

    def setup_checkpoint(records, text=None):
        if not records:
            raise ValueError("No records to classify")
        estimate = estimate_storage(len(records), len(text.encode("utf-8")) if text else 0,
                                    getattr(engine, "EMB_DIM", 1024), getattr(args, "_storage_report", args.report))
        if args.embedding or not use_checkpoint:
            estimate['estimated_total_bytes'] -= estimate['checkpoint_bytes'] + estimate['partial_chunk_allowance_bytes']
            estimate['embedding_bytes'] = estimate['integrity_bytes'] = estimate['checkpoint_bytes'] = estimate['partial_chunk_allowance_bytes'] = 0
        eprint(f"Disk estimate: {len(records):,} proteins; embedding checkpoint {human_bytes(estimate['checkpoint_bytes'])}; estimated total {human_bytes(estimate['estimated_total_bytes'])}. Model downloads excluded.")
        if not use_checkpoint:
            if args.output:
                check_space(Path(args.output).parent, estimate["estimated_total_bytes"])
            return None
        directory = getattr(args, "checkpoint_dir", None) or Path(str(args.output) + ".checkpoint")
        eprint("Verifying model and reference fingerprints...")
        identity = identity_for(engine, records, text, args.embedding)
        identity['input_path'] = str((args.fasta or args.embedding).resolve()) if (args.fasta or args.embedding) else None
        if getattr(engine, "active_profile", None) is not None:
            identity.update(model_profile=profile_id, classifier=classifier,
                            profile_artifacts=engine.active_profile.manifest,
                            classifier_artifacts=engine.active_profile.train_manifest)
        if m4:
            m4_source = BASE_DIR / 'm4_mmseqs.py'
            identity['assets'][str(m4_source)] = sha256_file(m4_source)
            identity['classifier_artifacts'] = m4.metadata
        identity['configuration'] = {name: getattr(args, name, None) for name in
            ('batch_size', 'max_batch_size', 'memory_fraction', 'reserve_memory_gb', 'length_bin')}
        identity['environment'] = {key: value for key, value in os.environ.items() if key.startswith('VYDRA_') and key not in ('VYDRA_PROSTT5_PATH', 'VYDRA_MMSEQS')}
        if args.output and Path(args.output).parent.resolve() != Path(directory).parent.resolve():
            check_space(Path(args.output).parent, estimate['estimated_results_bytes'] + estimate['report_allowance_bytes'] + estimate['reserve_bytes'])
        estimate_callback = getattr(args, "_storage_callback", None)
        cache = stack.enter_context(Checkpoint(directory, identity, estimate, getattr(args, "resume", False), not args.embedding))
        if estimate_callback:
            estimate_callback(json.loads((cache.directory / "storage_estimate.json").read_text()))
        eprint(f"Checkpoint: {cache.directory}" + (" (resuming)" if getattr(args, "resume", False) else ""))
        return cache
    if getattr(args, 'estimate_only', False):
        if args.embedding:
            raise ValueError('--estimate-only currently accepts protein sequences/FASTA; use the normal run for embedding inputs')
        text = args.seq if args.seq is not None else (Path(args.fasta).read_text(encoding='utf-8') if args.fasta else sys.stdin.read())
        count = sum(1 for _ in original_records(text))
        if not count:
            raise ValueError('No sequences found')
        estimate = estimate_storage(count, len(text.encode('utf-8')), dimension=PROFILES[getattr(args, 'model', 'prostt5')]['dimension'], report=args.report)
        if not getattr(args, 'checkpoint', True):
            estimate['estimated_total_bytes'] -= estimate['checkpoint_bytes'] + estimate['partial_chunk_allowance_bytes']
            estimate['embedding_bytes'] = estimate['integrity_bytes'] = estimate['checkpoint_bytes'] = estimate['partial_chunk_allowance_bytes'] = 0
        if args.output:
            estimate['available_bytes'] = check_space(Path(args.output).parent, 0)
            estimate['enough_space'] = estimate['available_bytes'] >= estimate['estimated_total_bytes']
        print(json.dumps(estimate, indent=2))
        return 0
    started = time.perf_counter()
    started_at = datetime.now(timezone.utc).isoformat()
    engine = import_engine(args.device, args.offline)
    profile_id = getattr(args, "model", "prostt5")
    classifier = getattr(args, "classifier", None)
    if classifier is None and getattr(args, "resume", False):
        directory = getattr(args, "checkpoint_dir", None) or Path(str(args.output) + ".checkpoint")
        identity_file = Path(directory) / "identity.json"
        if identity_file.is_file():
            classifier = json.loads(identity_file.read_text(encoding="utf-8")).get("classifier", "mlp")
    classifier = classifier or ("mlp" if args.embedding else "mmseqs2")
    if args.embedding and classifier == "mmseqs2":
        raise ValueError("MMseqs2 M4 requires protein sequences. Use FASTA input or select a legacy M4 classifier.")
    m4 = None
    if classifier == "mmseqs2":
        from m4_mmseqs import M4Classifier
        m4 = M4Classifier()
    if args.embedding and profile_id != "prostt5":
        raise ValueError("Precomputed embeddings are currently supported only with the legacy ProstT5 profile")
    if hasattr(engine, "configure_profile"):
        engine.configure_profile(profile_id, classifier)
    with contextlib.redirect_stdout(sys.stderr):
        engine.require_faiss_gpu()

    if args.embedding:
        with contextlib.redirect_stdout(sys.stderr):
            # The web helper treats objects with a ``name`` attribute as upload
            # objects. Pass a string so pathlib.Path.name does not strip the
            # parent directory from a normal CLI path.
            records, embeddings = engine.load_embedding_file(str(args.embedding.resolve()))
        checkpoint = setup_checkpoint(records)
    else:
        from folder_inputs import resolve_model_path
        if args.seq is not None:
            text = args.seq
        elif args.fasta is not None:
            text = Path(args.fasta).read_text(encoding="utf-8")
        else:
            text = sys.stdin.read()
        records = engine.parse_fasta_text(text)
        if not records:
            raise ValueError("No se encontro ninguna secuencia valida")
        if args.output:
            preflight = estimate_storage(len(records), len(text.encode('utf-8')), PROFILES[profile_id]['dimension'], report=args.report)
            # Resumed checkpoints already occupy space and are checked below.
            if not getattr(args, 'resume', False):
                check_space(Path(args.output).parent, preflight['estimated_total_bytes'] - (0 if use_checkpoint else preflight['checkpoint_bytes'] + preflight['partial_chunk_allowance_bytes']))
        if profile_id == "prostt5":
            model_path = resolve_model_path(None, args.offline, args.language)
        else:
            model_path = engine.active_profile.directory / "encoder"
        engine.MODEL_NAME = str(model_path)
        checkpoint = setup_checkpoint(records, text)
        eprint(f"Generating embeddings for {len(records)} sequence(s)..." if args.language == 'en' else f"Generando embeddings de {len(records)} secuencia(s)...")
        with contextlib.redirect_stdout(sys.stderr):
            embeddings = engine.embed_records(
                records,
                **({"progress_callback": args._embedding_progress_callback} if getattr(args, "_embedding_progress_callback", None) else {}),
                **({"chunk_progress_callback": args._chunk_progress_callback} if getattr(args, "_chunk_progress_callback", None) else {}),
                batch_size=args.batch_size,
                max_batch_size=args.max_batch_size,
                memory_fraction=args.memory_fraction,
                reserve_memory_gb=args.reserve_memory_gb,
                length_bin=args.length_bin,
                **({"checkpoint": checkpoint} if checkpoint else {}),
            )

    eprint(f"Classifying {len(records)} record(s): MLP routing (M4: {classifier.upper()}) on {engine.device}..." if args.language == 'en' else f"Clasificando {len(records)} registro(s): ruta MLP (M4: {classifier.upper()}) en {engine.device}...")
    originals = list(original_records(text)) if not args.embedding else []
    if not args.embedding and len(originals) != len(records):
        raise ValueError('Original FASTA records do not match inference records')
    with contextlib.redirect_stdout(sys.stderr):
        rows = rows_from_records(engine, records, embeddings, getattr(args, "_progress_callback", None),
                                 checkpoint, m4=m4, originals=originals,
                                 stage_callback=getattr(args, "_classification_stage_callback", None))
    source = args.fasta or args.embedding
    id_counts = {}
    for row in rows:
        id_counts[row['seq_id']] = id_counts.get(row['seq_id'], 0) + 1
    duplicate_ids = any(n > 1 for n in id_counts.values())
    source_hash = sha256_file(source.expanduser().resolve()) if source else None
    for index, row in enumerate(rows, 1):
        original_id = row['seq_id']
        row['original_id'] = original_id
        row['original_header'] = originals[index - 1][0] if originals else original_id
        if duplicate_ids:
            row['seq_id'] = f'R{index:07d}:{original_id}'
        if source:
            resolved = source.expanduser().resolve()
            row.update(source_path=str(resolved), source_relative_path=resolved.name,
                       source_file=resolved.name, source_folder=str(resolved.parent), source_file_sha256=source_hash)
    inference_seconds = round(time.perf_counter() - started, 6)
    for row in rows:
        row['run_inference_seconds'] = inference_seconds
        row.update(model_profile=profile_id, classifier=classifier, m4_classifier=classifier)
    comparison = [row.get("m4_comparison", {}).get("agreement") for row in rows]
    m4_statuses = [row.get("m4_mmseqs", {}).get("status") for row in rows]
    runtime_profile = getattr(engine, 'active_profile', None)
    timing = {'started_at': started_at, 'inference_seconds': inference_seconds,
              'model_profile': profile_id, 'classifier': classifier, 'm4_classifier': classifier,
              'profile_artifacts': runtime_profile.manifest if runtime_profile else None,
              'classifier_artifacts': m4.metadata if m4 else runtime_profile.train_manifest if runtime_profile else None,
              'm4_hits': m4_statuses.count('best_hit'),
              'm4_no_hit': m4_statuses.count('no_alignment_returned'),
              'resumed': bool(getattr(args, 'resume', False)),
              'checkpoint_dir': str(checkpoint.directory) if checkpoint else None,
              'm4_compared': sum(value in ('agree', 'disagree') for value in comparison),
              'm4_agree': comparison.count('agree'), 'm4_disagree': comparison.count('disagree'),
              'scope': 'current attempt; model/input loading, embeddings and classification; report time separate'}
    report_dir = None
    metadata_path = None
    if args.output:
        output = Path(args.output).resolve()
        output.parent.mkdir(parents=True, exist_ok=True)
        metadata_path = output.with_suffix(output.suffix + '.metadata.json')
        snapshot_path = output.with_suffix(output.suffix + '.original_sequences.jsonl')
        if originals:
            write_original_snapshot(snapshot_path, ((row['seq_id'], h, s) for row, (h, s) in zip(rows, originals)))
        timing.update(status='complete', input_type='embedding' if args.embedding else 'protein',
                      original_sequences_path=str(snapshot_path) if originals else None)
    emit(rows, args.format, args.output, args.language)
    if args.report and args.output:
        report_path = BASE_DIR / 'inference_report.py'
        spec = importlib.util.spec_from_file_location('vydra_report_inference', report_path)
        report_module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(report_module)
        output = Path(args.output).resolve()
        report_dir = output.parent / f'informe_inferencia_{output.stem}'
        report_dir.mkdir(parents=True, exist_ok=True)
        (report_dir / 'metadata_inferencia.json').write_text(json.dumps(timing, indent=2) + '\n', encoding='utf-8')
        # Keep a structured input even when the requested output is a table or JSON.
        report_input = report_dir / 'predicciones.jsonl'
        with report_input.open('w', encoding='utf-8') as stream:
            for row in rows:
                stream.write(json.dumps(json_safe(row), ensure_ascii=False, allow_nan=False) + '\n')
        report_started = time.perf_counter()
        report_module.generate_report(report_input, report_dir,
                                      report_module.DEFAULT_TAXONOMY if report_module.DEFAULT_TAXONOMY.is_file() else None,
                                      sequence_export=args.sequence_export, language=args.language)
        timing['report_seconds'] = round(time.perf_counter() - report_started, 6)
        report_module.write_run_readme(output.parent, report_dir, prediction_path=output, language=args.language)
        eprint(f'Report saved to {report_dir / "informe.html"}' if args.language == 'en' else f'Informe guardado en {report_dir / "informe.html"}')
    timing['total_processing_seconds'] = round(time.perf_counter() - started, 6)
    timing['finished_at'] = datetime.now(timezone.utc).isoformat()
    if metadata_path:
        metadata_path.write_text(json.dumps(timing, indent=2) + '\n', encoding='utf-8')
    if report_dir:
        (report_dir / 'metadata_inferencia.json').write_text(json.dumps(timing, indent=2) + '\n', encoding='utf-8')
        update_report_timing(report_dir, timing)
    eprint((f"Inference: {inference_seconds:.2f} s · Total processing: {timing['total_processing_seconds']:.2f} s")
           if args.language == 'en' else
           (f"Inferencia: {inference_seconds:.2f} s · Procesamiento total: {timing['total_processing_seconds']:.2f} s"))
    return 0


def model_cache_candidates() -> list[Path]:
    paths = [BUNDLED_PROSTT5_DIR]
    configured = os.environ.get("VYDRA_PROSTT5_PATH")
    if configured:
        paths.insert(0, Path(configured).expanduser())
    hf_home = Path(os.environ.get("HF_HOME", Path.home() / ".cache" / "huggingface"))
    paths.append(hf_home / "hub" / "models--Rostlab--ProstT5")
    return paths


def command_doctor(args: argparse.Namespace) -> int:
    english = getattr(args, 'language', 'en') == 'en'
    missing = 'MISSING' if english else 'FALTA'
    problems = 0
    print("Vydra CLI - installation check\n" if english else "Vydra CLI - diagnostico\n")
    print(f"Package: {BASE_DIR}" if english else f"Paquete: {BASE_DIR}")

    try:
        from m4_mmseqs import M4Classifier
        print(f"[OK] MMseqs2 M4: {M4Classifier().metadata['mmseqs_version']}")
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as exc:
        print(f"[{missing}] MMseqs2 M4: {exc}")
        problems += 1

    for module in ("torch", "transformers", "sentencepiece", "faiss", "numpy", "pandas"):
        found = importlib.util.find_spec(module) is not None
        print(f"[{'OK' if found else missing}] {'dependency' if english else 'dependencia'} {module}")
        problems += int(not found)

    try:
        if str(BASE_DIR) not in sys.path:
            sys.path.insert(0, str(BASE_DIR))
        from gpu_faiss import faiss_device, select_device, require_backend

        selected = select_device("auto")
        index_backend = faiss_device(selected)
        require_backend(index_backend)
        print(f"[OK] Inference backends: models={selected}, FAISS={index_backend}")
    except (ImportError, RuntimeError) as exc:
        print(f"[{missing}] FAISS unavailable: {exc}" if english else f"[FALTA] FAISS no disponible: {exc}")
        problems += 1

    for model_name in MODEL_NAMES:
        path = WEIGHTS_DIR / f"{model_name}.pth"
        print(f"[{'OK' if path.is_file() else missing}] {path.relative_to(BASE_DIR)}")
        problems += int(not path.is_file())

    for name in REQUIRED_ARTIFACTS:
        path = (BANKS_DIR if name in DOWNLOADABLE_ARTIFACTS else ARTIFACTS_DIR) / name
        label = path.relative_to(BASE_DIR) if path.is_relative_to(BASE_DIR) else path
        print(f"[{'OK' if path.is_file() else missing}] {label}")
        problems += int(not path.is_file())

    local_prostt5 = None
    try:
        from folder_inputs import resolve_model_path
        local_prostt5 = resolve_model_path(None, offline=True, language='en')
    except Exception:
        pass
    if local_prostt5:
        print(f"[OK] ProstT5 local: {local_prostt5}")
    else:
        print("[NOTICE] ProstT5 is not cached locally; protein inputs will require a model download" if english else "[AVISO] ProstT5 no esta guardado localmente; las secuencias requeriran descargarlo una vez")

    if problems:
        print(f"\nInstallation check: {problems} issue(s) prevent inference." if english else f"\nDiagnostico: {problems} problema(s) que impiden la inferencia.")
        return 1
    print("\nInstallation check: Vydra artifacts are ready." if english else "\nDiagnostico: artefactos Vydra listos.")
    return 0


def command_download_model(args: argparse.Namespace) -> int:
    try:
        from huggingface_hub import snapshot_download
    except ImportError as exc:
        raise RuntimeError("Falta huggingface_hub; instala las dependencias de Vydra") from exc
    target = Path(args.directory).expanduser().resolve() if args.directory else BUNDLED_PROSTT5_DIR
    target.mkdir(parents=True, exist_ok=True)
    eprint(f"Downloading the pinned ProstT5 model to {target}...")
    from folder_inputs import MODEL_REPO, MODEL_REVISION
    snapshot_download(repo_id=MODEL_REPO, revision=MODEL_REVISION, local_dir=target,
                      allow_patterns=["*.json", "*.model", "*.bin", "*.safetensors"])
    print(target)
    return 0


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(8 * 1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def command_download_artifacts(args: argparse.Namespace) -> int:
    BANKS_DIR.mkdir(parents=True, exist_ok=True)
    for filename, expected_hash in DOWNLOADABLE_ARTIFACTS.items():
        destination = BANKS_DIR / filename
        if destination.exists() and not args.force:
            eprint(f"Ya existe: {destination}")
            continue
        partial = destination.with_suffix(destination.suffix + ".part")
        url = f"{RELEASE_BASE_URL}/{filename}"
        eprint(f"Descargando {filename}...")
        downloaded_path = partial
        try:
            with urlopen(url) as response, partial.open("wb") as output:
                total = int(response.headers.get("Content-Length", 0))
                copied = 0
                while True:
                    chunk = response.read(8 * 1024 * 1024)
                    if not chunk:
                        break
                    output.write(chunk)
                    copied += len(chunk)
                    if total:
                        eprint(f"  {copied / total:6.1%}", end="\r")
            if total:
                eprint(" " * 20, end="\r")
        except HTTPError as exc:
            partial.unlink(missing_ok=True)
            if exc.code not in {401, 403, 404} or not shutil.which("gh"):
                raise RuntimeError(
                    "No se pudo descargar el artefacto. Si el repositorio es privado, "
                    "instala GitHub CLI y ejecuta 'gh auth login'."
                ) from exc
            eprint("El repositorio requiere autenticacion; usando GitHub CLI...")
            try:
                subprocess.run(
                    [
                        "gh", "release", "download", RELEASE_TAG,
                        "--repo", "Maxdesigna7x/Vydra",
                        "--pattern", filename,
                        "--dir", str(BANKS_DIR),
                        "--clobber",
                    ],
                    check=True,
                )
            except subprocess.CalledProcessError as download_error:
                raise RuntimeError("GitHub CLI no pudo descargar el artefacto") from download_error
            downloaded_path = destination
        actual_hash = sha256_file(downloaded_path)
        if actual_hash != expected_hash:
            downloaded_path.unlink(missing_ok=True)
            raise RuntimeError(f"Checksum invalido para {filename}")
        if downloaded_path == partial:
            partial.replace(destination)
        eprint(f"Listo: {destination}")
    return 0


def command_gui(args):
    from local_gui import serve
    return serve(port=args.port, open_browser=not args.no_browser, state_dir=args.state_dir)


def build_parser(language='en') -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="vydra",
        description="Clasificador jerarquico local de proteinas Vydra.",
        epilog="Ayuda de inferencia: vydra predict --help. Cada subcomando admite --help.",
    )
    parser.add_argument("--version", action="version", version="Vydra CLI 0.4.0", help="mostrar la versión del CLI")
    subparsers = parser.add_subparsers(dest="command", required=True)

    predict = subparsers.add_parser("predict", help="clasificar secuencias o embeddings",
        description="Clasifica proteínas con ProstT5, MLP y FAISS. Elija una entrada. Con --output genera resultados, informe y guía TXT.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog="Ejemplo:\n  vydra predict --fasta proteinas.faa --format csv --output resultados/predicciones.csv\n\nLa exportación adicional del informe se comprime por defecto con gzip.")
    source = predict.add_mutually_exclusive_group(required=True)
    source.add_argument("--seq", help="secuencia de aminoacidos o texto FASTA")
    source.add_argument("--fasta", type=Path, help="archivo FASTA/TXT")
    source.add_argument("--embedding", type=Path, help="archivo de embeddings .pt o .npy")
    source.add_argument("--stdin", action="store_true", help="leer secuencia/FASTA desde stdin")
    predict.add_argument("--format", choices=("table", "json", "jsonl", "csv"), default="table",
                         help="formato de resultados: tabla legible, JSON, JSON por línea o CSV (predeterminado: table)")
    predict.add_argument("-o", "--output", help="archivo de resultados; sin esta opción imprime en terminal y no genera informe")
    predict.add_argument("--report", action=argparse.BooleanOptionalAction, default=True,
                         help="generar informe junto al archivo --output (por defecto; --no-report lo desactiva)")
    predict.add_argument('--sequence-export', choices=('gzip', 'csv', 'none'), default='gzip',
                         help='Exportación adicional del informe: gzip (default), CSV o ninguna')
    from model_profiles import PROFILES
    predict.add_argument("--model", choices=tuple(PROFILES), default="prostt5",
                         help="embedding model profile (default: ProstT5)")
    predict.add_argument("--m4-classifier", "--classifier", dest="classifier", choices=("mmseqs2", "both", "mlp", "faiss"), default=None,
                         help="M4 method (default: MMseqs2 for sequences, MLP for precomputed embeddings)")
    predict.add_argument("--device", choices=("auto", "cpu", "cuda"), default="auto", help="dispositivo para ProstT5, MLP y FAISS; auto usa GPU compatible o CPU")
    predict.add_argument("--offline", action="store_true", help="prohibir descargas y usar solo archivos locales")
    predict.add_argument("--batch-size", type=int, help="batch fijo inicial; por defecto se calcula automaticamente")
    predict.add_argument("--max-batch-size", type=int, help="limite superior del batch automatico (GPU: 256, CPU: 32)")
    predict.add_argument("--memory-fraction", type=float, help="fraccion maxima de memoria total utilizable (GPU: 0.85, CPU: 0.75)")
    predict.add_argument("--reserve-memory-gb", type=float, help="reserva de memoria en GiB; si se omite, el motor la calcula")
    predict.add_argument("--length-bin", type=int, help="ancho en aa de los buckets de longitud (por defecto: 128)")
    predict.add_argument("--estimate-only", action="store_true", help="Print disk-space estimate as JSON without loading models or running inference")
    predict.add_argument("--checkpoint", action=argparse.BooleanOptionalAction, default=True,
                         help="Save chunks per completed batch and predictions after each protein when --output is used; --no-checkpoint disables it")
    predict.add_argument("--checkpoint-dir", type=Path, help="Checkpoint directory (default: OUTPUT.checkpoint)")
    predict.add_argument("--resume", action="store_true", help="Verify and reuse an existing checkpoint; repeat the original command with this option")
    predict.set_defaults(func=command_predict)

    gui = subparsers.add_parser("gui", help="open the local graphical interface")
    gui.add_argument("--port", type=int, default=0, help="local port; 0 chooses a free port")
    gui.add_argument("--no-browser", action="store_true", help="print the URL without opening a browser")
    gui.add_argument("--state-dir", type=Path, help="directory for local run history")
    gui.set_defaults(func=command_gui)

    from mcp_server import command_mcp, configure_parser
    mcp = configure_parser(subparsers.add_parser("mcp", help="serve the local queue over MCP stdio"))
    mcp.set_defaults(func=command_mcp)

    doctor = subparsers.add_parser("doctor", help="comprobar dependencias, pesos y artefactos")
    doctor.set_defaults(func=command_doctor)

    download = subparsers.add_parser("download-model", help="guardar ProstT5 dentro del paquete")
    download.add_argument("--directory", help="directorio de destino (por defecto models/prostt5)")
    download.set_defaults(func=command_download_model)

    artifacts = subparsers.add_parser(
        "download-artifacts",
        help="descargar los bancos de prototipos publicados en GitHub Releases",
    )
    artifacts.add_argument("--force", action="store_true", help="reemplazar archivos existentes")
    artifacts.set_defaults(func=command_download_artifacts)
    return localize_parser(parser, language)


def main(argv: list[str] | None = None) -> int:
    parser = build_parser(language_from_argv(argv))
    args = parser.parse_args(argv)
    try:
        return int(args.func(args))
    except (OSError, ValueError, RuntimeError, ImportError, subprocess.SubprocessError) as exc:
        eprint(f"Error: {exc}")
        return 2
    except KeyboardInterrupt:
        eprint("Interrumpido por el usuario")
        return 130


if __name__ == "__main__":
    raise SystemExit(main())
