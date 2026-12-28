use crate::device::{build_ort_environment, session_execution_providers, DeviceMode};
use crate::m4_mmseqs::{M4AlignmentHit, M4MmseqsClassifier};
use crate::metadata::MetadataStore;
use crate::search::PrototypeBank;
use ort::environment::Environment;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const MODEL_NAMES: [&str; 6] = [
    "M1_L1_viral_vs_cellular",
    "M2_cellular_3_clases",
    "M3_viral_phage_vs_euk",
    "M4_viral_euk_978_clases",
    "M5_phage_structural_vs_non",
    "M6_structural_10_clases",
];

#[derive(Debug, Serialize)]
pub struct NeighborRecord {
    pub rank: usize,
    pub seq_id: String,
    pub cluster_id: i32,
    pub similarity: f32,
    pub class_name: String,
    pub dataset_type: String,
    pub metadata: Map<String, Value>,
}

#[derive(Debug, Serialize)]
pub struct PredictionRecord {
    pub seq_id: String,
    pub path: Vec<String>,
    pub path_text: String,
    pub confidences: HashMap<String, f32>,
    pub cluster_branch: String,
    pub cluster_class: String,
    pub cluster_id: i32,
    pub cluster_similarity: Option<f32>,
    pub cluster_nearest_seq_id: String,
    pub nearest_neighbors: Vec<NeighborRecord>,
    pub cluster_annotation: Map<String, Value>,
    pub viral_euk_class_metadata: Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub m4_alignment: Option<M4AlignmentHit>,
}

pub struct VydraCascadeEngine {
    pub env: Environment,
    pub device: DeviceMode,
    onnx_dir: PathBuf,
    artifacts_dir: PathBuf,
    m4_reference_dir: Option<PathBuf>,
    classes: HashMap<String, Vec<String>>,
    sessions: HashMap<String, Session>,
    metadata: MetadataStore,
    m4_mmseqs: Option<M4MmseqsClassifier>,
    struct_bank: Option<PrototypeBank>,
    non_struct_bank: Option<PrototypeBank>,
}

impl VydraCascadeEngine {
    pub fn open(onnx_dir: &Path, artifacts_dir: &Path) -> Result<Self, String> {
        Self::open_with_options(onnx_dir, artifacts_dir, None, DeviceMode::Auto)
    }

    pub fn open_with_options(
        onnx_dir: &Path,
        artifacts_dir: &Path,
        m4_reference_dir: Option<&Path>,
        requested_device: DeviceMode,
    ) -> Result<Self, String> {
        let (env, resolved_device) = build_ort_environment(requested_device)?;
        let classes_raw = std::fs::read_to_string(onnx_dir.join("label_classes.json"))
            .map_err(|e| format!("Failed to read label_classes.json: {}", e))?;
        let classes: HashMap<String, Vec<String>> =
            serde_json::from_str(&classes_raw).map_err(|e| e.to_string())?;
        let metadata = MetadataStore::open(&artifacts_dir.join("vydra_metadata.sqlite"))?;

        Ok(Self {
            env,
            device: resolved_device,
            onnx_dir: onnx_dir.to_path_buf(),
            artifacts_dir: artifacts_dir.to_path_buf(),
            m4_reference_dir: m4_reference_dir.map(|p| p.to_path_buf()),
            classes,
            sessions: HashMap::new(),
            metadata,
            m4_mmseqs: None,
            struct_bank: None,
            non_struct_bank: None,
        })
    }

    fn get_session(&mut self, model_name: &str) -> Result<&mut Session, String> {
        if !self.sessions.contains_key(model_name) {
            let path = self.onnx_dir.join("heads").join(format!("{}.onnx", model_name));
            let mut builder = Session::builder(&self.env)
                .map_err(|e| e.to_string())?
                .with_optimization_level(GraphOptimizationLevel::Level3)
                .map_err(|e| e.to_string())?;
            let eps = session_execution_providers(self.device);
            if !eps.is_empty() {
                builder = builder
                    .with_execution_providers(eps)
                    .map_err(|e| format!("Failed to configure ONNX head providers: {}", e))?;
            }
            let session = builder
                .commit_from_file(&path)
                .map_err(|e| format!("Failed to load ONNX {:?}: {}", path, e))?;
            self.sessions.insert(model_name.to_string(), session);
        }
        Ok(self.sessions.get_mut(model_name).unwrap())
    }

