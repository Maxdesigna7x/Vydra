use crate::cascade::{NeighborRecord, PredictionRecord};
use crate::fasta::SequenceRecord;
use base64::Engine as _;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

const TEMPLATE: &str = include_str!("../assets/interactive.html");

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn json_script_safe(v: &Value) -> Result<String, String> {
    let raw = serde_json::to_string(v).map_err(|e| e.to_string())?;
    Ok(raw.replace('<', "\\u003c"))
}

fn str_field<'a>(map: &'a Map<String, Value>, key: &str) -> &'a str {
    map.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

fn function_annotation_status(product: &str) -> &'static str {
    let low = product.trim().to_ascii_lowercase();
    if low.is_empty() {
        return "unavailable";
    }
    if low.contains("hypothetical")
        || low.contains("uncharacterized")
        || low.contains("unknown function")
    {
        return "unspecified";
    }
    if low.contains("putative") || low.contains("probable") || low.contains("predicted") {
        return "candidate_description";
    }
    "description_available"
}

fn summarize_neighbors(neighbors: &[NeighborRecord]) -> Value {
    let distinct_clusters: HashSet<i32> = neighbors.iter().map(|n| n.cluster_id).collect();
    let mut out = Map::new();
    out.insert("n_neighbors".into(), json!(neighbors.len()));
    out.insert("n_distinct_clusters".into(), json!(distinct_clusters.len()));
    out.insert(
        "scope".into(),
        json!("nearest prototypes within predicted class"),
    );
    out.insert(
        "interpretation".into(),
        json!("reference context; not a calibrated query taxonomic or functional prediction"),
    );

    for field in ["genus", "family", "product", "host"] {
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        let mut known = 0usize;
        for n in neighbors {
            let val = str_field(&n.metadata, field).trim();
            if !val.is_empty() {
                known += 1;
                if !counts.contains_key(val) {
                    order.push(val.to_string());
                }
                *counts.entry(val.to_string()).or_insert(0) += 1;
            }
        }
        let mut dominant = String::new();
        let mut dom_count = 0usize;
        for k in &order {
            let c = counts[k];
            if c > dom_count {
                dom_count = c;
                dominant = k.clone();
            }
        }
        let coverage = if neighbors.is_empty() {
            0.0
        } else {
            known as f64 / neighbors.len() as f64
        };
        let agreement = if known > 0 {
            json!(dom_count as f64 / known as f64)
        } else {
            Value::Null
        };
        out.insert(format!("{}_dominant", field), json!(dominant));
        out.insert(format!("{}_known", field), json!(known));
        out.insert(format!("{}_dominant_count", field), json!(dom_count));
        out.insert(format!("{}_unique", field), json!(counts.len()));
        out.insert(format!("{}_coverage", field), json!(coverage));
        out.insert(format!("{}_agreement", field), agreement);
        out.insert(format!("{}_values", field), json!(counts));
    }

    let n_with_func = neighbors
        .iter()
        .filter(|n| {
            matches!(
                function_annotation_status(str_field(&n.metadata, "product")),
                "description_available" | "candidate_description"
            )
        })
        .count();
    out.insert("n_with_function_description".into(), json!(n_with_func));
    Value::Object(out)
}

fn flat_neighbors(neighbors: &[NeighborRecord]) -> Vec<Value> {
    neighbors
        .iter()
        .map(|n| {
            let mut m = n.metadata.clone();
            m.insert("rank".into(), json!(n.rank));
            m.insert("seq_id".into(), json!(n.seq_id));
            m.insert("cluster_id".into(), json!(n.cluster_id));
            m.insert("similarity".into(), json!(n.similarity));
            m.insert("class_name".into(), json!(n.class_name));
            m.insert("dataset_type".into(), json!(n.dataset_type));
            let has_meta = n
                .metadata
                .values()
                .any(|v| v.as_str().is_some_and(|s| !s.is_empty()));
            m.insert("metadata_available".into(), json!(has_meta));
            m.insert(
                "function_annotation_status".into(),
                json!(function_annotation_status(str_field(&n.metadata, "product"))),
            );
            Value::Object(m)
        })
        .collect()
}

pub struct ReportMetadata {
    pub run_name: String,
    pub model_profile: String,
    pub device: String,
    pub source_file: String,
    pub inference_seconds: f64,
    pub started_at: String,
}

