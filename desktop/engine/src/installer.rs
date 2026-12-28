use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

pub const HF_REPO_BASE: &str = "https://huggingface.co/RandyA7X/Vydra-models/resolve/main";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VydraSettings {
    pub storage_dir: String,
}

impl Default for VydraSettings {
    fn default() -> Self {
        Self {
            storage_dir: default_storage_dir().to_string_lossy().into_owned(),
        }
    }
}

pub fn home_dir() -> PathBuf {
    PathBuf::from(
        env::var("HOME")
            .or_else(|_| env::var("USERPROFILE"))
            .unwrap_or_else(|_| ".".to_string()),
    )
}

pub fn default_storage_dir() -> PathBuf {
    home_dir().join(".local/share/vydra")
}

pub fn settings_path() -> PathBuf {
    home_dir().join(".config/vydra/settings.json")
}

pub fn load_settings() -> VydraSettings {
    let p = settings_path();
    if let Ok(raw) = fs::read_to_string(&p) {
        if let Ok(cfg) = serde_json::from_str::<VydraSettings>(&raw) {
            if !cfg.storage_dir.trim().is_empty() {
                return cfg;
            }
        }
    }
    VydraSettings::default()
}

pub fn save_settings(cfg: &VydraSettings) -> Result<(), String> {
    let p = settings_path();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let raw = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(&p, raw).map_err(|e| e.to_string())
}

pub fn active_storage_dir() -> PathBuf {
    if let Ok(dir) = env::var("VYDRA_STORAGE_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    PathBuf::from(load_settings().storage_dir)
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallProgress {
    pub active: bool,
    pub done_files: usize,
    pub total_files: usize,
    pub current_file: String,
    pub current_profile: String,
    pub error: Option<String>,
    pub finished: bool,
}

impl Default for InstallProgress {
    fn default() -> Self {
        Self {
            active: false,
            done_files: 0,
            total_files: 0,
            current_file: String::new(),
            current_profile: String::new(),
            error: None,
            finished: false,
        }
    }
}

pub struct InstallManager {
    pub progress: Mutex<InstallProgress>,
}

impl Default for InstallManager {
    fn default() -> Self {
        Self {
            progress: Mutex::new(InstallProgress::default()),
        }
    }
}

fn shared_files() -> Vec<(&'static str, &'static str)> {
    vec![
        ("shared/artifacts/vydra_metadata.sqlite", "artifacts/vydra_metadata.sqlite"),
        ("shared/m4_reference/m4-reference.zip", "m4_reference/m4-reference.zip"),
        ("shared/m4_reference/manifest.json", "m4_reference/manifest.json"),
    ]
}

fn profile_files(profile: &str) -> Vec<(String, String)> {
    let mut files = vec![
        "encoder/model.onnx",
        "encoder/special_tokens_map.json",
        "encoder/tokenizer_config.json",
        "heads/M1_L1_viral_vs_cellular.onnx",
        "heads/M2_cellular_3_clases.onnx",
        "heads/M3_viral_phage_vs_euk.onnx",
        "heads/M4_viral_euk_978_clases.onnx",
        "heads/M5_phage_structural_vs_non.onnx",
        "heads/M6_structural_10_clases.onnx",
        "label_classes.json",
        "Non_Struct_prototype_bank.fp16.npy",
        "Non_Struct_prototype_bank.meta.npz",
        "Struct_prototype_bank.fp16.npy",
        "Struct_prototype_bank.meta.npz",
    ];
    if profile == "prostt5" {
        files.push("encoder/model.onnx_data");
        files.push("encoder/spiece.model");
        files.push("encoder/tokenizer.json");
    } else {
        files.push("encoder/vocab.txt");
    }
    files
        .into_iter()
        .map(|rel| {
            (
                format!("profiles/{}/{}", profile, rel),
                format!("onnx/{}/{}", profile, rel),
            )
        })
        .collect()
}

pub fn is_shared_installed(storage_dir: &Path) -> bool {
    storage_dir.join("artifacts/vydra_metadata.sqlite").is_file()
        && storage_dir.join("m4_reference/m4-reference.zip").is_file()
        && storage_dir.join("m4_reference/manifest.json").is_file()
}

pub fn is_profile_installed(storage_dir: &Path, profile: &str) -> bool {
    let dir = storage_dir.join("onnx").join(profile);
    dir.join("encoder/model.onnx").is_file() && dir.join("label_classes.json").is_file()
}

pub fn catalog_status(storage_dir: &Path, progress: &InstallProgress) -> Value {
    let shared_ok = is_shared_installed(storage_dir);
    let specs = [
        ("esm2-150m", "ESM-2 150M", "Recommended · default balance of speed and accuracy", "~1.1 GB", true),
        ("esm2-35m", "ESM-2 35M", "Balanced · fast on CPU and GPU", "~640 MB", false),
        ("esm2-8m", "ESM-2 8M", "Fastest · lightweight screening", "~540 MB", false),
        ("prostt5", "ProstT5 Encoder (fp16)", "Structure-aware encoder · highest capacity", "~3.6 GB", false),
    ];
    let mut any_model = false;
    let profiles: Vec<Value> = specs
        .iter()
        .map(|(id, name, desc, size, recommended)| {
            let installed = is_profile_installed(storage_dir, id);
            if installed {
                any_model = true;
            }
            json!({
                "id": id,
                "name": name,
                "description": desc,
                "size": size,
                "recommended": recommended,
                "installed": installed,
            })
        })
        .collect();

    json!({
        "storage_dir": storage_dir.to_string_lossy(),
        "shared_installed": shared_ok,
        "shared_size": "~82 MB",
        "needs_setup": !shared_ok || !any_model,
        "profiles": profiles,
        "install": progress,
    })
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    if dest.is_file() && fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false) {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Cannot create {:?}: {}", parent, e))?;
    }
    let tmp = dest.with_extension("part");
    let status = Command::new("curl")
        .args(["-fSL", "--retry", "3", "--retry-delay", "2", "-o"])
        .arg(&tmp)
        .arg(url)
        .status()
        .map_err(|e| format!("Failed to launch curl: {}", e))?;
    if !status.success() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Download failed for {}", url));
    }
    fs::rename(&tmp, dest).map_err(|e| format!("Failed to finalize {:?}: {}", dest, e))?;
    Ok(())
}