    fn predict_batch(
        &mut self,
        model_name: &str,
        embeddings: &[Vec<f32>],
        indices: &[usize],
    ) -> Result<Vec<(String, f32)>, String> {
        if indices.is_empty() {
            return Ok(Vec::new());
        }
        let dim = embeddings[indices[0]].len();
        let n = indices.len();
        let mut flat = Vec::with_capacity(n * dim);
        for &idx in indices {
            flat.extend_from_slice(&embeddings[idx]);
        }
        let classes = self
            .classes
            .get(model_name)
            .ok_or_else(|| format!("Missing classes for {}", model_name))?
            .clone();

        let session = self.get_session(model_name)?;
        let input_tensor = Tensor::from_array(([n, dim], flat)).map_err(|e| e.to_string())?;
        let outputs = session
            .run(ort::inputs!["embedding" => input_tensor])
            .map_err(|e| format!("ONNX run failed for {}: {}", model_name, e))?;
        let (_shape, logits) = outputs["logits"]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;

        let n_classes = classes.len();
        let mut results = Vec::with_capacity(n);
        for row in 0..n {
            let row_logits = &logits[row * n_classes..(row + 1) * n_classes];
            let max_val = row_logits
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            let mut sum_exp = 0.0f32;
            let mut best_idx = 0usize;
            let mut best_logit = f32::NEG_INFINITY;
            for (c, &v) in row_logits.iter().enumerate() {
                if v > best_logit {
                    best_logit = v;
                    best_idx = c;
                }
                sum_exp += (v - max_val).exp();
            }
            let prob = (best_logit - max_val).exp() / sum_exp;
            results.push((classes[best_idx].clone(), prob));
        }
        Ok(results)
    }

    fn ensure_struct_bank(&mut self) -> Result<&PrototypeBank, String> {
        if self.struct_bank.is_none() {
            let base = if self.onnx_dir.join("Struct_prototype_bank.fp16.npy").is_file() {
                &self.onnx_dir
            } else {
                &self.artifacts_dir
            };
            let bank = PrototypeBank::open(
                &base.join("Struct_prototype_bank.fp16.npy"),
                &base.join("Struct_prototype_bank.meta.npz"),
            )?;
            self.struct_bank = Some(bank);
        }
        Ok(self.struct_bank.as_ref().unwrap())
    }

    fn ensure_non_struct_bank(&mut self) -> Result<&PrototypeBank, String> {
        if self.non_struct_bank.is_none() {
            let base = if self.onnx_dir.join("Non_Struct_prototype_bank.fp16.npy").is_file() {
                &self.onnx_dir
            } else {
                &self.artifacts_dir
            };
            let bank = PrototypeBank::open(
                &base.join("Non_Struct_prototype_bank.fp16.npy"),
                &base.join("Non_Struct_prototype_bank.meta.npz"),
            )?;
            self.non_struct_bank = Some(bank);
        }
        Ok(self.non_struct_bank.as_ref().unwrap())
    }

    pub fn classify_batch(
        &mut self,
        seq_ids: &[String],
        raw_embeddings: &[Vec<f32>],
    ) -> Result<Vec<PredictionRecord>, String> {
        self.classify_batch_with_sequences(seq_ids, raw_embeddings, None)
    }

