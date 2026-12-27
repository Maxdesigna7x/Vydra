// Older standalone reports embed named JSON arrays, not an executable API.
use super::*;
use regex::Regex;
use std::io::Write;

pub(super) fn load(mut file: File, reader: &Reader, session: u64) -> Res<()> {
    let mut prefix = vec![0u8; 65536];
    let n = file.read(&mut prefix).map_err(err)?;
    prefix.truncate(n);
    file.rewind().map_err(err)?;
    let html = prefix.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<');
    let legacy = RegexBuilder::new(r"\bconst\s+D\s*=\s*\{")
        .build()
        .map_err(err)?;
    let mut start = if html {
        legacy.find(&prefix).map(|m| m.end() as u64)
    } else {
        None
    };
    if html && start.is_none() && n < 65536 && !prefix.windows(7).any(|x| x == b"<script") {
        file = static_table(&prefix)?;
        let mut db = reader.0.lock().unwrap();
        if db.session != session {
            return Ok(());
        }
        db.file = Some(Arc::new(file.try_clone().map_err(err)?));
    }
    if html && start.is_none() {
        let len = file.metadata().map_err(err)?.len();
        let mut tail = vec![0; len.min(131072) as usize];
        let offset = len - tail.len() as u64;
        file.read_exact_at(&mut tail, offset).map_err(err)?;
        let marker = b"data-el=\"run\">";
        if let Some(pos) = tail.windows(marker.len()).rposition(|x| x == marker) {
            let mut it = serde_json::Deserializer::from_slice(&tail[pos + marker.len()..])
                .into_iter::<Value>();
            if let Some(Ok(run)) = it.next() {
                let mut db = reader.0.lock().unwrap();
                if db.session == session {
                    db.timing = [
                        "inference_seconds",
                        "report_seconds",
                        "total_processing_seconds",
                    ]
                    .into_iter()
                    .filter_map(|key| Some((key.to_string(), run[key].as_f64()?)))
                    .collect();
                }
            }
        }
    }
    let key = RegexBuilder::new(r#"^\s*,?\s*"([a-zA-Z0-9_ -]{1,100})"\s*:\s*\["#)
        .build()
        .map_err(err)?;
    for index in 0..32 {
        let (name, base, array) = if let Some(pos) = start {
            let mut header = [0u8; 512];
            let n = file.read_at(&mut header, pos).map_err(err)?;
            if header[..n].iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'}') {
                return Ok(());
            }
            let caps = key
                .captures(&header[..n])
                .ok_or("Invalid legacy table header")?;
            (
                String::from_utf8_lossy(&caps[1]).to_string(),
                pos + caps[0].len() as u64,
                true,
            )
        } else {
            let (base, array) = locate(&mut file)?;
            ("Rows".to_string(), base, array)
        };
        {
            let mut db = reader.0.lock().unwrap();
            if db.session != session {
                return Ok(());
            }
            if db.names.contains(&name) {
                return Err("Duplicate table name".into());
            }
            if index == 0 {
                db.table = name.clone();
            }
            db.names.push(name.clone());
        }
        let mut other = Vec::new();
        let end = scan_at(&mut file, base, array, |part| {
            let mut db = reader.0.lock().unwrap();
            if db.session != session {
                return false;
            }
            if index == 0 {
                db.spans.extend_from_slice(part)
            } else {
                other.extend_from_slice(part)
            }
            true
        })?;
        if start.is_none() || end == 0 {
            return Ok(());
        }
        if index > 0 {
            let mut db = reader.0.lock().unwrap();
            if db.session != session {
                return Ok(());
            }
            db.tables.insert(name, other);
        }
        start = Some(end);
    }
    Err("Too many tables".into())
}

// Small static summaries without scripts. Never render tags or load resources.
fn static_table(prefix: &[u8]) -> Res<File> {
    let html = std::str::from_utf8(prefix).map_err(err)?;
    let tr = Regex::new(r"(?is)<tr\b[^>]*>(.*?)</tr>").map_err(err)?;
    let td = Regex::new(r"(?is)<t[hd]\b[^>]*>(.*?)</t[hd]>").map_err(err)?;
    let tags = Regex::new(r"(?s)<[^>]*>").map_err(err)?;
    let mut rows = tr.captures_iter(html).map(|r| {
        td.captures_iter(&r[1])
            .map(|cell| {
                let s = tags
                    .replace_all(&cell[1], "")
                    .trim()
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\"")
                    .replace("&#39;", "'")
                    .replace("&amp;", "&");
                serde_json::from_str::<serde_json::Number>(&s)
                    .map(Value::Number)
                    .unwrap_or(Value::String(s))
            })
            .collect::<Vec<_>>()
    });
    let headers = rows.next().ok_or("No supported table found")?;
    let mut out = tempfile::tempfile().map_err(err)?;
    for row in rows {
        if headers.is_empty() || row.len() != headers.len() {
            return Err("Unsupported static table".into());
        }
        let obj: serde_json::Map<_, _> = headers
            .iter()
            .zip(row)
            .map(|(key, v)| (key.as_str().unwrap_or("Column").to_string(), v))
            .collect();
        writeln!(out, "{}", Value::Object(obj)).map_err(err)?;
    }
    out.rewind().map_err(err)?;
    Ok(out)
}

#[tauri::command]
pub fn switch_table(reader: State<Reader>, session: u64, name: String) -> Res<u64> {
    let mut db = reader.0.lock().unwrap();
    if db.session != session || !db.finished {
        return Err("Wait for report".into());
    }
    if db.table == name {
        return Ok(session);
    }
    let spans = db.tables.remove(&name).ok_or("Unknown table")?;
    let old = std::mem::replace(&mut db.spans, spans);
    let previous = std::mem::replace(&mut db.table, name);
    db.tables.insert(previous, old);
    db.session += 1;
    db.hits = None;
    db.searching = false;
    db.revision = 0;
    db.searched = 0;
    db.stats = Value::Null;
    db.error = None;
    Ok(db.session)
}
