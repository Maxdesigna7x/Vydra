pub mod legacy;
pub mod tools;
// Read-only generic JSON table viewer. Only the selected local file is accessible.
use gtk::prelude::*;
use regex::bytes::RegexBuilder;
use serde_json::{json, value::RawValue, Value};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::unix::fs::FileExt,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{State, WebviewWindow};
type Res<T> = Result<T, String>;
const BLOCK: usize = 512 * 1024;
const LIMIT: usize = 16 * 1024 * 1024;
type Span = (u64, u64);
#[derive(Default)]
struct Index {
    names: Vec<String>,
    table: String,
    tables: std::collections::BTreeMap<String, Vec<Span>>,
    stats: Value,
    timing: Vec<(String, f64)>,
    session: u64,
    file: Option<Arc<File>>,
    spans: Vec<Span>,
    finished: bool,
    error: Option<String>,
    revision: u64,
    hits: Option<Vec<usize>>,
    searched: usize,
    searching: bool,
}
#[derive(Default, Clone)]
pub struct Reader(Arc<Mutex<Index>>);
fn err(e: impl ToString) -> String {
    e.to_string()
}

fn locate(f: &mut File) -> Res<(u64, bool)> {
    let mut prefix = Vec::new();
    let mut chunk = [0u8; 32768];
    let marker =
        RegexBuilder::new(r#"(?i)<script\b[^>]*\b(?:data-el|id)\s*=\s*["']data["'][^>]*>"#)
            .build()
            .map_err(err)?;
    loop {
        let n = f.read(&mut chunk).map_err(err)?;
        if n == 0 || prefix.len() > 4 * 1024 * 1024 {
            return Err("Expected a Vydra HTML table, a JSON array or JSONL objects.".into());
        }
        let prev = prefix.len();
        prefix.extend_from_slice(&chunk[..n]);
        let bytes = prefix.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&prefix);
        let Some(first) = bytes.iter().position(|x| !x.is_ascii_whitespace()) else {
            continue;
        };
        let offset = (prefix.len() - bytes.len() + first) as u64;
        match bytes[first] {
            b'[' => return Ok((offset + 1, true)),
            b'{' => return Ok((offset, false)),
            b'<' => {
                let start = prev.saturating_sub(4096);
                if let Some(m) = marker.find(&prefix[start..]) {
                    let pos = start + m.end();
                    if let Some(i) = prefix[pos..].iter().position(|x| !x.is_ascii_whitespace()) {
                        if prefix[pos + i] != b'[' {
                            return Err("Expected an array in the data block".into());
                        }
                        return Ok(((pos + i + 1) as u64, true));
                    }
                }
            }
            _ => return Err("Unsupported report format".into()),
        }
    }
}

