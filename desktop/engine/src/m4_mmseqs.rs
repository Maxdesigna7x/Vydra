use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::ZipArchive;

#[derive(Debug, Deserialize)]
pub struct M4Manifest {
    pub schema: u32,
    pub reference_id: String,
    pub rows: usize,
    pub archive_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct M4AlignmentHit {
    pub status: String,
    pub class_id: String,
    pub target: String,
    pub evalue: f64,
    pub bits: f64,
    pub fident: f64,
    pub nident: u64,
    pub alnlen: u64,
    pub qcov: f64,
    pub tcov: f64,
}

pub struct M4MmseqsClassifier {
    binary: PathBuf,
    target_db: PathBuf,
    classes: HashMap<String, String>,
    pub reference_id: String,
}

fn find_mmseqs_binary(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        if p.is_file() {
            return Ok(p.to_path_buf());
        }
    }
    if let Ok(env_path) = std::env::var("VYDRA_MMSEQS") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Ok(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let local_bin = PathBuf::from(home).join(".local/share/vydra/bin/mmseqs");
        if local_bin.is_file() {
            return Ok(local_bin);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        let exe_name = if cfg!(windows) { "mmseqs.exe" } else { "mmseqs" };
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(exe_name);
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    Err("MMseqs2 binary not found. Set VYDRA_MMSEQS or install mmseqs on PATH.".to_string())
}

fn run_mmseqs(binary: &Path, args: &[&str], cwd: &Path) -> Result<String, String> {
    let output = Command::new(binary)
        .args(args)
        .current_dir(cwd)
        .env("CUDA_VISIBLE_DEVICES", "-1")
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("Failed to spawn mmseqs {:?}: {}", args, e))?;
    if !output.status.success() {
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let tail: String = combined.chars().rev().take(2000).collect::<String>().chars().rev().collect();
        return Err(format!("MMseqs2 {} failed ({:?}):\n{}", args[0], output.status.code(), tail));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

impl M4MmseqsClassifier {
    /// Open M4 MMseqs2 classifier, caching the pre-built MMseqs2 target DB on disk
    /// keyed by archive_sha256 so `createdb train.fasta target` only runs once.
    pub fn open(reference_dir: &Path, explicit_binary: Option<&Path>) -> Result<Self, String> {
        let binary = find_mmseqs_binary(explicit_binary)?;
        let manifest_raw = fs::read_to_string(reference_dir.join("manifest.json"))
            .map_err(|e| format!("Missing M4 manifest.json in {:?}: {}", reference_dir, e))?;
        let manifest: M4Manifest = serde_json::from_str(&manifest_raw).map_err(|e| e.to_string())?;
        if manifest.schema != 1 {
            return Err(format!("Unsupported M4 manifest schema {}", manifest.schema));
        }
        let bundle_path = reference_dir.join("m4-reference.zip");
        if !bundle_path.is_file() {
            return Err(format!("Missing {:?}", bundle_path));
        }

        let cache_root = std::env::var("VYDRA_CACHE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".to_string()))
                    .join(".cache/vydra")
            });
        let cache_dir = cache_root.join(format!("mmseqs_target_{}", &manifest.archive_sha256[..16]));
        let target_db = cache_dir.join("target");
        let classes_path = cache_dir.join("classes.tsv");
        let ready_marker = cache_dir.join(".ready");

        if !ready_marker.is_file() || !classes_path.is_file() || !target_db.is_file() {
            fs::create_dir_all(&cache_dir).map_err(|e| e.to_string())?;
            let zip_file = File::open(&bundle_path).map_err(|e| e.to_string())?;
            let mut archive = ZipArchive::new(zip_file).map_err(|e| e.to_string())?;
            let train_fasta = cache_dir.join("train.fasta");
            for (name, dest) in [("train.fasta", &train_fasta), ("classes.tsv", &classes_path)] {
                let mut src = archive.by_name(name).map_err(|e| e.to_string())?;
                let mut dst = File::create(dest).map_err(|e| e.to_string())?;
                std::io::copy(&mut src, &mut dst).map_err(|e| e.to_string())?;
            }
            // Pre-build MMseqs2 target DB once (exact parameters from GitHub 22ba351)
            run_mmseqs(
                &binary,
                &[
                    "createdb",
                    "train.fasta",
                    "target",
                    "--dbtype",
                    "1",
                    "--threads",
                    "4",
                    "--write-lookup",
                    "0",
                ],
                &cache_dir,
            )?;
            let _ = fs::remove_file(&train_fasta);
            fs::write(&ready_marker, &manifest.archive_sha256).map_err(|e| e.to_string())?;
        }

        let mut classes = HashMap::with_capacity(manifest.rows);
        let reader = BufReader::new(File::open(&classes_path).map_err(|e| e.to_string())?);
        for line in reader.lines() {
            let line = line.map_err(|e| e.to_string())?;
            if let Some((k, v)) = line.split_once('\t') {
                classes.insert(k.to_string(), v.trim().to_string());
            }
        }
        if classes.len() != manifest.rows {
            return Err(format!(
                "M4 classes.tsv row mismatch: got {}, expected {}",
                classes.len(),
                manifest.rows
            ));
        }

        Ok(Self {
            binary,
            target_db,
            classes,
            reference_id: manifest.reference_id,
        })
    }

