#[cfg(target_os = "linux")]
use gtk::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{State, WebviewWindow};
use tiny_http::{Header, Response, Server, StatusCode};
use vydra_engine::cascade::VydraCascadeEngine;
use vydra_engine::device::{query_cuda_vram, DeviceMode};
use vydra_engine::encoder::{EmbedProgress, EncoderKind, OnnxEncoder};
use vydra_engine::fasta::{parse_fasta_file, SequenceRecord};
use vydra_engine::installer::{
    active_storage_dir, catalog_status, save_settings, start_install, InstallManager, VydraSettings,
};
use vydra_engine::report_html::{write_interactive_report, ReportMetadata};

const FASTA_EXTS: [&str; 6] = ["faa", "fasta", "fa", "fas", "fna", "ffn"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopRun {
    pub id: String,
    pub filename: String,
    pub input_path: String,
    pub output_dir: String,
    pub report_path: Option<String>,
    #[serde(default)]
    pub report_url: Option<String>,
    pub model: String,
    pub device: String,
    pub status: String,
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub progress: f32,
    #[serde(default)]
    pub done_sequences: usize,
    #[serde(default)]
    pub seqs_per_sec: Option<f64>,
    #[serde(default)]
    pub queue_position: Option<usize>,
    pub sequences: usize,
    pub elapsed_seconds: Option<f64>,
    pub error: Option<String>,
    pub created_at: u64,
    #[serde(default)]
    pub started_at: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct CreateRunInput {
    pub fasta: Option<String>,
    pub input_path: Option<String>,
    pub filename: Option<String>,
    pub output_dir: Option<String>,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_device")]
    pub device: String,
}

#[derive(Debug, Deserialize)]
pub struct InstallInput {
    pub storage_dir: String,
    pub profiles: Vec<String>,
}

fn default_model() -> String {
    "esm2-150m".to_string()
}
fn default_device() -> String {
    "auto".to_string()
}

pub struct DesktopQueue {
    pub runs_root: PathBuf,
    pub runs: Mutex<Vec<DesktopRun>>,
    pub queue: Mutex<VecDeque<String>>,
    pub wake: Condvar,
    pub installer: Arc<InstallManager>,
    pub report_port: u16,
    pub external_reports: Mutex<HashMap<String, PathBuf>>,
}

impl DesktopQueue {
    pub fn open() -> Arc<Self> {
        let runs_root = active_storage_dir().join("desktop-runs");
        let _ = fs::create_dir_all(&runs_root);
        let mut existing = Vec::new();
        if let Ok(entries) = fs::read_dir(&runs_root) {
            for entry in entries.flatten() {
                let meta_path = entry.path().join("run.json");
                if let Ok(raw) = fs::read_to_string(&meta_path) {
                    if let Ok(mut rec) = serde_json::from_str::<DesktopRun>(&raw) {
                        if rec.status == "running" || rec.status == "queued" {
                            rec.status = "interrupted".to_string();
                            rec.stage = "Interrupted".to_string();
                            save_run_meta(&runs_root, &rec);
                        }
                        existing.push(rec);
                    }
                }
            }
        }
        existing.sort_by(|a, b| b.created_at.cmp(&a.created_at));

        let server = Server::http("127.0.0.1:0").expect("Failed to bind local report server");
        let report_port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);

        let arc = Arc::new(Self {
            runs_root,
            runs: Mutex::new(existing),
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            installer: Arc::new(InstallManager::default()),
            report_port,
            external_reports: Mutex::new(HashMap::new()),
        });

        let srv_state = arc.clone();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let url = req.url().split('?').next().unwrap_or("/");
                if let Some(rest) = url.strip_prefix("/reports/") {
                    let parts: Vec<&str> = rest.split('/').collect();
                    if parts.len() == 2
                        && matches!(parts[1], "informe.html" | "predicciones.jsonl" | "tiempos.csv")
                    {
                        let dir_opt = {
                            let runs = srv_state.runs.lock().unwrap();
                            runs.iter()
                                .find(|r| r.id == parts[0])
                                .map(|r| PathBuf::from(&r.output_dir))
                        };
                        if let Some(dir) = dir_opt {
                            if let Ok(bytes) = fs::read(dir.join(parts[1])) {
                                let ct = match parts[1] {
                                    "informe.html" => "text/html; charset=utf-8",
                                    "predicciones.jsonl" => "application/x-ndjson; charset=utf-8",
                                    _ => "text/csv; charset=utf-8",
                                };
                                let resp = Response::from_data(bytes)
                                    .with_header(Header::from_bytes("Content-Type", ct).unwrap());
                                let _ = req.respond(resp);
                                continue;
                            }
                        }
                    }
                } else if let Some(tok) = url.strip_prefix("/external/") {
                    let path_opt = srv_state.external_reports.lock().unwrap().get(tok).cloned();
                    if let Some(p) = path_opt {
                        if let Ok(bytes) = fs::read(&p) {
                            let resp = Response::from_data(bytes).with_header(
                                Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap(),
                            );
                            let _ = req.respond(resp);
                            continue;
                        }
                    }
                }
                let _ = req.respond(Response::from_string("Not found").with_status_code(StatusCode(404)));
            }
        });

        arc
    }

    pub fn ordered_runs(&self) -> Vec<DesktopRun> {
        let queue_ids: Vec<String> = self.queue.lock().unwrap().iter().cloned().collect();
        let runs = self.runs.lock().unwrap().clone();
        let mut running = Vec::new();
        let mut queued = Vec::new();
        let mut rest = Vec::new();
        for mut r in runs {
            if r.status == "completed" {
                r.report_url = Some(format!(
                    "http://127.0.0.1:{}/reports/{}/informe.html",
                    self.report_port, r.id
                ));
            }
            if r.status == "running" {
                r.queue_position = None;
                running.push(r);
            } else if r.status == "queued" {
                r.queue_position = queue_ids.iter().position(|id| id == &r.id).map(|i| i + 1);
                queued.push(r);
            } else {
                r.queue_position = None;
                rest.push(r);
            }
        }
        queued.sort_by_key(|r| r.queue_position.unwrap_or(usize::MAX));
        rest.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        running.extend(queued);
        running.extend(rest);
        running
    }

    fn set_stage(&self, run_id: &str, stage: &str, progress: f32, seqs: Option<usize>) {
        let mut runs = self.runs.lock().unwrap();
        if let Some(r) = runs.iter_mut().find(|r| r.id == run_id) {
            r.stage = stage.to_string();
            r.progress = progress;
            if let Some(n) = seqs {
                r.sequences = n;
            }
        }
    }

    fn set_embed_progress(&self, run_id: &str, p: EmbedProgress) {
        let mut runs = self.runs.lock().unwrap();
        if let Some(r) = runs.iter_mut().find(|r| r.id == run_id) {
            r.stage = "Encoding sequences".to_string();
            r.done_sequences = p.done_seqs;
            r.sequences = p.total_seqs;
            r.progress = p.progress;
            r.seqs_per_sec = if p.seqs_per_sec > 0.0 {
                Some((p.seqs_per_sec * 10.0).round() / 10.0)
            } else {
                None
            };
        }
    }

    pub fn execute_one(&self, run_id: &str) {
        let rec_opt = {
            let mut runs = self.runs.lock().unwrap();
            if let Some(r) = runs.iter_mut().find(|r| r.id == run_id) {
                if r.status != "queued" {
                    return;
                }
                r.status = "running".to_string();
                r.stage = "Loading model…".to_string();
                r.progress = 0.0;
                r.done_sequences = 0;
                r.seqs_per_sec = None;
                r.started_at = Some(now_epoch());
                save_run_meta(&self.runs_root, r);
                Some(r.clone())
            } else {
                None
            }
        };
        let Some(rec) = rec_opt else { return };

        let t0 = Instant::now();
        let outcome = run_real_job_with_progress(
            Path::new(&rec.input_path),
            Path::new(&rec.output_dir),
            &rec.model,
            &rec.device,
            |stage, prog, seqs| self.set_stage(run_id, stage, prog, seqs),
            |ep| self.set_embed_progress(run_id, ep),
        );

        let mut runs = self.runs.lock().unwrap();
        if let Some(r) = runs.iter_mut().find(|r| r.id == run_id) {
            match outcome {
                Ok((html_path, secs, count)) => {
                    r.status = "completed".to_string();
                    r.stage = "Completed".to_string();
                    r.progress = 1.0;
                    r.sequences = count;
                    r.elapsed_seconds = Some(secs);
                    r.report_path = Some(html_path.to_string_lossy().into_owned());
                    r.error = None;
                }
                Err(err) => {
                    r.status = "failed".to_string();
                    r.stage = "Failed".to_string();
                    r.progress = 0.0;
                    r.elapsed_seconds = Some(t0.elapsed().as_secs_f64());
                    r.error = Some(err);
                }
            }
            save_run_meta(&self.runs_root, r);
        }
    }
}

