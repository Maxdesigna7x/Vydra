use crate::device::{query_cuda_vram, query_system_ram, session_execution_providers, DeviceMode, MemoryInfo};
use crate::fasta::{chunk_sequence, SequenceRecord};
use ort::environment::Environment;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct EmbedProgress {
    pub done_seqs: usize,
    pub total_seqs: usize,
    pub done_chunks: usize,
    pub total_chunks: usize,
    pub seqs_per_sec: f64,
    pub progress: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderKind {
    Esm2_8M,
    Esm2_35M,
    Esm2_150M,
    ProstT5,
}

impl EncoderKind {
    pub fn is_esm(self) -> bool {
        !matches!(self, EncoderKind::ProstT5)
    }

    pub fn max_len(self) -> usize {
        if self.is_esm() { 1022 } else { 2048 }
    }

    pub fn overlap(self) -> usize {
        if self.is_esm() { 255 } else { 512 }
    }

    /// Relative activation memory multiplier compared to ProstT5 (1.0).
    /// Calibrated for FP16 + fused MultiHeadAttention (Flash/FMHA) on GPU.
    fn activation_scale(self) -> f64 {
        match self {
            EncoderKind::ProstT5 => 1.00,
            EncoderKind::Esm2_150M => 0.28,
            EncoderKind::Esm2_35M => 0.14,
            EncoderKind::Esm2_8M => 0.07,
        }
    }

    /// Target token budget per batch on a 12 GiB GPU (scaled by VRAM).
    fn gpu_token_budget(self) -> usize {
        match self {
            EncoderKind::Esm2_8M => 49_152,
            EncoderKind::Esm2_35M => 36_864,
            EncoderKind::Esm2_150M => 24_576,
            EncoderKind::ProstT5 => 12_288,
        }
    }
}

/// Calibrated per-sequence activation estimate (bytes) matching engine.py's RTX 3060 curve,
/// scaled per encoder architecture.
pub fn estimated_bytes_per_sequence(kind: EncoderKind, seq_len: usize, is_gpu: bool) -> u64 {
    let length = (seq_len.max(32)) as f64;
    let gib_at_128 = 0.0276 * kind.activation_scale();
    let gib = if length <= 512.0 {
        gib_at_128 * (length / 128.0).powf(1.16)
    } else {
        let gib_at_512 = gib_at_128 * 4.0f64.powf(1.16);
        gib_at_512 * (length / 512.0).powf(1.35)
    };
    let safety = if is_gpu { 1.25 } else { 2.2 };
    ((gib * safety * (1u64 << 30) as f64).max(1.0)) as u64
}

/// Compute a safe, throughput-oriented initial batch size for a length bucket from live VRAM/RAM.
pub fn memory_aware_batch_size(
    kind: EncoderKind,
    bucket_max_len: usize,
    mem: MemoryInfo,
    max_batch_override: Option<usize>,
    learned_ceiling: Option<usize>,
) -> usize {
    let default_cap = if mem.is_gpu { 256 } else { 32 };
    let cap = max_batch_override.unwrap_or(default_cap).max(1);
    let min_reserve: u64 = if mem.is_gpu { 1 << 30 } else { 2 << 30 };
    let fraction_reserve = ((mem.total_bytes as f64) * if mem.is_gpu { 0.15 } else { 0.25 }) as u64;
    let reserve = min_reserve.max(fraction_reserve);
    let usable = mem.free_bytes.saturating_sub(reserve);
    let per_seq = estimated_bytes_per_sequence(kind, bucket_max_len, mem.is_gpu);
    let mut chosen = (usable / per_seq).max(1) as usize;

    if mem.is_gpu {
        let base_cap = match bucket_max_len {
            0..=128 => 192.0,
            129..=256 => 96.0,
            257..=512 => 48.0,
            513..=1024 => 24.0,
            1025..=1536 => 10.0,
            _ => 6.0,
        };
        let vram_scale = (mem.total_bytes as f64 / (11.63 * (1u64 << 30) as f64)).max(0.25);
        let arch_boost = (1.0 / kind.activation_scale()).clamp(1.0, 4.0);
        let calibrated = ((base_cap * vram_scale * arch_boost).round() as usize).max(1);
        chosen = chosen.min(calibrated);
    }

    if let Some(ceil) = learned_ceiling {
        chosen = chosen.min(ceil.max(1));
    }
    chosen.min(cap).max(1)
}

/// Distinguish genuine OOM errors from unrelated ONNX/shape errors.
pub fn is_oom_error(message: &str) -> bool {
    let low = message.to_ascii_lowercase();
    [
        "out of memory",
        "outofmemory",
        "cudaerrormemoryallocation",
        "failed to allocate",
        "bfcarena",
        "available memory",
        "cannot allocate memory",
        "can't allocate memory",
        "memory allocation",
    ]
    .iter()
    .any(|marker| low.contains(marker))
}

pub struct AsciiVocab {
    lookup: [i64; 256],
    cls_id: i64,
    eos_id: i64,
    pad_id: i64,
}

impl AsciiVocab {
    pub fn from_vocab_txt(path: &Path) -> Result<Self, String> {
        let f = File::open(path).map_err(|e| format!("Failed to open {:?}: {}", path, e))?;
        let mut map = HashMap::new();
        for (idx, line) in BufReader::new(f).lines().enumerate() {
            let tok = line.map_err(|e| e.to_string())?.trim().to_string();
            map.insert(tok, idx as i64);
        }
        let unk_id = *map.get("<unk>").unwrap_or(&3);
        let cls_id = *map.get("<cls>").unwrap_or(&0);
        let pad_id = *map.get("<pad>").unwrap_or(&1);
        let eos_id = *map.get("<eos>").unwrap_or(&2);
        let mut lookup = [unk_id; 256];
        for (tok, id) in &map {
            if tok.len() == 1 {
                let b = tok.as_bytes()[0];
                if b < 128 {
                    lookup[b as usize] = *id;
                }
            }
        }
        Ok(Self {
            lookup,
            cls_id,
            eos_id,
            pad_id,
        })
    }

    pub fn encode(&self, seq: &str) -> Vec<i64> {
        let mut ids = Vec::with_capacity(seq.len() + 2);
        ids.push(self.cls_id);
        for &b in seq.as_bytes() {
            ids.push(self.lookup[b as usize]);
        }
        ids.push(self.eos_id);
        ids
    }
}

pub struct OnnxEncoder {
    pub kind: EncoderKind,
    pub device: DeviceMode,
    session: Session,
    esm_vocab: Option<AsciiVocab>,
    hf_tokenizer: Option<tokenizers::Tokenizer>,
}

impl OnnxEncoder {
    pub fn open(
        env: &Environment,
        encoder_dir: &Path,
        kind: EncoderKind,
        device: DeviceMode,
    ) -> Result<Self, String> {
        let model_path = encoder_dir.join("model.onnx");
        let mut builder = Session::builder(env)
            .map_err(|e| e.to_string())?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| e.to_string())?;
        let eps = session_execution_providers(device);
        if !eps.is_empty() {
            builder = builder
                .with_execution_providers(eps)
                .map_err(|e| format!("Failed to configure ONNX encoder providers: {}", e))?;
        }
        let session = builder
            .commit_from_file(&model_path)
            .map_err(|e| format!("Failed to load ONNX encoder {:?}: {}", model_path, e))?;

        if kind.is_esm() {
            let vocab = AsciiVocab::from_vocab_txt(&encoder_dir.join("vocab.txt"))?;
            Ok(Self {
                kind,
                device,
                session,
                esm_vocab: Some(vocab),
                hf_tokenizer: None,
            })
        } else {
            let tok_path = encoder_dir.join("tokenizer.json");
            let tokenizer = tokenizers::Tokenizer::from_file(&tok_path)
                .map_err(|e| format!("Failed to load {:?}: {}", tok_path, e))?;
            Ok(Self {
                kind,
                device,
                session,
                esm_vocab: None,
                hf_tokenizer: Some(tokenizer),
            })
        }
    }

    fn tokenize_chunk(&self, chunk: &str) -> Result<(Vec<i64>, i64), String> {
        if self.kind.is_esm() {
            let v = self.esm_vocab.as_ref().unwrap();
            Ok((v.encode(chunk), v.pad_id))
        } else {
            let tok = self.hf_tokenizer.as_ref().unwrap();
            let mut spaced = String::with_capacity(10 + chunk.len() * 2);
            spaced.push_str("<AA2fold>");
            for ch in chunk.chars() {
                spaced.push(' ');
                spaced.push(ch);
            }
            let enc = tok
                .encode(spaced, true)
                .map_err(|e| format!("Tokenizer encode error: {}", e))?;
            let ids: Vec<i64> = enc.get_ids().iter().map(|&id| id as i64).collect();
            Ok((ids, 0))
        }
    }

    fn live_memory(&self) -> MemoryInfo {
        match self.device {
            DeviceMode::Cuda(id) => query_cuda_vram(id).unwrap_or_else(query_system_ram),
            _ => query_system_ram(),
        }
    }

    pub fn embed_records(
        &mut self,
        records: &[SequenceRecord],
        max_batch_override: Option<usize>,
    ) -> Result<Vec<Vec<f32>>, String> {
        self.embed_records_with_progress(records, max_batch_override, None)
    }

    pub fn embed_records_with_progress(
        &mut self,
        records: &[SequenceRecord],
        max_batch_override: Option<usize>,
        mut on_progress: Option<&mut dyn FnMut(EmbedProgress)>,
    ) -> Result<Vec<Vec<f32>>, String> {
        struct ChunkItem {
            rec_idx: usize,
            aa_len: usize,
            tokens: Vec<i64>,
            pad_id: i64,
        }
        let mut items = Vec::new();
        let mut remaining_chunks = vec![0usize; records.len()];
        for (rec_idx, rec) in records.iter().enumerate() {
            let chunks = chunk_sequence(&rec.sequence, self.kind.max_len(), self.kind.overlap());
            remaining_chunks[rec_idx] = chunks.len();
            for ch in chunks {
                let aa_len = ch.len();
                let (tokens, pad_id) = self.tokenize_chunk(&ch)?;
                items.push(ChunkItem {
                    rec_idx,
                    aa_len,
                    tokens,
                    pad_id,
                });
            }
        }
        items.sort_by_key(|it| it.tokens.len());
        let total_seqs = records.len();
        let total_chunks = items.len();
        let mut done_seqs = 0usize;
        let mut done_chunks = 0usize;
        let t_embed = std::time::Instant::now();
        if let Some(cb) = on_progress.as_deref_mut() {
            cb(EmbedProgress {
                done_seqs: 0,
                total_seqs,
                done_chunks: 0,
                total_chunks,
                seqs_per_sec: 0.0,
                progress: 0.0,
            });
        }

        let mut acc: Vec<Vec<Vec<f32>>> = (0..records.len()).map(|_| Vec::new()).collect();
        let mut cursor = 0usize;
        // Query live VRAM/RAM once upfront (avoids ~25ms nvidia-smi stall per bucket).
        let mem = self.live_memory();
        let vram_scale = if mem.is_gpu {
            (mem.total_bytes as f64 / (11.63 * (1u64 << 30) as f64)).max(0.25)
        } else {
            1.0
        };
        let token_budget: usize = if mem.is_gpu {
            ((self.kind.gpu_token_budget() as f64 * vram_scale).round() as usize).max(2048)
        } else {
            4096
        };
        // Learned OOM ceiling propagates to equal/longer batches so we never repeat the same OOM.
        let mut learned_ceiling: Option<usize> = None;

        while cursor < items.len() {
            let first_t = items[cursor].tokens.len();
            // Keep padding overhead tight (< ~12% slack) while packing sorted lengths up to token_budget.
            let max_pad_slack = (first_t / 8).clamp(16, 64);
            let max_allowed_t = first_t + max_pad_slack;

            let max_batch_here = memory_aware_batch_size(
                self.kind,
                items[cursor].aa_len,
                mem,
                max_batch_override,
                learned_ceiling,
            );

            let mut planned = 1usize;
            while cursor + planned < items.len() && planned < max_batch_here {
                let next_t = items[cursor + planned].tokens.len();
                if next_t > max_allowed_t {
                    break;
                }
                if (planned + 1) * next_t > token_budget {
                    break;
                }
                planned += 1;
            }

            let mut active_batch = planned;
            let batch_end = cursor + planned;

            while cursor < batch_end {
                let take = active_batch.min(batch_end - cursor);
                let slice = &items[cursor..cursor + take];
                let max_t = slice.iter().map(|it| it.tokens.len()).max().unwrap_or(1);
                let mut flat_ids = Vec::with_capacity(take * max_t);
                let mut flat_mask = Vec::with_capacity(take * max_t);
                for it in slice {
                    flat_ids.extend_from_slice(&it.tokens);
                    flat_mask.resize(flat_mask.len() + it.tokens.len(), 1i64);
                    let pad_n = max_t - it.tokens.len();
                    if pad_n > 0 {
                        flat_ids.resize(flat_ids.len() + pad_n, it.pad_id);
                        flat_mask.resize(flat_mask.len() + pad_n, 0i64);
                    }
                }

                let ids_t = Tensor::from_array(([take, max_t], flat_ids)).map_err(|e| e.to_string())?;
                let mask_t = Tensor::from_array(([take, max_t], flat_mask)).map_err(|e| e.to_string())?;

                match self.session.run(ort::inputs![
                    "input_ids" => ids_t,
                    "attention_mask" => mask_t
                ]) {
                    Ok(outputs) => {
                        let (shape, data) = outputs["embedding"]
                            .try_extract_tensor::<f32>()
                            .map_err(|e| e.to_string())?;
                        let dim = shape[1] as usize;
                        for (row, it) in slice.iter().enumerate() {
                            acc[it.rec_idx].push(data[row * dim..(row + 1) * dim].to_vec());
                            if remaining_chunks[it.rec_idx] > 0 {
                                remaining_chunks[it.rec_idx] -= 1;
                                if remaining_chunks[it.rec_idx] == 0 {
                                    done_seqs += 1;
                                }
                            }
                        }
                        cursor += take;
                        done_chunks += take;
                        if let Some(cb) = on_progress.as_deref_mut() {
                            let dt = t_embed.elapsed().as_secs_f64().max(1e-3);
                            // Effective sequences completed (fractional for long multi-chunk seqs so speed is smooth)
                            let frac_seqs = if total_chunks > 0 {
                                (done_chunks as f64 / total_chunks as f64) * (total_seqs as f64)
                            } else {
                                done_seqs as f64
                            };
                            cb(EmbedProgress {
                                done_seqs,
                                total_seqs,
                                done_chunks,
                                total_chunks,
                                seqs_per_sec: frac_seqs / dt,
                                progress: if total_chunks > 0 {
                                    (done_chunks as f32 / total_chunks as f32).clamp(0.0, 1.0)
                                } else {
                                    1.0
                                },
                            });
                        }
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if !is_oom_error(&msg) {
                            return Err(format!("ONNX encoder error (non-OOM): {}", msg));
                        }
                        if take == 1 {
                            let free_mib = match self.device {
                                DeviceMode::Cuda(id) => query_cuda_vram(id).unwrap_or_else(query_system_ram),
                                _ => query_system_ram(),
                            }
                            .free_bytes
                                / (1024 * 1024);
                            return Err(format!(
                                "Insufficient memory even for batch=1 at {} aa ({} free MiB): {}",
                                max_t, free_mib, msg
                            ));
                        }
                        active_batch = (take / 2).max(1);
                        learned_ceiling = Some(
                            learned_ceiling
                                .map(|c| c.min(active_batch))
                                .unwrap_or(active_batch),
                        );
                        eprintln!(
                            "OOM avoided at len<={} tok: backing off batch {} -> {} (ceiling recorded)",
                            max_t, take, active_batch
                        );
                    }
                }
            }
        }

        let mut out = Vec::with_capacity(records.len());
        for vecs in acc {
            let dim = vecs[0].len();
            let mut merged = vec![0.0f32; dim];
            let n = vecs.len() as f32;
            for v in &vecs {
                for (m, &x) in merged.iter_mut().zip(v.iter()) {
                    *m += x / n;
                }
            }
            let norm = merged.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            for m in &mut merged {
                *m /= norm;
            }
            out.push(merged);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oom_classifier_distinguishes_oom_vs_shape_error() {
        assert!(is_oom_error("CUDA error: cudaErrorMemoryAllocation out of memory"));
        assert!(is_oom_error("BFCArena failed to allocate 2147483648 bytes"));
        assert!(!is_oom_error("Invalid input shape: expected rank 2"));
    }

    #[test]
    fn batch_size_scales_with_length_architecture_and_ceiling() {
        let gpu_12g = MemoryInfo {
            free_bytes: 10 * (1 << 30),
            total_bytes: 12 * (1 << 30),
            is_gpu: true,
        };
        let b_short_pt5 = memory_aware_batch_size(EncoderKind::ProstT5, 128, gpu_12g, None, None);
        let b_long_pt5 = memory_aware_batch_size(EncoderKind::ProstT5, 1500, gpu_12g, None, None);
        let b_short_esm = memory_aware_batch_size(EncoderKind::Esm2_150M, 128, gpu_12g, None, None);
        assert!(b_short_pt5 > b_long_pt5);
        assert!(b_short_esm >= b_short_pt5);
        assert_eq!(
            memory_aware_batch_size(EncoderKind::ProstT5, 128, gpu_12g, None, Some(4)),
            4
        );
    }
}