// Validate one borrowed JSON object at a time, including records split across blocks.
#[cfg(test)]
fn scan(mut file: File, publish: impl FnMut(&[Span]) -> bool) -> Res<()> {
    let (base, array) = locate(&mut file)?;
    scan_at(&mut file, base, array, publish).map(|_| ())
}
fn scan_at(
    file: &mut File,
    mut base: u64,
    array: bool,
    mut publish: impl FnMut(&[Span]) -> bool,
) -> Res<u64> {
    file.seek(SeekFrom::Start(base)).map_err(err)?;
    let mut buf = Vec::with_capacity(BLOCK * 2);
    let mut batch = Vec::with_capacity(2048);
    let (mut need_separator, mut after_comma, mut first) = (false, false, true);
    loop {
        let read = (&mut *file)
            .take(BLOCK as u64)
            .read_to_end(&mut buf)
            .map_err(err)?;
        let mut i = 0;
        while i < buf.len() {
            let c = buf[i];
            if c.is_ascii_whitespace() {
                if !array && c == b'\n' {
                    need_separator = false
                }
                i += 1;
                continue;
            }
            if array && c == b']' && !after_comma {
                publish(&batch);
                return Ok(base + i as u64 + 1);
            }
            if need_separator {
                if array && c == b',' {
                    need_separator = false;
                    after_comma = true;
                    i += 1;
                    continue;
                }
                return Err(format!("Missing separator at byte {}", base + i as u64));
            }
            if c != b'{' {
                return Err(format!("Expected an object at byte {}", base + i as u64));
            }
            let mut stream =
                serde_json::Deserializer::from_slice(&buf[i..]).into_iter::<&RawValue>();
            let len = match stream.next() {
                Some(Ok(raw)) => raw.get().len(),
                Some(Err(e)) if e.is_eof() && read != 0 => break,
                _ => {
                    return Err(format!(
                        "Invalid or incomplete row at byte {}",
                        base + i as u64
                    ))
                }
            };
            if len > LIMIT {
                return Err("A row exceeds 16 MiB".into());
            }
            batch.push((base + i as u64, base + (i + len) as u64));
            i += len;
            need_separator = true;
            after_comma = false;
            if batch.len() == 2048 || (first && batch.len() == 64) {
                if !publish(&batch) {
                    return Ok(0);
                }
                batch.clear();
                first = false;
            }
        }
        if !batch.is_empty() {
            if !publish(&batch) {
                return Ok(0);
            }
            batch.clear();
        }
        if read == 0 {
            return if array {
                Err("Truncated JSON array".into())
            } else {
                Ok(0)
            };
        }
        buf.drain(..i);
        base += i as u64;
        if buf.len() > LIMIT {
            return Err("A row exceeds 16 MiB".into());
        }
    }
}

fn open(reader: &Reader, path: PathBuf) -> Res<Value> {
    let file = File::open(&path).map_err(err)?;
    let meta = file.metadata().map_err(err)?;
    if !meta.is_file() {
        return Err("Choose a regular file".into());
    }
    let mut db = reader.0.lock().unwrap();
    let session = db.session + 1;
    *db = Index {
        session,
        file: Some(Arc::new(file.try_clone().map_err(err)?)),
        ..Default::default()
    };
    drop(db);
    let reader = reader.clone();
    std::thread::spawn(move || {
        let result = legacy::load(file, &reader, session);
        let mut db = reader.0.lock().unwrap();
        if db.session == session {
            db.finished = true;
            db.error = result.err();
        }
    });
    Ok(
        json!({"session":session,"name":path.file_name().unwrap_or_default().to_string_lossy(),"bytes":meta.len()}),
    )
}

#[tauri::command]
pub fn open_report(window: WebviewWindow, reader: State<Reader>, demo: bool) -> Res<Value> {
    let path = if let Some(p) =
        std::env::var_os("LAB_REPORT").filter(|_| std::env::var_os("LAB_SAMPLE").is_some())
    {
        PathBuf::from(p)
    } else if demo {
        use tauri::Manager;
        let dir = window.app_handle().path().app_cache_dir().map_err(err)?;
        std::fs::create_dir_all(&dir).map_err(err)?;
        let path = dir.join("Sample table.jsonl");
        if !path.exists() {
            use std::io::Write;
            let mut out = std::io::BufWriter::new(File::create_new(&path).map_err(err)?);
            for n in 1..=10000 {
                writeln!(out,"{}",json!({"item":format!("Sample {n:05}"),"group":n%20,"value":n*7%997,"note":"Simulated row"})).map_err(err)?;
            }
            out.flush().map_err(err)?;
        }
        path
    } else {
        let parent = window.gtk_window().map_err(err)?;
        let dialog = gtk::FileChooserNative::new(
            Some("Open report · HTML, JSON, JSONL"),
            Some(&parent),
            gtk::FileChooserAction::Open,
            Some("Open"),
            Some("Cancel"),
        );
        if dialog.run() != gtk::ResponseType::Accept {
            return Ok(Value::Null);
        }
        dialog.filename().ok_or("Select a local file")?
    };
    open(&reader, path)
}
#[tauri::command]
pub fn report_state(reader: State<Reader>, session: u64, close: bool) -> Res<Value> {
    let mut db = reader.0.lock().unwrap();
    if db.session != session {
        return Err("Closed report".into());
    }
    if close {
        *db = Index {
            session: session + 1,
            ..Default::default()
        };
        return Ok(Value::Null);
    }
    Ok(
        json!({"timing":db.timing,"tables":db.names,"table":db.table,"stats":db.stats,"count":db.hits.as_ref().map_or(db.spans.len(),Vec::len),"total":db.spans.len(),"done":db.finished,"error":db.error,"searching":db.searching,"searched":db.searched,"revision":db.revision}),
    )
}