fn save_run_meta(runs_root: &Path, rec: &DesktopRun) {
    let dir = runs_root.join(&rec.id);
    let _ = fs::create_dir_all(&dir);
    if let Ok(raw) = serde_json::to_string_pretty(rec) {
        let _ = fs::write(dir.join("run.json"), raw);
    }
}

static RUN_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_run_id(ts: u64) -> String {
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("run_{}_{}", ts, seq)
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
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
    candidates.push(active_storage_dir().join("onnx").join(profile));
    candidates.push(PathBuf::from("../Vydra/models/onnx").join(profile));
    candidates.push(PathBuf::from("models/onnx").join(profile));

    find_first_existing(&candidates).ok_or_else(|| {
        format!(
            "ONNX model profile '{}' is not installed. Open Models & Setup to download it.",
            profile
        )
    })
}

pub fn resolve_artifacts_dir() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::var("VYDRA_ARTIFACTS_DIR") {
        candidates.push(PathBuf::from(dir));
    }
    candidates.push(active_storage_dir().join("artifacts"));
    candidates.push(PathBuf::from("../Vydra/vydra_core/artifacts"));
    candidates.push(PathBuf::from("artifacts"));

    for c in &candidates {
        if c.join("vydra_metadata.sqlite").is_file() {
            return Ok(c.clone());
        }
    }
    Err("vydra_metadata.sqlite not found. Open Models & Setup to install core data.".to_string())
}

