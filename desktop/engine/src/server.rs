use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Response, Server, StatusCode};
use vydra_engine::cascade::VydraCascadeEngine;
use vydra_engine::device::{query_cuda_vram, DeviceMode};
use vydra_engine::encoder::{EmbedProgress, EncoderKind, OnnxEncoder};
use vydra_engine::fasta::parse_fasta_file;
use vydra_engine::installer::{
    active_storage_dir, catalog_status, save_settings, start_install, InstallManager, VydraSettings,
};
use vydra_engine::report_html::{write_interactive_report, ReportMetadata};

const WEB_UI_HTML: &str = include_str!("../assets/vydra_ui.html");

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RunRecord {
    id: String,
    filename: String,
    model: String,
    device: String,
    status: String,
    #[serde(default)]
    stage: String,
    #[serde(default)]
    progress: f32,
    #[serde(default)]
    done_sequences: usize,
    #[serde(default)]
    seqs_per_sec: Option<f64>,
    #[serde(default)]
    queue_position: Option<usize>,
    sequences: usize,
    elapsed_seconds: Option<f64>,
    error: Option<String>,
    created_at: u64,
    #[serde(default)]
    started_at: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct CreateRunRequest {
    fasta: String,
    #[serde(default = "default_filename")]
    filename: String,
    #[serde(default = "default_model")]
    model: String,
    #[serde(default = "default_device")]
    device: String,
}

#[derive(Debug, Deserialize)]
struct InstallRequest {
    storage_dir: String,
    profiles: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct StorageRequest {
    storage_dir: String,
}

fn default_filename() -> String {
    "input.fasta".to_string()
}
fn default_model() -> String {
    "esm2-150m".to_string()
}
fn default_device() -> String {
    "auto".to_string()
}

struct ServerState {
    data_dir: PathBuf,
    onnx_root_override: Option<PathBuf>,
    artifacts_dir_override: Option<PathBuf>,
    runs: Mutex<Vec<RunRecord>>,
    queue: Mutex<VecDeque<String>>,
    wake: Condvar,
    installer: Arc<InstallManager>,
}

impl ServerState {
    fn storage_dir(&self) -> PathBuf {
        active_storage_dir()
    }
    fn onnx_root(&self) -> PathBuf {
        self.onnx_root_override
            .clone()
            .unwrap_or_else(|| self.storage_dir().join("onnx"))
    }
    fn artifacts_dir(&self) -> PathBuf {
        self.artifacts_dir_override
            .clone()
            .unwrap_or_else(|| self.storage_dir().join("artifacts"))
    }
    fn m4_ref_dir(&self) -> Option<PathBuf> {
        let p = env::var("VYDRA_M4_REFERENCE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| self.storage_dir().join("m4_reference"));
        if p.join("m4-reference.zip").is_file() {
            Some(p)
        } else {
            None
        }
    }
    fn ordered_runs(&self) -> Vec<RunRecord> {
        let queue_ids: Vec<String> = self.queue.lock().unwrap().iter().cloned().collect();
        let runs = self.runs.lock().unwrap().clone();
        let mut running = Vec::new();
        let mut queued = Vec::new();
        let mut rest = Vec::new();
        for mut r in runs {
            if r.status == "running" {
                r.queue_position = None;
                running.push(r);
            } else if r.status == "queued" {
                let pos = queue_ids.iter().position(|id| id == &r.id).map(|i| i + 1);
                r.queue_position = pos;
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
}

static RUN_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_run_id(ts: u64) -> String {
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("run_{}_{}", ts, seq)
}

fn home_dir() -> PathBuf {
    PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".to_string()))
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn parse_kind(model: &str) -> EncoderKind {
    match model {
        "esm2-8m" => EncoderKind::Esm2_8M,
        "esm2-35m" => EncoderKind::Esm2_35M,
        "prostt5" => EncoderKind::ProstT5,
        _ => EncoderKind::Esm2_150M,
    }
}

fn save_run_meta(data_dir: &Path, rec: &RunRecord) {
    let dir = data_dir.join(&rec.id);
    let _ = fs::create_dir_all(&dir);
    if let Ok(raw) = serde_json::to_string_pretty(rec) {
        let _ = fs::write(dir.join("run.json"), raw);
    }
}

fn update_stage(state: &ServerState, run_id: &str, stage: &str, progress: f32, seqs: Option<usize>) {
    let mut runs = state.runs.lock().unwrap();
    if let Some(r) = runs.iter_mut().find(|r| r.id == run_id) {
        r.stage = stage.to_string();
        r.progress = progress;
        if let Some(n) = seqs {
            r.sequences = n;
        }
    }
}

fn update_embed_progress(state: &ServerState, run_id: &str, p: EmbedProgress) {
    let mut runs = state.runs.lock().unwrap();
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

fn execute_run(state: &ServerState, run_id: &str) {
    let rec_opt = {
        let mut runs = state.runs.lock().unwrap();
        if let Some(r) = runs.iter_mut().find(|r| r.id == run_id) {
            if r.status != "queued" {
                return;
            }
            r.status = "running".to_string();
            r.stage = "Loading model & metadata…".to_string();
            r.progress = 0.08;
            r.started_at = Some(now_epoch());
            save_run_meta(&state.data_dir, r);
            Some(r.clone())
        } else {
            None
        }
    };
    let Some(rec) = rec_opt else { return };

    let run_dir = state.data_dir.join(&rec.id);
    let fasta_path = run_dir.join("input.fasta");
    let t0 = Instant::now();

    let outcome: Result<(usize, f64), String> = (|| {
        let kind = parse_kind(&rec.model);
        let onnx_dir = state.onnx_root().join(&rec.model);
        if !onnx_dir.join("encoder/model.onnx").is_file() {
            return Err(format!(
                "Model profile '{}' is not installed at {:?}",
                rec.model, onnx_dir
            ));
        }
        let records = parse_fasta_file(&fasta_path, kind.max_len())?;
        if records.is_empty() {
            return Err("No valid protein sequences found in FASTA input.".to_string());
        }
        update_stage(state, run_id, "Loading ONNX engine…", 0.0, Some(records.len()));

        let dev_mode = DeviceMode::parse(&rec.device).unwrap_or(DeviceMode::Auto);
        let mut engine = VydraCascadeEngine::open_with_options(
            &onnx_dir,
            &state.artifacts_dir(),
            state.m4_ref_dir().as_deref(),
            dev_mode,
        )?;
        let embeddings = {
            let mut enc = OnnxEncoder::open(&engine.env, &onnx_dir.join("encoder"), kind, engine.device)?;
            let mut cb = |p: EmbedProgress| update_embed_progress(state, run_id, p);
            enc.embed_records_with_progress(&records, None, Some(&mut cb))?
        };
        update_stage(state, run_id, "Classifying & building report…", 1.0, Some(records.len()));
        let seq_ids: Vec<String> = records.iter().map(|r| r.seq_id.clone()).collect();
        let seqs: Vec<String> = records.iter().map(|r| r.sequence.clone()).collect();
        let preds = engine.classify_batch_with_sequences(&seq_ids, &embeddings, Some(&seqs))?;

        let jsonl_path = run_dir.join("predicciones.jsonl");
        {
            let mut w = BufWriter::new(File::create(&jsonl_path).map_err(|e| e.to_string())?);
            for p in &preds {
                writeln!(w, "{}", serde_json::to_string(p).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            }
            w.flush().map_err(|e| e.to_string())?;
        }
        let inf_secs = t0.elapsed().as_secs_f64();
        write_interactive_report(
            &preds,
            &records,
            &run_dir,
            &ReportMetadata {
                run_name: rec.filename.clone(),
                model_profile: rec.model.clone(),
                device: format!("{:?}", engine.device),
                source_file: rec.filename.clone(),
                inference_seconds: inf_secs,
                started_at: format!("{}", rec.created_at),
            },
        )?;
        Ok((preds.len(), t0.elapsed().as_secs_f64()))
    })();

    let mut runs = state.runs.lock().unwrap();
    if let Some(r) = runs.iter_mut().find(|r| r.id == run_id) {
        match outcome {
            Ok((count, secs)) => {
                r.status = "completed".to_string();
                r.stage = "Completed".to_string();
                r.progress = 1.0;
                r.sequences = count;
                r.elapsed_seconds = Some(secs);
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
        save_run_meta(&state.data_dir, r);
    }
}

fn json_response(status: u16, body: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    Response::from_data(bytes)
        .with_status_code(StatusCode(status))
        .with_header(Header::from_bytes("Content-Type", "application/json; charset=utf-8").unwrap())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut host = "0.0.0.0".to_string();
    let mut port: u16 = 8732;
    let home = home_dir();
    let mut data_dir = home.join(".local/share/vydra/server-runs");
    let mut onnx_root_override = env::var("VYDRA_ONNX_ROOT").ok().map(PathBuf::from);
    let mut artifacts_dir_override = env::var("VYDRA_ARTIFACTS_DIR").ok().map(PathBuf::from);

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--host" if i + 1 < args.len() => { host = args[i + 1].clone(); i += 2; }
            "--port" if i + 1 < args.len() => { port = args[i + 1].parse().unwrap_or(8732); i += 2; }
            "--data-dir" if i + 1 < args.len() => { data_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--onnx-root" if i + 1 < args.len() => { onnx_root_override = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--artifacts-dir" if i + 1 < args.len() => { artifacts_dir_override = Some(PathBuf::from(&args[i + 1])); i += 2; }
            _ => { i += 1; }
        }
    }

    fs::create_dir_all(&data_dir).expect("Failed to create server data dir");
    let mut existing = Vec::new();
    if let Ok(entries) = fs::read_dir(&data_dir) {
        for entry in entries.flatten() {
            let meta_path = entry.path().join("run.json");
            if let Ok(raw) = fs::read_to_string(&meta_path) {
                if let Ok(mut rec) = serde_json::from_str::<RunRecord>(&raw) {
                    if rec.status == "running" || rec.status == "queued" {
                        rec.status = "interrupted".to_string();
                        rec.stage = "Interrupted".to_string();
                        save_run_meta(&data_dir, &rec);
                    }
                    existing.push(rec);
                }
            }
        }
    }
    existing.sort_by(|a, b| b.created_at.cmp(&a.created_at));

    let state = Arc::new(ServerState {
        data_dir,
        onnx_root_override,
        artifacts_dir_override,
        runs: Mutex::new(existing),
        queue: Mutex::new(VecDeque::new()),
        wake: Condvar::new(),
        installer: Arc::new(InstallManager::default()),
    });

    let worker_state = state.clone();
    std::thread::spawn(move || loop {
        let next_id = {
            let mut q = worker_state.queue.lock().unwrap();
            while q.is_empty() {
                q = worker_state.wake.wait(q).unwrap();
            }
            q.pop_front()
        };
        if let Some(id) = next_id {
            execute_run(&worker_state, &id);
        }
    });

    let addr = format!("{}:{}", host, port);
    let server = Server::http(&addr).unwrap_or_else(|e| panic!("Failed to bind {}: {}", addr, e));
    println!("Vydra native web server listening on http://{}/", addr);

    for mut req in server.incoming_requests() {
        let url = req.url().split('?').next().unwrap_or("/").to_string();
        let method = req.method().clone();

        if method == Method::Get && url == "/" {
            let resp = Response::from_string(WEB_UI_HTML)
                .with_header(Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap());
            let _ = req.respond(resp);
            continue;
        }

        if method == Method::Get && url == "/api/status" {
            let gpu = query_cuda_vram(0);
            let onnx_root = state.onnx_root();
            let profiles: Vec<Value> = ["esm2-150m", "esm2-35m", "esm2-8m", "prostt5"]
                .iter()
                .map(|&id| {
                    let installed = onnx_root.join(id).join("encoder/model.onnx").is_file();
                    json!({ "id": id, "installed": installed })
                })
                .collect();
            let body = json!({
                "engine": "vydra-server (Rust + ONNX Runtime + MMseqs2)",
                "default_model": "esm2-150m",
                "cuda_available": gpu.is_some(),
                "gpu_free_mib": gpu.map(|m| m.free_bytes / (1024 * 1024)),
                "gpu_total_mib": gpu.map(|m| m.total_bytes / (1024 * 1024)),
                "m4_mmseqs_reference": state.m4_ref_dir().map(|p| p.to_string_lossy().into_owned()),
                "profiles": profiles,
            });
            let _ = req.respond(json_response(200, &body));
            continue;
        }

        if method == Method::Get && url == "/api/setup" {
            let prog = state.installer.progress.lock().unwrap().clone();
            let body = catalog_status(&state.storage_dir(), &prog);
            let _ = req.respond(json_response(200, &body));
            continue;
        }

        if method == Method::Post && url == "/api/setup/storage" {
            let mut body_str = String::new();
            let _ = req.as_reader().read_to_string(&mut body_str);
            if let Ok(payload) = serde_json::from_str::<StorageRequest>(&body_str) {
                match save_settings(&VydraSettings { storage_dir: payload.storage_dir }) {
                    Ok(()) => {
                        let prog = state.installer.progress.lock().unwrap().clone();
                        let _ = req.respond(json_response(200, &catalog_status(&state.storage_dir(), &prog)));
                    }
                    Err(e) => {
                        let _ = req.respond(json_response(500, &json!({"error": e})));
                    }
                }
            } else {
                let _ = req.respond(json_response(400, &json!({"error": "Invalid JSON"})));
            }
            continue;
        }

        if method == Method::Post && url == "/api/setup/install" {
            let mut body_str = String::new();
            let _ = req.as_reader().read_to_string(&mut body_str);
            if let Ok(payload) = serde_json::from_str::<InstallRequest>(&body_str) {
                match start_install(
                    state.installer.clone(),
                    PathBuf::from(payload.storage_dir),
                    payload.profiles,
                ) {
                    Ok(()) => {
                        let _ = req.respond(json_response(202, &json!({"started": true})));
                    }
                    Err(e) => {
                        let _ = req.respond(json_response(409, &json!({"error": e})));
                    }
                }
            } else {
                let _ = req.respond(json_response(400, &json!({"error": "Invalid JSON"})));
            }
            continue;
        }

        if method == Method::Get && url == "/api/runs" {
            let runs = state.ordered_runs();
            let _ = req.respond(json_response(200, &json!(runs)));
            continue;
        }

        if method == Method::Post && url == "/api/runs" {
            let mut body_str = String::new();
            if req.as_reader().read_to_string(&mut body_str).is_err() {
                let _ = req.respond(json_response(400, &json!({"error": "Failed to read request body"})));
                continue;
            }
            let Ok(payload) = serde_json::from_str::<CreateRunRequest>(&body_str) else {
                let _ = req.respond(json_response(400, &json!({"error": "Invalid JSON payload"})));
                continue;
            };
            if payload.fasta.trim().is_empty() {
                let _ = req.respond(json_response(400, &json!({"error": "Empty FASTA input"})));
                continue;
            }
            let ts = now_epoch();
            let id = next_run_id(ts);
            let run_dir = state.data_dir.join(&id);
            if fs::create_dir_all(&run_dir).is_err()
                || fs::write(run_dir.join("input.fasta"), &payload.fasta).is_err()
            {
                let _ = req.respond(json_response(500, &json!({"error": "Failed to save input FASTA"})));
                continue;
            }
            let safe_name: String = payload
                .filename
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                .collect();
            let rec = RunRecord {
                id: id.clone(),
                filename: if safe_name.is_empty() { "input.fasta".to_string() } else { safe_name },
                model: payload.model,
                device: payload.device,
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
            save_run_meta(&state.data_dir, &rec);
            state.runs.lock().unwrap().insert(0, rec.clone());
            state.queue.lock().unwrap().push_back(id.clone());
            state.wake.notify_one();
            let _ = req.respond(json_response(
                202,
                &json!({"id": id, "status": "queued", "report_url": format!("/reports/{}/informe.html", rec.id)}),
            ));
            continue;
        }

        if method == Method::Post && url.starts_with("/api/runs/") && url.ends_with("/cancel") {
            let id = &url["/api/runs/".len()..url.len() - "/cancel".len()];
            let mut q = state.queue.lock().unwrap();
            let mut runs = state.runs.lock().unwrap();
            if let Some(r) = runs.iter_mut().find(|r| r.id == id) {
                if r.status == "queued" {
                    q.retain(|qid| qid != id);
                    r.status = "cancelled".to_string();
                    r.stage = "Cancelled".to_string();
                    save_run_meta(&state.data_dir, r);
                    let _ = req.respond(json_response(200, &json!({"cancelled": id})));
                } else {
                    let _ = req.respond(json_response(409, &json!({"error": "Only queued runs can be cancelled"})));
                }
            } else {
                let _ = req.respond(json_response(404, &json!({"error": "Run not found"})));
            }
            continue;
        }

        if method == Method::Delete && url.starts_with("/api/runs/") {
            let id = &url["/api/runs/".len()..];
            if id.is_empty() || id.contains('/') || id.contains("..") {
                let _ = req.respond(json_response(400, &json!({"error": "Invalid run id"})));
                continue;
            }
            let mut runs = state.runs.lock().unwrap();
            if let Some(pos) = runs.iter().position(|r| r.id == id) {
                if runs[pos].status == "running" || runs[pos].status == "queued" {
                    let _ = req.respond(json_response(409, &json!({"error": "Cannot delete an active run"})));
                    continue;
                }
                runs.remove(pos);
                let _ = fs::remove_dir_all(state.data_dir.join(id));
                let _ = req.respond(json_response(200, &json!({"deleted": id})));
            } else {
                let _ = req.respond(json_response(404, &json!({"error": "Run not found"})));
            }
            continue;
        }

        if method == Method::Get && url.starts_with("/reports/") {
            let rest = &url["/reports/".len()..];
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() == 2
                && !parts[0].contains("..")
                && matches!(parts[1], "informe.html" | "predicciones.jsonl" | "tiempos.csv")
            {
                let file_path = state.data_dir.join(parts[0]).join(parts[1]);
                if let Ok(bytes) = fs::read(&file_path) {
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
            let _ = req.respond(json_response(404, &json!({"error": "Report file not found"})));
            continue;
        }

        let _ = req.respond(json_response(404, &json!({"error": "Not found"})));
    }
}
