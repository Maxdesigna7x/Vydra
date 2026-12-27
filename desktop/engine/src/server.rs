use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::env;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Response, Server, StatusCode};
use vydra_engine::cascade::VydraCascadeEngine;
use vydra_engine::device::{query_cuda_vram, DeviceMode};
use vydra_engine::encoder::{EncoderKind, OnnxEncoder};
use vydra_engine::fasta::parse_fasta_file;
use vydra_engine::report_html::{write_interactive_report, ReportMetadata};

const WEB_UI_HTML: &str = include_str!("../assets/vydra_ui.html");

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RunRecord {
    id: String,
    filename: String,
    model: String,
    device: String,
    status: String,
    sequences: usize,
    elapsed_seconds: Option<f64>,
    error: Option<String>,
    created_at: u64,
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

fn default_filename() -> String { "input.fasta".to_string() }
fn default_model() -> String { "esm2-150m".to_string() }
fn default_device() -> String { "auto".to_string() }

struct ServerState {
    data_dir: PathBuf,
    onnx_root: PathBuf,
    artifacts_dir: PathBuf,
    m4_ref_dir: Option<PathBuf>,
    runs: Mutex<Vec<RunRecord>>,
    queue: Mutex<VecDeque<String>>,
    wake: Condvar,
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

fn execute_run(state: &ServerState, run_id: &str) {
    let rec_opt = {
        let mut runs = state.runs.lock().unwrap();
        let found = runs.iter_mut().find(|r| r.id == run_id);
        if let Some(r) = found {
            r.status = "running".to_string();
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
        let onnx_dir = state.onnx_root.join(&rec.model);
        if !onnx_dir.join("encoder/model.onnx").is_file() {
            return Err(format!("Model profile '{}' is not installed at {:?}", rec.model, onnx_dir));
        }
        let records = parse_fasta_file(&fasta_path, kind.max_len())?;
        if records.is_empty() {
            return Err("No valid protein sequences found in FASTA input.".to_string());
        }
        let dev_mode = DeviceMode::parse(&rec.device).unwrap_or(DeviceMode::Auto);
        let mut engine = VydraCascadeEngine::open_with_options(
            &onnx_dir,
            &state.artifacts_dir,
            state.m4_ref_dir.as_deref(),
            dev_mode,
        )?;
        let embeddings = {
            let mut enc = OnnxEncoder::open(&engine.env, &onnx_dir.join("encoder"), kind, engine.device)?;
            enc.embed_records(&records, None)?
        };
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
                r.sequences = count;
                r.elapsed_seconds = Some(secs);
                r.error = None;
            }
            Err(err) => {
                r.status = "failed".to_string();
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
    let mut onnx_root = env::var("VYDRA_ONNX_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join(".local/share/vydra/onnx"));
    let mut artifacts_dir = env::var("VYDRA_ARTIFACTS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join(".local/share/vydra/artifacts"));
    let m4_cand = env::var("VYDRA_M4_REFERENCE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join(".local/share/vydra/m4_reference"));

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--host" if i + 1 < args.len() => { host = args[i + 1].clone(); i += 2; }
            "--port" if i + 1 < args.len() => { port = args[i + 1].parse().unwrap_or(8732); i += 2; }
            "--data-dir" if i + 1 < args.len() => { data_dir = PathBuf::from(&args[i + 1]); i += 2; }
            "--onnx-root" if i + 1 < args.len() => { onnx_root = PathBuf::from(&args[i + 1]); i += 2; }
            "--artifacts-dir" if i + 1 < args.len() => { artifacts_dir = PathBuf::from(&args[i + 1]); i += 2; }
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
        onnx_root,
        artifacts_dir,
        m4_ref_dir: if m4_cand.join("m4-reference.zip").is_file() { Some(m4_cand) } else { None },
        runs: Mutex::new(existing),
        queue: Mutex::new(VecDeque::new()),
        wake: Condvar::new(),
    });

    // Dedicated serialized inference worker thread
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
            let profiles: Vec<Value> = ["esm2-150m", "esm2-35m", "esm2-8m", "prostt5"]
                .iter()
                .map(|&id| {
                    let installed = state.onnx_root.join(id).join("encoder/model.onnx").is_file();
                    json!({ "id": id, "installed": installed })
                })
                .collect();
            let body = json!({
                "engine": "vydra-server (Rust + ONNX Runtime + MMseqs2)",
                "default_model": "esm2-150m",
                "cuda_available": gpu.is_some(),
                "gpu_free_mib": gpu.map(|m| m.free_bytes / (1024 * 1024)),
                "gpu_total_mib": gpu.map(|m| m.total_bytes / (1024 * 1024)),
                "m4_mmseqs_reference": state.m4_ref_dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
                "profiles": profiles,
            });
            let _ = req.respond(json_response(200, &body));
            continue;
        }

        if method == Method::Get && url == "/api/runs" {
            let runs = state.runs.lock().unwrap().clone();
            let _ = req.respond(json_response(200, &json!(runs)));
            continue;
        }

        if method == Method::Post && url == "/api/runs" {
            let mut body_str = String::new();
            if req.as_reader().read_to_string(&mut body_str).is_err() {
                let _ = req.respond(json_response(400, &json!({"error": "Failed to read request body"})));
                continue;
            }
            let parsed: Result<CreateRunRequest, _> = serde_json::from_str(&body_str);
            let Ok(payload) = parsed else {
                let _ = req.respond(json_response(400, &json!({"error": "Invalid JSON payload"})));
                continue;
            };
            if payload.fasta.trim().is_empty() {
                let _ = req.respond(json_response(400, &json!({"error": "Empty FASTA input"})));
                continue;
            }
            let ts = now_epoch();
            let id = format!("run_{}_{}", ts, SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().subsec_millis());
            let run_dir = state.data_dir.join(&id);
            if fs::create_dir_all(&run_dir).is_err() || fs::write(run_dir.join("input.fasta"), &payload.fasta).is_err() {
                let _ = req.respond(json_response(500, &json!({"error": "Failed to save input FASTA"})));
                continue;
            }
            let safe_name: String = payload.filename.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).collect();
            let rec = RunRecord {
                id: id.clone(),
                filename: if safe_name.is_empty() { "input.fasta".to_string() } else { safe_name },
                model: payload.model,
                device: payload.device,
                status: "queued".to_string(),
                sequences: 0,
                elapsed_seconds: None,
                error: None,
                created_at: ts,
            };
            save_run_meta(&state.data_dir, &rec);
            state.runs.lock().unwrap().insert(0, rec.clone());
            state.queue.lock().unwrap().push_back(id.clone());
            state.wake.notify_one();
            let _ = req.respond(json_response(202, &json!({"id": id, "status": "queued", "report_url": format!("/reports/{}/informe.html", rec.id)})));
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
