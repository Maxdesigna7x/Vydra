use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use vydra_engine::cascade::VydraCascadeEngine;
use vydra_engine::device::{query_cuda_vram, DeviceMode};
use vydra_engine::encoder::{EncoderKind, OnnxEncoder};
use vydra_engine::fasta::{parse_fasta_file, SequenceRecord};
use vydra_engine::report_html::{write_interactive_report, ReportMetadata};

const FASTA_EXTS: [&str; 6] = ["faa", "fasta", "fa", "fas", "fna", "ffn"];

fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".to_string()))
}

fn find_first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.exists()).cloned()
}

pub fn resolve_onnx_dir(model: &str) -> Result<PathBuf, String> {
    let profile = if model.is_empty() || model == "demo" {
        "esm2-150m"
    } else {
        model
    };
    let mut candidates = Vec::new();
    if let Ok(root) = std::env::var("VYDRA_ONNX_ROOT") {
        candidates.push(PathBuf::from(root).join(profile));
    }
    let home = home_dir();
    candidates.push(home.join(".local/share/vydra/onnx").join(profile));
    candidates.push(PathBuf::from("../Vydra/models/onnx").join(profile));
    candidates.push(PathBuf::from("models/onnx").join(profile));

    find_first_existing(&candidates).ok_or_else(|| {
        format!(
            "ONNX model profile '{}' not found. Export or install it under ~/.local/share/vydra/onnx/{}",
            profile, profile
        )
    })
}

pub fn resolve_artifacts_dir() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::var("VYDRA_ARTIFACTS_DIR") {
        candidates.push(PathBuf::from(dir));
    }
    let home = home_dir();
    candidates.push(home.join(".local/share/vydra/artifacts"));
    candidates.push(PathBuf::from("../Vydra/vydra_core/artifacts"));
    candidates.push(PathBuf::from("artifacts"));

    for c in &candidates {
        if c.join("vydra_metadata.sqlite").is_file() {
            return Ok(c.clone());
        }
    }
    Err("vydra_metadata.sqlite not found in VYDRA_ARTIFACTS_DIR or ~/.local/share/vydra/artifacts".to_string())
}

pub fn resolve_m4_reference_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::var("VYDRA_M4_REFERENCE_DIR") {
        candidates.push(PathBuf::from(dir));
    }
    let home = home_dir();
    candidates.push(home.join(".local/share/vydra/m4_reference"));
    candidates.push(PathBuf::from("../Vydra/vydra_core/m4_reference"));
    candidates.push(PathBuf::from("m4_reference"));
    candidates
        .into_iter()
        .find(|p| p.join("m4-reference.zip").is_file() && p.join("manifest.json").is_file())
}

fn collect_fasta_files(input: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if input.is_file() {
        out.push(input.to_path_buf());
        return Ok(());
    }
    if input.is_dir() {
        let mut entries: Vec<PathBuf> = fs::read_dir(input)
            .map_err(|e| format!("Cannot read {:?}: {}", input, e))?
            .filter_map(|e| e.ok().map(|x| x.path()))
            .collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                collect_fasta_files(&p, out)?;
            } else if let Some(ext) = p.extension().and_then(|s| s.to_str()) {
                if FASTA_EXTS.contains(&ext.to_ascii_lowercase().as_str()) {
                    out.push(p);
                }
            }
        }
    }
    Ok(())
}

fn parse_kind(model: &str) -> EncoderKind {
    match model {
        "esm2-8m" => EncoderKind::Esm2_8M,
        "esm2-35m" => EncoderKind::Esm2_35M,
        "prostt5" => EncoderKind::ProstT5,
        _ => EncoderKind::Esm2_150M,
    }
}

