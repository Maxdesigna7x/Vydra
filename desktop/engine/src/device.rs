use ort::environment::Environment;
use ort::ep::ExecutionProviderDispatch;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Once, OnceLock};

static SHARED_ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();
static CUDA_PRELOAD: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceMode {
    Auto,
    Cuda(i32),
    Cpu,
}

impl DeviceMode {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(DeviceMode::Auto),
            "cpu" => Ok(DeviceMode::Cpu),
            "cuda" | "gpu" => Ok(DeviceMode::Cuda(0)),
            other if other.starts_with("cuda:") => {
                let id: i32 = other[5..]
                    .parse()
                    .map_err(|_| format!("Invalid CUDA device id: {}", other))?;
                Ok(DeviceMode::Cuda(id))
            }
            other => Err(format!("Unsupported device '{}'; use auto, cuda, or cpu", other)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct MemoryInfo {
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub is_gpu: bool,
}

pub fn query_system_ram() -> MemoryInfo {
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        let mut avail = 0u64;
        let mut total = 0u64;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MemAvailable:") {
                if let Some(kb) = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                    avail = kb * 1024;
                }
            } else if let Some(rest) = line.strip_prefix("MemTotal:") {
                if let Some(kb) = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                    total = kb * 1024;
                }
            }
        }
        if total > 0 {
            return MemoryInfo {
                free_bytes: avail,
                total_bytes: total,
                is_gpu: false,
            };
        }
    }
    MemoryInfo {
        free_bytes: 4 * 1024 * 1024 * 1024,
        total_bytes: 8 * 1024 * 1024 * 1024,
        is_gpu: false,
    }
}

pub fn query_cuda_vram(device_id: i32) -> Option<MemoryInfo> {
    let out = Command::new("nvidia-smi")
        .args([
            &format!("--id={}", device_id),
            "--query-gpu=memory.free,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next()?.trim();
    let mut parts = line.split(',').map(|s| s.trim().parse::<u64>().ok());
    let free_mib = parts.next()??;
    let total_mib = parts.next()??;
    Some(MemoryInfo {
        free_bytes: free_mib * 1024 * 1024,
        total_bytes: total_mib * 1024 * 1024,
        is_gpu: true,
    })
}

fn find_dir_with(candidates: &[PathBuf], file_name: &str) -> Option<PathBuf> {
    for dir in candidates {
        if dir.join(file_name).is_file() {
            return Some(dir.clone());
        }
    }
    None
}

#[cfg(feature = "cuda")]
fn try_preload_cuda() -> bool {
    let mut cuda_dirs = Vec::new();
    let mut cudnn_dirs = Vec::new();
    if let Ok(v) = std::env::var("VYDRA_CUDA_LIB_DIR") {
        cuda_dirs.push(PathBuf::from(v));
    }
    if let Ok(v) = std::env::var("VYDRA_CUDNN_LIB_DIR") {
        cudnn_dirs.push(PathBuf::from(v));
    }
    if let Ok(home) = std::env::var("HOME") {
        let h = PathBuf::from(home);
        cuda_dirs.push(h.join(".local/share/vydra/cuda/lib"));
        cudnn_dirs.push(h.join(".local/share/vydra/cuda/lib"));
        for conda in ["miniconda3", "anaconda3", "miniforge3"] {
            let env_lib = h.join(conda).join("envs/vydra/lib");
            cuda_dirs.push(env_lib.clone());
            cudnn_dirs.push(env_lib.join("python3.10/site-packages/nvidia/cudnn/lib"));
            cudnn_dirs.push(env_lib.join("python3.11/site-packages/nvidia/cudnn/lib"));
            cudnn_dirs.push(env_lib);
        }
    }
    cuda_dirs.push(PathBuf::from("/usr/local/cuda/lib64"));
    cuda_dirs.push(PathBuf::from("/usr/lib/x86_64-linux-gnu"));
    cudnn_dirs.push(PathBuf::from("/usr/local/cuda/lib64"));
    cudnn_dirs.push(PathBuf::from("/usr/lib/x86_64-linux-gnu"));

    let cuda_dir = find_dir_with(&cuda_dirs, "libcudart.so.13")
        .or_else(|| find_dir_with(&cuda_dirs, "libcudart.so.12"));
    let cudnn_dir = find_dir_with(&cudnn_dirs, "libcudnn.so.9");
    let _ = ort::ep::cuda::preload_dylibs(
        cuda_dir.as_deref().map(Path::new),
        cudnn_dir.as_deref().map(Path::new),
    );
    cuda_dir.is_some()
}

pub fn session_execution_providers(device: DeviceMode) -> Vec<ExecutionProviderDispatch> {
    let mut providers: Vec<ExecutionProviderDispatch> = Vec::new();
    #[cfg(feature = "cuda")]
    {
        if let DeviceMode::Cuda(dev_id) = device {
            CUDA_PRELOAD.call_once(|| {
                try_preload_cuda();
            });
            let cuda_ep = ort::ep::CUDA::default()
                .with_device_id(dev_id)
                .with_arena_extend_strategy(ort::ep::ArenaExtendStrategy::SameAsRequested)
                .with_tf32(true);
            providers.push(cuda_ep.build());
        }
    }
    let _ = device;
    providers
}

pub fn build_ort_environment(requested: DeviceMode) -> Result<(Environment, DeviceMode), String> {
    let mut resolved = DeviceMode::Cpu;

    #[cfg(feature = "cuda")]
    {
        if matches!(requested, DeviceMode::Auto | DeviceMode::Cuda(_)) {
            let dev_id = match requested {
                DeviceMode::Cuda(id) => id,
                _ => 0,
            };
            let has_gpu = query_cuda_vram(dev_id).is_some();
            if has_gpu {
                CUDA_PRELOAD.call_once(|| {
                    try_preload_cuda();
                });
                resolved = DeviceMode::Cuda(dev_id);
            } else if matches!(requested, DeviceMode::Cuda(_)) {
                return Err(format!("CUDA device {} requested but no NVIDIA GPU was detected.", dev_id));
            }
        }
    }

    #[cfg(not(feature = "cuda"))]
    {
        if matches!(requested, DeviceMode::Cuda(_)) {
            return Err("This vydra-engine build was compiled without the 'cuda' feature.".to_string());
        }
    }

    let env = SHARED_ORT_ENV
        .get_or_init(|| {
            ort::init()
                .with_name("vydra")
                .build()
                .map_err(|e| format!("Failed to initialize ONNX Runtime environment: {}", e))
        })
        .clone()?;
    Ok((env, resolved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_mode_parsing() {
        assert_eq!(DeviceMode::parse("auto").unwrap(), DeviceMode::Auto);
        assert_eq!(DeviceMode::parse("cpu").unwrap(), DeviceMode::Cpu);
        assert_eq!(DeviceMode::parse("cuda").unwrap(), DeviceMode::Cuda(0));
        assert_eq!(DeviceMode::parse("cuda:1").unwrap(), DeviceMode::Cuda(1));
        assert!(DeviceMode::parse("invalid").is_err());
    }
}
