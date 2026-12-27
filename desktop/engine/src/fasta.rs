use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct SequenceRecord {
    pub seq_id: String,
    pub sequence: String,
    pub original_length: usize,
    pub chunked: bool,
}

pub fn canonicalize_sequence(raw: &str) -> String {
    raw.bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .map(|b| match b.to_ascii_uppercase() {
            b'U' | b'Z' | b'O' | b'B' => 'X',
            other => other as char,
        })
        .collect()
}

pub fn parse_fasta_file(path: &Path, max_prot_len: usize) -> Result<Vec<SequenceRecord>, String> {
    let f = File::open(path).map_err(|e| format!("Failed to open FASTA {:?}: {}", path, e))?;
    let reader = BufReader::with_capacity(1024 * 1024, f);
    let mut records = Vec::new();
    let mut header = String::from("query_1");
    let mut has_header = false;
    let mut auto_idx = 1usize;
    let mut buf = String::new();

    for line in reader.lines() {
        let line = line.map_err(|e| e.to_string())?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('>') {
            has_header = true;
            if !buf.is_empty() {
                let mut seq = canonicalize_sequence(&buf);
                if seq.ends_with('*') {
                    seq.pop();
                }
                if !seq.is_empty() {
                    let len = seq.len();
                    records.push(SequenceRecord {
                        seq_id: header.clone(),
                        sequence: seq,
                        original_length: len,
                        chunked: len > max_prot_len,
                    });
                }
                buf.clear();
            }
            let first_tok = rest.split_whitespace().next().unwrap_or("");
            header = if first_tok.is_empty() {
                format!("query_{}", auto_idx)
            } else {
                first_tok.to_string()
            };
            auto_idx += 1;
        } else {
            buf.push_str(trimmed);
        }
    }
    if !buf.is_empty() {
        let mut seq = canonicalize_sequence(&buf);
        if seq.ends_with('*') {
            seq.pop();
        }
        if !seq.is_empty() {
            let len = seq.len();
            records.push(SequenceRecord {
                seq_id: if has_header { header } else { "query_1".to_string() },
                sequence: seq,
                original_length: len,
                chunked: len > max_prot_len,
            });
        }
    }
    Ok(records)
}

pub fn chunk_sequence(seq: &str, chunk_len: usize, overlap: usize) -> Vec<String> {
    let len = seq.len();
    if len <= chunk_len {
        return vec![seq.to_string()];
    }
    let overlap = overlap.min(chunk_len.saturating_sub(1));
    let step = chunk_len - overlap;
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < len {
        let end = (start + chunk_len).min(len);
        out.push(seq[start..end].to_string());
        if end >= len {
            break;
        }
        start += step;
    }
    out
}
