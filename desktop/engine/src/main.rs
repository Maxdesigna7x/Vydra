use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process;
use std::time::Instant;
use vydra_engine::cascade::VydraCascadeEngine;
use vydra_engine::device::{build_ort_environment, DeviceMode};
use vydra_engine::encoder::{EncoderKind, OnnxEncoder};
use vydra_engine::fasta::parse_fasta_file;
use vydra_engine::m4_mmseqs::M4MmseqsClassifier;
use vydra_engine::report_html::{write_interactive_report, ReportMetadata};
use vydra_engine::search::{NpyMatrix, VectorDtype};

fn read_embeddings_npy(path: &PathBuf) -> Result<Vec<Vec<f32>>, String> {
    let mat = NpyMatrix::open(path)?;
    let mut rows = Vec::with_capacity(mat.rows);
    match mat.dtype {
        VectorDtype::F32 => {
            let data = mat.as_f32_slice();
            for r in 0..mat.rows {
                rows.push(data[r * mat.cols..(r + 1) * mat.cols].to_vec());
            }
        }
        VectorDtype::F16 => {
            let data = mat.as_f16_slice();
            for r in 0..mat.rows {
                rows.push(
                    data[r * mat.cols..(r + 1) * mat.cols]
                        .iter()
                        .map(|v| v.to_f32())
                        .collect(),
                );
            }
        }
    }
    Ok(rows)
}