    /// Run exact GitHub 22ba351 MMseqs2 search on eukaryotic viral sequences (index -> sequence).
    pub fn search(&self, sequences: &[(usize, String)]) -> Result<HashMap<usize, M4AlignmentHit>, String> {
        if sequences.is_empty() {
            return Ok(HashMap::new());
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let work = std::env::temp_dir().join(format!("vydra-m4-{}-{}", std::process::id(), stamp));
        fs::create_dir_all(&work).map_err(|e| e.to_string())?;

        let result = (|| -> Result<HashMap<usize, M4AlignmentHit>, String> {
            let mut query_ids: HashMap<String, usize> = HashMap::with_capacity(sequences.len());
            {
                let mut w = BufWriter::new(File::create(work.join("query.fasta")).map_err(|e| e.to_string())?);
                for (idx, seq) in sequences {
                    let qid = format!("q{}", idx);
                    query_ids.insert(qid.clone(), *idx);
                    let clean: String = seq
                        .bytes()
                        .map(|b| {
                            let u = b.to_ascii_uppercase();
                            if u.is_ascii_uppercase() { u as char } else { 'X' }
                        })
                        .collect();
                    writeln!(w, ">{}\n{}", qid, clean).map_err(|e| e.to_string())?;
                }
                w.flush().map_err(|e| e.to_string())?;
            }

            let target_str = self.target_db.to_string_lossy().into_owned();
            run_mmseqs(
                &self.binary,
                &["createdb", "query.fasta", "query", "--dbtype", "1", "--threads", "4"],
                &work,
            )?;
            run_mmseqs(
                &self.binary,
                &[
                    "prefilter", "query", &target_str, "pref",
                    "--max-seqs", "300", "-s", "7.5", "-c", "0", "--cov-mode", "0", "--threads", "4",
                ],
                &work,
            )?;
            run_mmseqs(
                &self.binary,
                &[
                    "align", "query", &target_str, "pref", "result",
                    "-e", "100000.0", "--alignment-mode", "3", "--min-seq-id", "0",
                    "-c", "0", "--cov-mode", "0", "--threads", "4",
                ],
                &work,
            )?;
            run_mmseqs(
                &self.binary,
                &[
                    "convertalis", "query", &target_str, "result", "hits.tsv",
                    "--format-mode", "4",
                    "--format-output", "query,target,evalue,bits,fident,nident,alnlen,qcov,tcov",
                    "--threads", "4",
                ],
                &work,
            )?;

            let mut hits: HashMap<usize, M4AlignmentHit> = HashMap::new();
            let mut best_rank: HashMap<usize, (f64, f64, f64, i64, String)> = HashMap::new();
            let reader = BufReader::new(File::open(work.join("hits.tsv")).map_err(|e| e.to_string())?);
            for (line_no, line) in reader.lines().enumerate() {
                let line = line.map_err(|e| e.to_string())?;
                if line_no == 0 && line.starts_with("query\t") {
                    continue;
                }
                let cols: Vec<&str> = line.split('\t').collect();
                if cols.len() < 9 {
                    continue;
                }
                let Some(&idx) = query_ids.get(cols[0]) else {
                    continue;
                };
                let target = cols[1].to_string();
                let Some(class_id) = self.classes.get(&target) else {
                    continue;
                };
                let evalue: f64 = cols[2].parse().unwrap_or(f64::INFINITY);
                let bits: f64 = cols[3].parse().unwrap_or(0.0);
                let fident: f64 = cols[4].parse().unwrap_or(0.0);
                let nident: u64 = cols[5].parse().unwrap_or(0);
                let alnlen: u64 = cols[6].parse().unwrap_or(0);
                let qcov: f64 = cols[7].parse().unwrap_or(0.0);
                let tcov: f64 = cols[8].parse().unwrap_or(0.0);

                let rank = (-bits, evalue, -fident, -(alnlen as i64), target.clone());
                let is_better = match best_rank.get(&idx) {
                    None => true,
                    Some(prev) => rank < *prev,
                };
                if is_better {
                    best_rank.insert(idx, rank);
                    hits.insert(
                        idx,
                        M4AlignmentHit {
                            status: "best_hit".to_string(),
                            class_id: class_id.clone(),
                            target,
                            evalue,
                            bits,
                            fident,
                            nident,
                            alnlen,
                            qcov,
                            tcov,
                        },
                    );
                }
            }
            Ok(hits)
        })();

        let _ = fs::remove_dir_all(&work);
        result
    }
}