pub fn resolve_m4_reference_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::var("VYDRA_M4_REFERENCE_DIR") {
        candidates.push(PathBuf::from(dir));
    }
    candidates.push(active_storage_dir().join("m4_reference"));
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

pub fn run_real_job_with_progress<F, P>(
    input: &Path,
    output_dir: &Path,
    model: &str,
    device: &str,
    mut on_stage: F,
    mut on_embed: P,
) -> Result<(PathBuf, f64, usize), String>
where
    F: FnMut(&str, f32, Option<usize>),
    P: FnMut(EmbedProgress),
{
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
    on_stage("Loading ONNX engine…", 0.0, Some(records.len()));

    let mut engine = VydraCascadeEngine::open_with_options(
        &onnx_dir,
        &artifacts_dir,
        m4_dir.as_deref(),
        dev_mode,
    )?;

    let embeddings = {
        let mut enc = OnnxEncoder::open(&engine.env, &onnx_dir.join("encoder"), kind, engine.device)?;
        enc.embed_records_with_progress(&records, None, Some(&mut on_embed))?
    };

    on_stage("Classifying & building report…", 1.0, Some(records.len()));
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
    let started_at = now_epoch().to_string();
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
pub fn list_runs(state: State<Arc<DesktopQueue>>) -> Vec<DesktopRun> {
    state.ordered_runs()
}

#[tauri::command]
pub fn create_run(
    state: State<Arc<DesktopQueue>>,
    req: CreateRunInput,
) -> Result<DesktopRun, String> {
    let ts = now_epoch();
    let id = next_run_id(ts);
    let run_meta_dir = state.runs_root.join(&id);
    fs::create_dir_all(&run_meta_dir).map_err(|e| e.to_string())?;

    let (input_path, filename) = if let Some(ref p) = req.input_path {
        let pb = PathBuf::from(p);
        if !pb.exists() {
            return Err(format!("Selected input does not exist: {}", p));
        }
        let name = req
            .filename
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| pb.file_name().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "input.fasta".to_string());
        (p.clone(), name)
    } else if let Some(ref fasta_text) = req.fasta {
        if fasta_text.trim().is_empty() {
            return Err("FASTA input is empty.".to_string());
        }
        let saved = run_meta_dir.join("input.fasta");
        fs::write(&saved, fasta_text).map_err(|e| e.to_string())?;
        let name = req
            .filename
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "pasted.fasta".to_string());
        (saved.to_string_lossy().into_owned(), name)
    } else {
        return Err("Provide a FASTA file, folder, or pasted sequences.".to_string());
    };

    let output_dir = req
        .output_dir
        .filter(|s| !s.trim().is_empty())
        .map(|base| PathBuf::from(base).join(&id))
        .unwrap_or_else(|| run_meta_dir.clone());

    let rec = DesktopRun {
        id: id.clone(),
        filename,
        input_path,
        output_dir: output_dir.to_string_lossy().into_owned(),
        report_path: None,
        report_url: None,
        model: req.model,
        device: req.device,
        status: "queued".to_string(),
        stage: "Queued".to_string(),
        progress: 0.0,
        done_sequences: 0,
        seqs_per_sec: None,
        queue_position: None,
        sequences: 0,
        elapsed_seconds: None,
        error: None,
        created_at: ts,
        started_at: None,
    };
    save_run_meta(&state.runs_root, &rec);
    state.runs.lock().unwrap().insert(0, rec.clone());
    state.queue.lock().unwrap().push_back(id);
    state.wake.notify_one();
    Ok(rec)
}