fn parse_encoder_kind(s: &str) -> Result<EncoderKind, String> {
    match s {
        "esm2-8m" => Ok(EncoderKind::Esm2_8M),
        "esm2-35m" => Ok(EncoderKind::Esm2_35M),
        "esm2-150m" | "esm2" => Ok(EncoderKind::Esm2_150M),
        "prostt5" => Ok(EncoderKind::ProstT5),
        other => Err(format!("Unknown profile kind: {}", other)),
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!(
            "Usage:\n  vydra-engine predict-fasta <in.fasta> <esm2-150m|esm2-35m|esm2-8m|prostt5> <onnx_dir> <artifacts_dir> <m4_ref_dir> <out.jsonl> [auto|cuda|cpu]\n  vydra-engine bench-encoder <in.fasta> <profile> <encoder_dir> [auto|cuda|cpu]\n  vydra-engine classify <embeddings.npy> <onnx_dir> <artifacts_dir> <out.jsonl> [auto|cuda|cpu]\n  vydra-engine test-m4 <in.fasta> <m4_ref_dir>\n  vydra-engine bench-search <bank.npy> <queries.npy> <num_queries>"
        );
        process::exit(2);
    }

    match args[1].as_str() {
        "bench-encoder" if args.len() >= 5 => {
            let fasta_path = PathBuf::from(&args[2]);
            let kind = parse_encoder_kind(&args[3]).unwrap_or_else(|e| {
                eprintln!("{}", e);
                process::exit(2);
            });
            let enc_dir = PathBuf::from(&args[4]);
            let dev_req = args
                .get(5)
                .map(|s| DeviceMode::parse(s).unwrap())
                .unwrap_or(DeviceMode::Auto);

            let t0 = Instant::now();
            let records = parse_fasta_file(&fasta_path, kind.max_len()).unwrap();
            let (env, resolved) = build_ort_environment(dev_req).unwrap_or_else(|e| {
                eprintln!("ORT env error: {}", e);
                process::exit(1);
            });
            let mut enc = OnnxEncoder::open(&env, &enc_dir, kind, resolved).unwrap_or_else(|e| {
                eprintln!("Encoder open error: {}", e);
                process::exit(1);
            });
            let t_embed = Instant::now();
            let embs = enc.embed_records(&records, None).unwrap_or_else(|e| {
                eprintln!("Embed error: {}", e);
                process::exit(1);
            });
            println!(
                "Encoder {:?} on {:?}: {} seqs ({}-d) total={:.3}s (embed={:.3}s)",
                kind,
                resolved,
                embs.len(),
                embs[0].len(),
                t0.elapsed().as_secs_f64(),
                t_embed.elapsed().as_secs_f64()
            );
        }
        "predict-fasta" if args.len() >= 8 => {
            let t0 = Instant::now();
            let fasta_path = PathBuf::from(&args[2]);
            let kind = parse_encoder_kind(&args[3]).unwrap_or_else(|e| {
                eprintln!("{}", e);
                process::exit(2);
            });
            let onnx_dir = PathBuf::from(&args[4]);
            let artifacts_dir = PathBuf::from(&args[5]);
            let m4_ref_dir = PathBuf::from(&args[6]);
            let out_path = PathBuf::from(&args[7]);
            let dev_req = args
                .get(8)
                .map(|s| DeviceMode::parse(s).unwrap())
                .unwrap_or(DeviceMode::Auto);

            let records = parse_fasta_file(&fasta_path, kind.max_len()).unwrap_or_else(|e| {
                eprintln!("FASTA error: {}", e);
                process::exit(1);
            });
            let mut engine = VydraCascadeEngine::open_with_options(
                &onnx_dir,
                &artifacts_dir,
                if m4_ref_dir.is_dir() { Some(m4_ref_dir.as_path()) } else { None },
                dev_req,
            )
            .unwrap_or_else(|e| {
                eprintln!("Engine open error: {}", e);
                process::exit(1);
            });

            let t_enc = Instant::now();
            let embeddings = {
                let mut enc = OnnxEncoder::open(&engine.env, &onnx_dir.join("encoder"), kind, engine.device)
                    .unwrap_or_else(|e| {
                        eprintln!("Encoder open error: {}", e);
                        process::exit(1);
                    });
                enc.embed_records(&records, None).unwrap_or_else(|e| {
                    eprintln!("Embedding error: {}", e);
                    process::exit(1);
                })
            };
            let enc_s = t_enc.elapsed().as_secs_f64();

            let seq_ids: Vec<String> = records.iter().map(|r| r.seq_id.clone()).collect();
            let seqs: Vec<String> = records.iter().map(|r| r.sequence.clone()).collect();
            let t_cls = Instant::now();
            let preds = engine
                .classify_batch_with_sequences(&seq_ids, &embeddings, Some(&seqs))
                .unwrap_or_else(|e| {
                    eprintln!("Classification error: {}", e);
                    process::exit(1);
                });
            let cls_s = t_cls.elapsed().as_secs_f64();

            let mut w = BufWriter::new(File::create(&out_path).unwrap());
            for p in &preds {
                writeln!(w, "{}", serde_json::to_string(p).unwrap()).unwrap();
            }
            w.flush().unwrap();
            let inf_secs = t0.elapsed().as_secs_f64();
            let report_dir = out_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| std::path::Path::new("."));
            let source_file = fasta_path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "input.fasta".to_string());
            let html_path = write_interactive_report(
                &preds,
                &records,
                report_dir,
                &ReportMetadata {
                    run_name: source_file.clone(),
                    model_profile: args[3].clone(),
                    device: format!("{:?}", engine.device),
                    source_file,
                    inference_seconds: inf_secs,
                    started_at: format!(
                        "{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs()
                    ),
                },
            )
            .unwrap_or_else(|e| {
                eprintln!("Report error: {}", e);
                process::exit(1);
            });
            println!(
                "Predicted {} proteins on {:?} in {:.3}s (embed={:.3}s, cascade+M4+search={:.3}s) -> {:?} & {:?}",
                preds.len(),
                engine.device,
                t0.elapsed().as_secs_f64(),
                enc_s,
                cls_s,
                out_path,
                html_path
            );
        }
        "test-m4" if args.len() >= 4 => {
            let fasta_path = PathBuf::from(&args[2]);
            let m4_ref_dir = PathBuf::from(&args[3]);
            let records = parse_fasta_file(&fasta_path, 2048).unwrap();
            let t_open = Instant::now();
            let clf = M4MmseqsClassifier::open(&m4_ref_dir, None).unwrap();
            let open_s = t_open.elapsed().as_secs_f64();
            let queries: Vec<(usize, String)> = records
                .iter()
                .enumerate()
                .map(|(i, r)| (i, r.sequence.clone()))
                .collect();
            let t_search = Instant::now();
            let hits = clf.search(&queries).unwrap();
            let search_s = t_search.elapsed().as_secs_f64();
            println!(
                "M4 MMseqs2 ({}): open/cache={:.3}s, search({} seqs)={:.3}s, hits={}/{}",
                clf.reference_id,
                open_s,
                records.len(),
                search_s,
                hits.len(),
                records.len()
            );
        }
        "classify" if args.len() >= 6 => {
            let t0 = Instant::now();
            let emb_path = PathBuf::from(&args[2]);
            let onnx_dir = PathBuf::from(&args[3]);
            let artifacts_dir = PathBuf::from(&args[4]);
            let out_path = PathBuf::from(&args[5]);
            let dev_req = args
                .get(6)
                .map(|s| DeviceMode::parse(s).unwrap())
                .unwrap_or(DeviceMode::Auto);

            let embs = read_embeddings_npy(&emb_path).unwrap();
            let seq_ids: Vec<String> = (1..=embs.len()).map(|i| format!("seq_{}", i)).collect();
            let mut engine = VydraCascadeEngine::open_with_options(&onnx_dir, &artifacts_dir, None, dev_req).unwrap();
            let preds = engine.classify_batch(&seq_ids, &embs).unwrap();
            let mut w = BufWriter::new(File::create(&out_path).unwrap());
            for p in &preds {
                writeln!(w, "{}", serde_json::to_string(p).unwrap()).unwrap();
            }
            w.flush().unwrap();
            println!(
                "Classified {} embeddings on {:?} in {:.3}s -> {:?}",
                preds.len(),
                engine.device,
                t0.elapsed().as_secs_f64(),
                out_path
            );
        }
        "bench-search" if args.len() >= 5 => {
            let bank_path = PathBuf::from(&args[2]);
            let query_path = PathBuf::from(&args[3]);
            let nq: usize = args[4].parse().unwrap_or(10);
            let t_open = Instant::now();
            let bank = NpyMatrix::open(&bank_path).unwrap();
            let open_ms = t_open.elapsed().as_secs_f64() * 1000.0;
            let queries = read_embeddings_npy(&query_path).unwrap();
            let nq = nq.min(queries.len());
            let norm_q: Vec<Vec<f32>> = queries[..nq]
                .iter()
                .map(|v| {
                    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
                    v.iter().map(|x| x / norm).collect()
                })
                .collect();
            let t_search = Instant::now();
            let mut checksum = 0.0f64;
            for q in &norm_q {
                let hits = bank.search_slice_topk(q, 0, bank.rows, 5);
                if let Some((s, _)) = hits.first() {
                    checksum += *s as f64;
                }
            }
            let search_ms = t_search.elapsed().as_secs_f64() * 1000.0;
            println!(
                "{:?} ({}x{}, {:?}): open={:.2}ms, {} queries total={:.2}ms ({:.2}ms/query), checksum={:.4}",
                bank_path.file_name().unwrap(),
                bank.rows,
                bank.cols,
                bank.dtype,
                open_ms,
                nq,
                search_ms,
                search_ms / nq as f64,
                checksum
            );
        }
        _ => {
            eprintln!("Invalid arguments");
            process::exit(2);
        }
    }
}