pub fn start_install(
    mgr: Arc<InstallManager>,
    storage_dir: PathBuf,
    profiles: Vec<String>,
) -> Result<(), String> {
    {
        let mut p = mgr.progress.lock().unwrap();
        if p.active {
            return Err("An installation is already in progress.".to_string());
        }
        p.active = true;
        p.finished = false;
        p.error = None;
        p.done_files = 0;
        p.total_files = 0;
        p.current_file = "Preparing download list…".to_string();
        p.current_profile = String::new();
    }

    // Persist chosen storage directory
    save_settings(&VydraSettings {
        storage_dir: storage_dir.to_string_lossy().into_owned(),
    })?;

    std::thread::spawn(move || {
        let mut plan: Vec<(String, String, PathBuf)> = Vec::new();
        for (remote, local) in shared_files() {
            plan.push(("shared".to_string(), remote.to_string(), storage_dir.join(local)));
        }
        for prof in &profiles {
            if matches!(prof.as_str(), "esm2-150m" | "esm2-35m" | "esm2-8m" | "prostt5") {
                for (remote, local) in profile_files(prof) {
                    plan.push((prof.clone(), remote, storage_dir.join(local)));
                }
            }
        }
        {
            let mut p = mgr.progress.lock().unwrap();
            p.total_files = plan.len();
        }
        for (idx, (prof, remote, dest)) in plan.into_iter().enumerate() {
            {
                let mut p = mgr.progress.lock().unwrap();
                p.current_profile = prof;
                p.current_file = remote.clone();
                p.done_files = idx;
            }
            let url = format!("{}/{}", HF_REPO_BASE, remote);
            if let Err(err) = download_file(&url, &dest) {
                let mut p = mgr.progress.lock().unwrap();
                p.active = false;
                p.error = Some(err);
                return;
            }
        }
        let mut p = mgr.progress.lock().unwrap();
        p.done_files = p.total_files;
        p.active = false;
        p.finished = true;
        p.current_file = "Installation complete".to_string();
    });

    Ok(())
}