pub fn run_real_job(
    input: &Path,
    output_dir: &Path,
    model: &str,
    device: &str,
) -> Result<(PathBuf, f64, usize), String> {
    let t0 = Instant::now();
    let kind = parse_kind(model);
    let onnx_dir = resolve_onnx_dir(model)?;
    let artifacts_dir = resolve_artifacts_dir()?;
    let m4_dir = resolve_m4_reference_dir();
    let dev_mode = DeviceMode::parse(device).unwrap_or(DeviceMode::Auto);

    let mut files = Vec::new();
    collect_fasta_files(input, &mut files)?;
    if files.is_empty() {
        return Err(format!("No FASTA files found in {:?}", input));
    }

    let mut records: Vec<SequenceRecord> = Vec::new();
    for f in &files {
        records.extend(parse_fasta_file(f, kind.max_len())?);
    }
    if records.is_empty() {
        return Err("No valid protein sequences found in input.".to_string());
    }

    let mut engine = VydraCascadeEngine::open_with_options(
        &onnx_dir,
        &artifacts_dir,
        m4_dir.as_deref(),
        dev_mode,
    )?;

    let embeddings = {
        let mut enc = OnnxEncoder::open(&engine.env, &onnx_dir.join("encoder"), kind, engine.device)?;
        enc.embed_records(&records, None)?
    };

    let seq_ids: Vec<String> = records.iter().map(|r| r.seq_id.clone()).collect();
    let seqs: Vec<String> = records.iter().map(|r| r.sequence.clone()).collect();
    let preds = engine.classify_batch_with_sequences(&seq_ids, &embeddings, Some(&seqs))?;

    fs::create_dir_all(output_dir).map_err(|e| format!("Cannot create {:?}: {}", output_dir, e))?;
    let out_jsonl = output_dir.join("predicciones.jsonl");
    let mut writer = BufWriter::new(File::create(&out_jsonl).map_err(|e| e.to_string())?);
    for pred in &preds {
        let line = serde_json::to_string(pred).map_err(|e| e.to_string())?;
        writeln!(writer, "{}", line).map_err(|e| e.to_string())?;
    }
    writer.flush().map_err(|e| e.to_string())?;

    let inf_secs = t0.elapsed().as_secs_f64();
    let run_name = input
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "vydra-run".to_string());
    let started_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string();
    let html_path = write_interactive_report(
        &preds,
        &records,
        output_dir,
        &ReportMetadata {
            run_name: run_name.clone(),
            model_profile: model.to_string(),
            device: format!("{:?}", engine.device),
            source_file: run_name,
            inference_seconds: inf_secs,
            started_at,
        },
    )?;

    Ok((html_path, t0.elapsed().as_secs_f64(), preds.len()))
}

#[tauri::command]
pub fn open_scientific_report(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if !p.is_file() {
        return Err(format!("Report file not found: {}", path));
    }
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(&path);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(&path);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", &path]);
        c
    };
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open report in browser: {}", e))
}

#[tauri::command]
pub fn engine_status() -> Value {
    let gpu = query_cuda_vram(0);
    let profiles: Vec<Value> = ["esm2-150m", "esm2-35m", "esm2-8m", "prostt5"]
        .iter()
        .map(|&id| {
            let dir = resolve_onnx_dir(id).ok();
            let installed = dir
                .as_ref()
                .map(|d| d.join("encoder/model.onnx").is_file() && d.join("label_classes.json").is_file())
                .unwrap_or(false);
            json!({
                "id": id,
                "installed": installed,
                "path": dir.map(|d| d.to_string_lossy().into_owned()),
            })
        })
        .collect();

    json!({
        "engine": "vydra-engine (Rust + ONNX Runtime + MMseqs2)",
        "default_model": "esm2-150m",
        "cuda_available": gpu.is_some(),
        "gpu_free_mib": gpu.map(|m| m.free_bytes / (1024 * 1024)),
        "gpu_total_mib": gpu.map(|m| m.total_bytes / (1024 * 1024)),
        "metadata_sqlite": resolve_artifacts_dir().ok().map(|p| p.join("vydra_metadata.sqlite").to_string_lossy().into_owned()),
        "m4_mmseqs_reference": resolve_m4_reference_dir().map(|p| p.to_string_lossy().into_owned()),
        "profiles": profiles,
    })
}