#[tauri::command]
pub fn cancel_run(state: State<Arc<DesktopQueue>>, id: String) -> Result<(), String> {
    let mut q = state.queue.lock().unwrap();
    let mut runs = state.runs.lock().unwrap();
    if let Some(r) = runs.iter_mut().find(|r| r.id == id) {
        if r.status == "queued" {
            q.retain(|qid| qid != &id);
            r.status = "cancelled".to_string();
            r.stage = "Cancelled".to_string();
            save_run_meta(&state.runs_root, r);
            Ok(())
        } else {
            Err("Only queued runs can be cancelled".to_string())
        }
    } else {
        Err("Run not found".to_string())
    }
}

#[tauri::command]
pub fn delete_run(state: State<Arc<DesktopQueue>>, id: String) -> Result<(), String> {
    if id.is_empty() || id.contains('/') || id.contains("..") {
        return Err("Invalid run id".to_string());
    }
    let mut runs = state.runs.lock().unwrap();
    if let Some(pos) = runs.iter().position(|r| r.id == id) {
        if runs[pos].status == "running" || runs[pos].status == "queued" {
            return Err("Cannot delete an active run".to_string());
        }
        runs.remove(pos);
        let _ = fs::remove_dir_all(state.runs_root.join(&id));
        Ok(())
    } else {
        Err("Run not found".to_string())
    }
}

#[tauri::command]
pub fn setup_status(state: State<Arc<DesktopQueue>>) -> Value {
    let prog = state.installer.progress.lock().unwrap().clone();
    catalog_status(&active_storage_dir(), &prog)
}

#[tauri::command]
pub fn set_storage_dir(state: State<Arc<DesktopQueue>>, storage_dir: String) -> Result<Value, String> {
    save_settings(&VydraSettings { storage_dir })?;
    let prog = state.installer.progress.lock().unwrap().clone();
    Ok(catalog_status(&active_storage_dir(), &prog))
}

#[tauri::command]
pub fn start_model_install(
    state: State<Arc<DesktopQueue>>,
    req: InstallInput,
) -> Result<(), String> {
    start_install(
        state.installer.clone(),
        PathBuf::from(req.storage_dir),
        req.profiles,
    )
}

fn open_with_system(target: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.env_remove("LD_LIBRARY_PATH")
            .env_remove("WEBKIT_DISABLE_DMABUF_RENDERER")
            .arg(target);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(target);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", target]);
        c
    };
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open {}: {}", target, e))
}

#[tauri::command]
pub fn open_scientific_report(path: String) -> Result<(), String> {
    if !Path::new(&path).is_file() {
        return Err(format!("Report file not found: {}", path));
    }
    open_with_system(&path)
}

#[tauri::command]
pub fn open_folder(path: String) -> Result<(), String> {
    if !Path::new(&path).is_dir() {
        return Err(format!("Folder not found: {}", path));
    }
    open_with_system(&path)
}

#[tauri::command]
pub fn pick_fasta_file(window: WebviewWindow) -> Result<Option<String>, String> {
    #[cfg(target_os = "linux")]
    {
        let parent = window.gtk_window().map_err(|e| e.to_string())?;
        let dialog = gtk::FileChooserNative::new(
            Some("Select protein FASTA file"),
            Some(&parent),
            gtk::FileChooserAction::Open,
            Some("Select"),
            Some("Cancel"),
        );
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Protein FASTA (*.faa, *.fasta, *.fa, *.fas)"));
        for pat in ["*.faa", "*.fasta", "*.fa", "*.fas", "*.fna", "*.txt"] {
            filter.add_pattern(pat);
        }
        dialog.add_filter(filter);
        let all = gtk::FileFilter::new();
        all.set_name(Some("All files"));
        all.add_pattern("*");
        dialog.add_filter(all);
        let out = if dialog.run() == gtk::ResponseType::Accept {
            dialog.filename().map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        };
        dialog.destroy();
        Ok(out)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        Ok(rfd::FileDialog::new()
            .set_title("Select protein FASTA file")
            .add_filter("Protein FASTA", &["faa", "fasta", "fa", "fas", "fna", "txt"])
            .pick_file()
            .map(|p| p.to_string_lossy().into_owned()))
    }
}