#[tauri::command]
pub fn find_rows(
    reader: State<Reader>,
    session: u64,
    revision: u64,
    query: String,
    options: Option<tools::Options>,
) -> Res<()> {
    if query.len() > 1024 {
        return Err("Search is limited to 1024 bytes".into());
    }
    let mut db = reader.0.lock().unwrap();
    if session != db.session || !db.finished || db.error.is_some() {
        return Err("Wait for indexing".into());
    }
    if revision <= db.revision {
        return Ok(());
    }
    db.revision = revision;
    db.searched = 0;
    db.stats = Value::Null;
    db.searching = !query.is_empty() || options.is_some();
    db.hits = None;
    if !db.searching {
        return Ok(());
    }
    db.hits = Some(Vec::new());
    let file = db.file.clone().ok_or("Closed report")?;
    let reader = reader.inner().clone();
    drop(db);
    std::thread::spawn(move || {
        let result = if let Some(opts) = options {
            tools::analyze(&reader, &file, session, revision, &query, opts)
        } else {
            search(&reader, &file, session, revision, &query)
        };
        let mut db = reader.0.lock().unwrap();
        if db.session == session && db.revision == revision {
            db.searching = false;
            if let Err(message) = result {
                db.stats = json!({"error":message});
                db.hits = Some(Vec::new());
            }
        }
    });
    Ok(())
}
fn search(reader: &Reader, file: &File, session: u64, revision: u64, query: &str) -> Res<()> {
    let matcher = RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
        .map_err(err)?;
    let mut offset = 0;
    let mut bytes = Vec::new();
    loop {
        let db = reader.0.lock().unwrap();
        if db.session != session || db.revision != revision || offset == db.spans.len() {
            return Ok(());
        }
        let base = db.spans[offset].0;
        let spans: Vec<_> = db.spans[offset..]
            .iter()
            .take(8192)
            .take_while(|&&(s, _)| s - base < BLOCK as u64)
            .copied()
            .collect();
        drop(db);
        bytes.resize((spans.last().unwrap().1 - base) as usize, 0);
        file.read_exact_at(&mut bytes, base).map_err(err)?;
        let mut hits = Vec::new();
        for (i, &(s, e)) in spans.iter().enumerate() {
            let row = &bytes[(s - base) as usize..(e - base) as usize];
            if matcher.is_match(row) {
                hits.push(offset + i)
            }
        }
        let mut db = reader.0.lock().unwrap();
        if db.session != session || db.revision != revision {
            return Ok(());
        }
        offset += spans.len();
        db.searched = offset;
        db.hits.as_mut().unwrap().extend(hits);
    }
}
#[tauri::command]
pub async fn report_rows(
    reader: State<'_, Reader>,
    session: u64,
    revision: u64,
    start: usize,
    detail: bool,
    columns: Option<Vec<String>>,
) -> Res<Value> {
    let reader = reader.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        rows(
            &reader,
            session,
            revision,
            start,
            detail,
            &columns.unwrap_or_default(),
        )
    })
    .await
    .map_err(err)?
}
fn rows(
    reader: &Reader,
    session: u64,
    revision: u64,
    start: usize,
    detail: bool,
    columns: &[String],
) -> Res<Value> {
    let db = reader.0.lock().unwrap();
    if session != db.session || db.revision != revision {
        return Err("Expired request".into());
    }
    let file = db.file.clone().ok_or("Closed report")?;
    let spans: Vec<_> = (start..start.saturating_add(if detail { 1 } else { 64 }))
        .map_while(|i| {
            let id = match &db.hits {
                Some(h) => *h.get(i)?,
                None => i,
            };
            Some((id, *db.spans.get(id)?))
        })
        .collect();
    drop(db);
    let mut result = Vec::new();
    let mut buf = Vec::new();
    for (id, (s, e)) in spans {
        buf.resize((e - s) as usize, 0);
        file.read_exact_at(&mut buf, s).map_err(err)?;
        if detail {
            return Ok(json!({"id":id+1,"text":std::str::from_utf8(&buf).map_err(err)?}));
        }
        let object: std::collections::BTreeMap<String, &RawValue> =
            serde_json::from_slice(&buf).map_err(err)?;
        let keys: Vec<_> = if id == 0 {
            object.keys().filter(|k| k.len() <= 160).take(256).collect()
        } else {
            Vec::new()
        };
        let cells: Vec<_> = object
            .iter()
            .filter(|(key, _)| key.len() <= 160 && (columns.is_empty() || columns.contains(key)))
            .take(12)
            .map(|(key, v)| {
                let raw = v.get();
                let preview = if raw.starts_with('"') && raw.len() < 2048 {
                    serde_json::from_str::<String>(raw).unwrap_or_default()
                } else if raw.starts_with('{') {
                    "{…}".to_owned()
                } else if raw.starts_with('[') {
                    "[…]".to_owned()
                } else {
                    raw.chars().take(160).collect()
                };
                json!([key, preview.chars().take(160).collect::<String>()])
            })
            .collect();
        result.push(json!({"id":id+1,"cells":cells,"keys":keys}));
    }
    Ok(json!(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(data: &[u8]) -> File {
        let path = std::env::temp_dir().join(format!(
            "report-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        use std::io::Write;
        let mut f = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(path).unwrap();
        f.write_all(data).unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        f
    }
    fn collect(data: &[u8]) -> Res<Vec<Span>> {
        let mut spans = Vec::new();
        scan(fixture(data), |batch| {
            spans.extend_from_slice(batch);
            true
        })?;
        Ok(spans)
    }
    #[test]
    fn html_only() {
        let s = r#"<html><script type="application/json" data-el="data">[{"text":"} ] \" hi","more":[1,{}]},{"key":"ñ"}]</script><script data-el="other">[{}]</script>"#;
        let rows = collect(s.as_bytes()).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(&s[rows[1].0 as usize..rows[1].1 as usize], r#"{"key":"ñ"}"#)
    }
    #[test]
    fn split_record() {
        let s = format!("[{{\"note\":\"{}\"}},{{}}]", "a".repeat(BLOCK + 15));
        assert_eq!(collect(s.as_bytes()).unwrap().len(), 2);
    }
    #[test]
    fn invalid() {
        for data in [
            "[{},]",
            "[{}",
            "[1]",
            "[{}{}]",
            "{} {}",
            "<html>oops",
            "[{\"v\":broken}]",
        ] {
            assert!(collect(data.as_bytes()).is_err(), "{data}")
        }
    }
    #[test]
    fn lines_and_search() {
        let s = b"{}\r\n{\"letter\":\"ABC\"}\n{}";
        let spans = collect(s).unwrap();
        assert_eq!(spans.len(), 3);
        let file = Arc::new(fixture(s));
        let r = Reader(Arc::new(Mutex::new(Index {
            file: Some(file.clone()),
            spans,
            hits: Some(vec![]),
            ..Default::default()
        })));
        search(&r, &file, 0, 0, "abc").unwrap();
        assert_eq!(rows(&r, 0, 0, 0, false, &[]).unwrap()[0]["id"], 2);
        assert!(rows(&r, 0, 1, 0, false, &[]).is_err());
    }
}