/// Generate a standalone `informe.html` visually and structurally identical to Vydra's
/// original scientific report (`vydra_core/report/interactive.html`), plus `tiempos.csv`.
pub fn write_interactive_report(
    predictions: &[PredictionRecord],
    records: &[SequenceRecord],
    output_dir: &Path,
    meta: &ReportMetadata,
) -> Result<PathBuf, String> {
    let t0 = std::time::Instant::now();
    fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;

    let seq_by_id: HashMap<&str, &SequenceRecord> =
        records.iter().map(|r| (r.seq_id.as_str(), r)).collect();

    // Stream original sequences into gzip-base64-jsonl for portable offline FASTA export
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    let mut fasta_ids: HashSet<&str> = HashSet::with_capacity(records.len());
    for rec in records {
        if fasta_ids.insert(rec.seq_id.as_str()) {
            let line = serde_json::to_string(&json!({
                "seq_id": rec.seq_id,
                "header": rec.seq_id,
                "sequence": rec.sequence,
            }))
            .map_err(|e| e.to_string())?;
            writeln!(gz, "{}", line).map_err(|e| e.to_string())?;
        }
    }
    let gz_bytes = gz.finish().map_err(|e| e.to_string())?;
    let fasta_b64 = base64::engine::general_purpose::STANDARD.encode(&gz_bytes);
    let fasta_obj = json!({
        "encoding": "gzip-base64-jsonl",
        "records": fasta_ids.len(),
        "data": fasta_b64,
    });

    let mut rows: Vec<Value> = Vec::with_capacity(predictions.len());
    for pred in predictions {
        let norm_path: Vec<String> = pred
            .path
            .iter()
            .map(|p| {
                if p == "eukariota" {
                    "eukaryota".to_string()
                } else {
                    p.clone()
                }
            })
            .collect();
        let viral = norm_path.first().map(String::as_str) == Some("viral");
        let phage = viral && norm_path.get(1).map(String::as_str) == Some("phage");

        let ann = if phage {
            &pred.cluster_annotation
        } else {
            &pred.viral_euk_class_metadata
        };

        let mut level = if !viral {
            "no_aplica".to_string()
        } else {
            let raw = str_field(ann, "best_taxonomic_level");
            if !raw.is_empty() {
                raw.to_string()
            } else if !phage && !str_field(ann, "genus").is_empty() {
                "genus".to_string()
            } else if !phage
                && (!str_field(ann, "family_label_ncbi_2023").is_empty()
                    || !str_field(ann, "family_label_ncbi_2021").is_empty())
            {
                "family".to_string()
            } else {
                "unannotated".to_string()
            }
        };

        let genus = {
            let g = str_field(ann, "dominant_genus");
            if !g.is_empty() { g } else { str_field(ann, "genus") }
        };
        let family = {
            let f = str_field(ann, "dominant_family");
            if !f.is_empty() {
                f
            } else {
                let f23 = str_field(ann, "family_label_ncbi_2023");
                if !f23.is_empty() {
                    f23
                } else {
                    str_field(ann, "family_label_ncbi_2021")
                }
            }
        };
        if (level == "genus" && genus.is_empty()) || (level == "family" && family.is_empty()) {
            level = "unannotated".to_string();
        }

        let product = {
            let p1 = str_field(ann, "representative_product");
            if !p1.is_empty() {
                p1
            } else {
                let p2 = str_field(ann, "protein_description");
                if !p2.is_empty() {
                    p2
                } else {
                    str_field(ann, "product")
                }
            }
        };
        let host = {
            let h = str_field(ann, "dominant_host");
            if !h.is_empty() { h } else { str_field(ann, "host") }
        };
        let virus = {
            let v = str_field(ann, "dominant_virus_name");
            if !v.is_empty() { v } else { str_field(ann, "virus_name") }
        };
        let representative = {
            let r = str_field(ann, "representative_seq_id");
            if !r.is_empty() {
                r
            } else {
                str_field(ann, "cluster_rep_sequence_accession")
            }
        };

        let local = summarize_neighbors(&pred.nearest_neighbors);
        let neighbor_genus = if local["genus_unique"].as_u64() == Some(1) {
            local["genus_dominant"].as_str().unwrap_or("")
        } else {
            ""
        };
        let neighbor_family = if local["family_unique"].as_u64() == Some(1) {
            local["family_dominant"].as_str().unwrap_or("")
        } else {
            ""
        };

        let func_source = if phage {
            pred.nearest_neighbors
                .first()
                .map(|n| str_field(&n.metadata, "product"))
                .unwrap_or("")
        } else {
            product
        };

        let rec = seq_by_id.get(pred.seq_id.as_str()).copied();
        let length = rec.map(|r| r.original_length).unwrap_or(0);
        let chunked = rec.map(|r| r.chunked).unwrap_or(false);

        rows.push(json!({
            "id": pred.seq_id,
            "original": pred.seq_id,
            "original_header": pred.seq_id,
            "file": meta.source_file,
            "folder": ".",
            "path": norm_path,
            "length": length,
            "chunked": chunked,
            "conf": pred.confidences,
            "level": level,
            "genus": genus,
            "family": family,
            "source": if !viral { "" } else if phage { "phage_cluster_summary" } else { "official_viral_euk_metadata" },
            "status": if !phage { "no_aplica" } else { "no_disponible" },
            "similarity": pred.cluster_similarity,
            "threshold": Value::Null,
            "nearest": pred.cluster_nearest_seq_id,
            "representative": representative,
            "product": product,
            "virus": virus,
            "host": host,
            "cluster_id": if pred.cluster_id >= 0 { json!(pred.cluster_id) } else { Value::Null },
            "neighbors": flat_neighbors(&pred.nearest_neighbors),
            "local": local,
            "cluster": pred.cluster_annotation,
            "official": pred.viral_euk_class_metadata,
            "function_status": function_annotation_status(func_source),
            "neighbor_genus": neighbor_genus,
            "neighbor_family": neighbor_family,
            "fasta_available": fasta_ids.contains(pred.seq_id.as_str()),
        }));
    }

    rows.sort_by(|a, b| {
        let la = a["length"].as_u64().unwrap_or(0);
        let lb = b["length"].as_u64().unwrap_or(0);
        la.cmp(&lb).then_with(|| {
            a["id"]
                .as_str()
                .unwrap_or("")
                .cmp(b["id"].as_str().unwrap_or(""))
        })
    });

    let report_seconds = t0.elapsed().as_secs_f64();
    let total_seconds = meta.inference_seconds + report_seconds;
    let run_meta = json!({
        "inference_seconds": (meta.inference_seconds * 1000.0).round() / 1000.0,
        "report_seconds": (report_seconds * 1000.0).round() / 1000.0,
        "total_processing_seconds": (total_seconds * 1000.0).round() / 1000.0,
        "started_at": meta.started_at,
        "model_profile": meta.model_profile,
        "classifier": "mmseqs2",
        "device": meta.device,
    });

    // Write tiempos.csv
    let tiempos_path = output_dir.join("tiempos.csv");
    {
        let mut tw = BufWriter::new(File::create(&tiempos_path).map_err(|e| e.to_string())?);
        writeln!(
            tw,
            "inference_seconds,report_seconds,total_processing_seconds,started_at"
        )
        .map_err(|e| e.to_string())?;
        writeln!(
            tw,
            "{:.3},{:.3},{:.3},{}",
            meta.inference_seconds, report_seconds, total_seconds, meta.started_at
        )
        .map_err(|e| e.to_string())?;
    }

    let subtitle = format!("{} · {} proteins", html_escape(&meta.run_name), rows.len());
    let state_key = format!("vydra-report-{}", meta.run_name);
    let downloads = "<a href=\"predicciones.jsonl\">All protein records (JSONL)</a> · <a href=\"tiempos.csv\">Run timing</a>";

    let page = TEMPLATE
        .replace("__VYDRA_STATE_KEY__", &state_key)
        .replace("__VYDRA_SUBTITLE__", &subtitle)
        .replace("__VYDRA_DATA__", &json_script_safe(&Value::Array(rows))?)
        .replace("__VYDRA_FASTA__", &json_script_safe(&fasta_obj)?)
        .replace("__VYDRA_RUN__", &json_script_safe(&run_meta)?)
        .replace("__VYDRA_DOWNLOADS__", downloads);

    let html_path = output_dir.join("informe.html");
    fs::write(&html_path, page).map_err(|e| e.to_string())?;
    Ok(html_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use std::io::Read;

    #[test]
    fn generates_exact_template_with_valid_payload_and_fasta() {
        let dir = std::env::temp_dir().join(format!(
            "vydra-report-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let records = vec![
            SequenceRecord {
                seq_id: "phage_1".into(),
                sequence: "MKTAYIAKQRQISFVKSHFSRQLEERLGLIEVQ".into(),
                original_length: 33,
                chunked: false,
            },
            SequenceRecord {
                seq_id: "euk_1".into(),
                sequence: "GVVDSDDLPLVAVN".into(),
                original_length: 14,
                chunked: false,
            },
        ];
        let mut phage_ann = Map::new();
        phage_ann.insert("best_taxonomic_level".into(), json!("genus"));
        phage_ann.insert("dominant_genus".into(), json!("Tequatrovirus"));
        phage_ann.insert("dominant_family".into(), json!("Straboviridae"));
        phage_ann.insert("representative_product".into(), json!("major capsid protein"));

        let mut euk_meta = Map::new();
        euk_meta.insert("genus".into(), json!("Betacoronavirus"));
        euk_meta.insert("family_label_ncbi_2023".into(), json!("Coronaviridae"));
        euk_meta.insert("protein_description".into(), json!("spike glycoprotein"));

        let mut nb_meta = Map::new();
        nb_meta.insert("genus".into(), json!("Tequatrovirus"));
        nb_meta.insert("family".into(), json!("Straboviridae"));
        nb_meta.insert("product".into(), json!("major capsid protein"));

        let mut phage_conf = HashMap::new();
        phage_conf.insert("M1_L1_viral_vs_cellular".into(), 0.99);
        phage_conf.insert("M3_viral_phage_vs_euk".into(), 0.98);
        phage_conf.insert("M5_phage_structural_vs_non".into(), 0.97);
        phage_conf.insert("M6_structural_10_clases".into(), 0.95);

        let mut euk_conf = HashMap::new();
        euk_conf.insert("M1_L1_viral_vs_cellular".into(), 0.96);
        euk_conf.insert("M3_viral_phage_vs_euk".into(), 0.94);
        euk_conf.insert("M4_viral_euk_978_clases".into(), 0.89);

        let preds = vec![
            PredictionRecord {
                seq_id: "phage_1".into(),
                path: vec!["viral".into(), "phage".into(), "struct".into(), "major_capsid".into()],
                path_text: "viral -> phage -> struct -> major_capsid".into(),
                confidences: phage_conf,
                cluster_branch: "struct".into(),
                cluster_class: "major_capsid".into(),
                cluster_id: 42,
                cluster_similarity: Some(0.9123),
                cluster_nearest_seq_id: "ref_phage_1".into(),
                nearest_neighbors: vec![NeighborRecord {
                    rank: 1,
                    seq_id: "ref_phage_1".into(),
                    cluster_id: 42,
                    similarity: 0.9123,
                    class_name: "major_capsid".into(),
                    dataset_type: "struct".into(),
                    metadata: nb_meta,
                }],
                cluster_annotation: phage_ann,
                viral_euk_class_metadata: Map::new(),
                m4_alignment: None,
            },
            PredictionRecord {
                seq_id: "euk_1".into(),
                path: vec!["viral".into(), "eukariota".into(), "Betacoronavirus".into()],
                path_text: "viral -> eukariota -> Betacoronavirus".into(),
                confidences: euk_conf,
                cluster_branch: String::new(),
                cluster_class: String::new(),
                cluster_id: -1,
                cluster_similarity: None,
                cluster_nearest_seq_id: String::new(),
                nearest_neighbors: vec![],
                cluster_annotation: Map::new(),
                viral_euk_class_metadata: euk_meta,
                m4_alignment: None,
            },
        ];

        let html_path = write_interactive_report(
            &preds,
            &records,
            &dir,
            &ReportMetadata {
                run_name: "unit-test".into(),
                model_profile: "esm2-150m".into(),
                device: "Cpu".into(),
                source_file: "test.fasta".into(),
                inference_seconds: 1.234,
                started_at: "2026-12-27T00:00:00Z".into(),
            },
        )
        .unwrap();

        assert!(html_path.is_file());
        assert!(dir.join("tiempos.csv").is_file());
        let html = fs::read_to_string(&html_path).unwrap();
        assert!(!html.contains("__VYDRA_DATA__"));
        assert!(!html.contains("__VYDRA_FASTA__"));
        assert!(!html.contains("__VYDRA_RUN__"));
        assert!(html.contains("\"eukaryota\""));
        assert!(html.contains("Tequatrovirus"));
        assert!(html.contains("Betacoronavirus"));

        // Verify embedded gzip-base64-jsonl FASTA block decompresses cleanly
        let marker = "type=\"application/json\" data-el=\"fasta\">";
        let start = html.find(marker).expect("vydra-fasta script tag") + marker.len();
        let end = html[start..].find("</script>").expect("closing script") + start;
        let fasta_json: Value = serde_json::from_str(&html[start..end]).unwrap();
        assert_eq!(fasta_json["records"], 2);
        let raw_gz = base64::engine::general_purpose::STANDARD
            .decode(fasta_json["data"].as_str().unwrap())
            .unwrap();
        let mut dec = GzDecoder::new(&raw_gz[..]);
        let mut out = String::new();
        dec.read_to_string(&mut out).unwrap();
        assert!(out.contains("MKTAYIAKQRQISFVKSHFSRQLEERLGLIEVQ"));
        assert!(out.contains("GVVDSDDLPLVAVN"));

        let _ = fs::remove_dir_all(&dir);
    }
}