#[tauri::command]
pub fn pick_fasta_folder(window: WebviewWindow) -> Result<Option<String>, String> {
    #[cfg(target_os = "linux")]
    {
        let parent = window.gtk_window().map_err(|e| e.to_string())?;
        let dialog = gtk::FileChooserNative::new(
            Some("Select folder containing FASTA files"),
            Some(&parent),
            gtk::FileChooserAction::SelectFolder,
            Some("Select"),
            Some("Cancel"),
        );
        let out = if dialog.run() == gtk::ResponseType::Accept {
            dialog.filename().map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        };
        dialog.destroy();
        Ok(out)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        Ok(rfd::FileDialog::new()
            .set_title("Select folder containing FASTA files")
            .pick_folder()
            .map(|p| p.to_string_lossy().into_owned()))
    }
}

#[tauri::command]
pub fn pick_output_folder(window: WebviewWindow) -> Result<Option<String>, String> {
    #[cfg(target_os = "linux")]
    {
        let parent = window.gtk_window().map_err(|e| e.to_string())?;
        let dialog = gtk::FileChooserNative::new(
            Some("Select folder"),
            Some(&parent),
            gtk::FileChooserAction::SelectFolder,
            Some("Select"),
            Some("Cancel"),
        );
        let out = if dialog.run() == gtk::ResponseType::Accept {
            dialog.filename().map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        };
        dialog.destroy();
        Ok(out)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        Ok(rfd::FileDialog::new()
            .set_title("Select folder")
            .pick_folder()
            .map(|p| p.to_string_lossy().into_owned()))
    }
}

#[tauri::command]
pub fn pick_and_open_report(
    window: WebviewWindow,
    state: State<Arc<DesktopQueue>>,
) -> Result<Option<Value>, String> {
    #[cfg(target_os = "linux")]
    let chosen = {
        let parent = window.gtk_window().map_err(|e| e.to_string())?;
        let dialog = gtk::FileChooserNative::new(
            Some("Open Vydra interactive report (informe.html)"),
            Some(&parent),
            gtk::FileChooserAction::Open,
            Some("Open"),
            Some("Cancel"),
        );
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("HTML report (*.html)"));
        filter.add_pattern("*.html");
        dialog.add_filter(filter);
        let c = if dialog.run() == gtk::ResponseType::Accept {
            dialog.filename()
        } else {
            None
        };
        dialog.destroy();
        c
    };
    #[cfg(not(target_os = "linux"))]
    let chosen = {
        let _ = window;
        rfd::FileDialog::new()
            .set_title("Open Vydra interactive report (informe.html)")
            .add_filter("HTML report", &["html"])
            .pick_file()
    };
    if let Some(path) = chosen {
        let tok = next_run_id(now_epoch());
        let title = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "informe.html".to_string());
        let path_str = path.to_string_lossy().into_owned();
        state.external_reports.lock().unwrap().insert(tok.clone(), path);
        let url = format!("http://127.0.0.1:{}/external/{}", state.report_port, tok);
        return Ok(Some(json!({ "title": title, "url": url, "path": path_str })));
    }
    Ok(None)
}

fn cached_cuda_vram() -> Option<vydra_engine::device::MemoryInfo> {
    static CACHE: OnceLock<Mutex<(Instant, Option<vydra_engine::device::MemoryInfo>)>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| {
        Mutex::new((
            Instant::now() - Duration::from_secs(60),
            None,
        ))
    });
    let mut guard = lock.lock().unwrap();
    if guard.0.elapsed() >= Duration::from_secs(10) {
        guard.1 = query_cuda_vram(0);
        guard.0 = Instant::now();
    }
    guard.1
}

#[tauri::command]
pub async fn engine_status() -> Value {
    tauri::async_runtime::spawn_blocking(|| {
        let gpu = cached_cuda_vram();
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
    })
    .await
    .unwrap_or_else(|_| json!({"error": "engine_status task failed"}))
}