    pub fn classify_batch_with_sequences(
        &mut self,
        seq_ids: &[String],
        raw_embeddings: &[Vec<f32>],
        sequences: Option<&[String]>,
    ) -> Result<Vec<PredictionRecord>, String> {
        let n = seq_ids.len();
        if n == 0 {
            return Ok(Vec::new());
        }

        // L2-normalize all query embeddings
        let embeddings: Vec<Vec<f32>> = raw_embeddings
            .iter()
            .map(|v| {
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
                v.iter().map(|x| x / norm).collect()
            })
            .collect();

        let all_idx: Vec<usize> = (0..n).collect();
        let m1 = self.predict_batch(MODEL_NAMES[0], &embeddings, &all_idx)?;

        let mut paths: Vec<Vec<String>> = m1.iter().map(|(l, _)| vec![l.clone()]).collect();
        let mut confs: Vec<HashMap<String, f32>> = m1
            .iter()
            .map(|(_, c)| {
                let mut m = HashMap::new();
                m.insert("M1".to_string(), *c);
                m
            })
            .collect();
        let mut cluster_branch = vec![String::new(); n];
        let mut cluster_class = vec![String::new(); n];
        let mut cluster_dataset_type = vec![String::new(); n];
        let mut neighbors_all: Vec<Vec<NeighborRecord>> = (0..n).map(|_| Vec::new()).collect();
        let mut ve_meta_all: Vec<Map<String, Value>> = (0..n).map(|_| Map::new()).collect();
        let mut m4_align_all: Vec<Option<M4AlignmentHit>> = vec![None; n];

        let cell_idx: Vec<usize> = (0..n).filter(|&i| m1[i].0 == "cellular").collect();
        if !cell_idx.is_empty() {
            let m2 = self.predict_batch(MODEL_NAMES[1], &embeddings, &cell_idx)?;
            for (&i, (lbl, cf)) in cell_idx.iter().zip(m2) {
                paths[i].push(lbl);
                confs[i].insert("M2".to_string(), cf);
            }
        }

        let viral_idx: Vec<usize> = (0..n).filter(|&i| m1[i].0 == "viral").collect();
        if !viral_idx.is_empty() {
            let m3 = self.predict_batch(MODEL_NAMES[2], &embeddings, &viral_idx)?;
            let mut euk_idx = Vec::new();
            let mut phage_idx = Vec::new();
            for (&i, (lbl, cf)) in viral_idx.iter().zip(m3) {
                if lbl == "eukariota" {
                    euk_idx.push(i);
                } else if lbl == "phage" {
                    phage_idx.push(i);
                }
                paths[i].push(lbl);
                confs[i].insert("M3".to_string(), cf);
            }

            if !euk_idx.is_empty() {
                if let (Some(seqs), Some(m4_dir)) = (sequences, self.m4_reference_dir.clone()) {
                    if self.m4_mmseqs.is_none() {
                        self.m4_mmseqs = Some(M4MmseqsClassifier::open(&m4_dir, None)?);
                    }
                    let queries: Vec<(usize, String)> =
                        euk_idx.iter().map(|&i| (i, seqs[i].clone())).collect();
                    let hits = self.m4_mmseqs.as_ref().unwrap().search(&queries)?;
                    for &i in &euk_idx {
                        if let Some(hit) = hits.get(&i) {
                            let lbl = hit.class_id.clone();
                            if let Ok(Some(meta)) = self.metadata.get_viral_euk_class_metadata(&lbl) {
                                ve_meta_all[i] = meta;
                            }
                            paths[i].push(lbl);
                            confs[i].insert("M4".to_string(), hit.fident as f32);
                            m4_align_all[i] = Some(hit.clone());
                        } else {
                            paths[i].push("unclassified".to_string());
                        }
                    }
                } else {
                    let m4 = self.predict_batch(MODEL_NAMES[3], &embeddings, &euk_idx)?;
                    for (&i, (lbl, cf)) in euk_idx.iter().zip(m4) {
                        if let Ok(Some(meta)) = self.metadata.get_viral_euk_class_metadata(&lbl) {
                            ve_meta_all[i] = meta;
                        }
                        paths[i].push(lbl);
                        confs[i].insert("M4".to_string(), cf);
                    }
                }
            }

            if !phage_idx.is_empty() {
                let m5 = self.predict_batch(MODEL_NAMES[4], &embeddings, &phage_idx)?;
                let mut struct_idx = Vec::new();
                let mut non_struct_idx = Vec::new();
                for (&i, (lbl, cf)) in phage_idx.iter().zip(m5) {
                    if lbl == "structural" {
                        struct_idx.push(i);
                    } else if lbl == "non_structural" {
                        non_struct_idx.push(i);
                    }
                    paths[i].push(lbl);
                    confs[i].insert("M5".to_string(), cf);
                }

                if !struct_idx.is_empty() {
                    let m6 = self.predict_batch(MODEL_NAMES[5], &embeddings, &struct_idx)?;
                    self.ensure_struct_bank()?;
                    let mut by_class: HashMap<String, Vec<usize>> = HashMap::new();
                    for (&i, (lbl, cf)) in struct_idx.iter().zip(m6) {
                        paths[i].push(lbl.clone());
                        confs[i].insert("M6".to_string(), cf);
                        cluster_branch[i] = "structural".to_string();
                        cluster_dataset_type[i] = "structural".to_string();
                        cluster_class[i] = lbl.clone();
                        by_class.entry(lbl).or_default().push(i);
                    }
                    let bank = self.struct_bank.as_ref().unwrap();
                    for (lbl, idxs) in by_class {
                        let q_vecs: Vec<&[f32]> = idxs.iter().map(|&i| embeddings[i].as_slice()).collect();
                        let batch_hits = bank.search_class_batch(&lbl, &q_vecs, 5);
                        for (i, hits) in idxs.into_iter().zip(batch_hits) {
                            for (rank, (sim, cid, sid)) in hits.into_iter().enumerate() {
                                let meta = self
                                    .metadata
                                    .get_prototype_metadata("structural", &lbl, &sid)
                                    .ok()
                                    .flatten()
                                    .unwrap_or_default();
                                neighbors_all[i].push(NeighborRecord {
                                    rank: rank + 1,
                                    seq_id: sid,
                                    cluster_id: cid,
                                    similarity: sim,
                                    class_name: lbl.clone(),
                                    dataset_type: "structural".to_string(),
                                    metadata: meta,
                                });
                            }
                        }
                    }
                }

                if !non_struct_idx.is_empty() {
                    self.ensure_non_struct_bank()?;
                    for &i in &non_struct_idx {
                        cluster_branch[i] = "non_structural".to_string();
                        cluster_dataset_type[i] = "non_structural".to_string();
                        cluster_class[i] = "phage_non_struct".to_string();
                    }
                    let bank = self.non_struct_bank.as_ref().unwrap();
                    let q_vecs: Vec<&[f32]> = non_struct_idx.iter().map(|&i| embeddings[i].as_slice()).collect();
                    let batch_hits = bank.search_class_batch("phage_non_struct", &q_vecs, 5);
                    for (&i, hits) in non_struct_idx.iter().zip(batch_hits) {
                        for (rank, (sim, cid, sid)) in hits.into_iter().enumerate() {
                            let meta = self
                                .metadata
                                .get_prototype_metadata("non_structural", "phage_non_struct", &sid)
                                .ok()
                                .flatten()
                                .unwrap_or_default();
                            neighbors_all[i].push(NeighborRecord {
                                rank: rank + 1,
                                seq_id: sid,
                                cluster_id: cid,
                                similarity: sim,
                                class_name: "phage_non_struct".to_string(),
                                dataset_type: "non_structural".to_string(),
                                metadata: meta,
                            });
                        }
                    }
                }
            }
        }

        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let (cid, csim, cseq) = if let Some(first) = neighbors_all[i].first() {
                (first.cluster_id, Some(first.similarity), first.seq_id.clone())
            } else {
                (-1, None, String::new())
            };
            let cannot = if !cluster_dataset_type[i].is_empty() && cid >= 0 {
                self.metadata
                    .get_cluster_annotation(&cluster_dataset_type[i], &cluster_class[i], cid)
                    .ok()
                    .flatten()
                    .unwrap_or_default()
            } else {
                Map::new()
            };
            out.push(PredictionRecord {
                seq_id: seq_ids[i].clone(),
                path_text: paths[i].join(" / "),
                path: std::mem::take(&mut paths[i]),
                confidences: std::mem::take(&mut confs[i]),
                cluster_branch: std::mem::take(&mut cluster_branch[i]),
                cluster_class: std::mem::take(&mut cluster_class[i]),
                cluster_id: cid,
                cluster_similarity: csim,
                cluster_nearest_seq_id: cseq,
                nearest_neighbors: std::mem::take(&mut neighbors_all[i]),
                cluster_annotation: cannot,
                viral_euk_class_metadata: std::mem::take(&mut ve_meta_all[i]),
                m4_alignment: m4_align_all[i].take(),
            });
        }
        Ok(out)
    }
}
