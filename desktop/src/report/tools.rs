use super::*;
use serde::Deserialize;
use std::{cmp::Ordering, collections::HashMap, io::Write};
use tauri::Manager;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Options {
    filters: Vec<Filter>,
    sort: String,
    desc: bool,
    group: String,
    split: String,
    measure: String,
}
#[derive(Deserialize)]
struct Filter {
    field: String,
    op: String,
    value: String,
}
fn label(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Array(a) => a.iter().map(label).collect::<Vec<_>>().join(" / "),
        _ => v.to_string(),
    }
}
fn numeric(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().trim_end_matches('%').parse().ok())
        .filter(|n| n.is_finite())
}
impl Filter {
    fn matches(&self, row: &Value) -> bool {
        let v = &row[&self.field];
        match self.op.as_str() {
            "eq" => label(v) == self.value,
            "ne" => label(v) != self.value,
            "empty" => v.is_null() || v.as_str() == Some(""),
            "has" => label(v).to_lowercase().contains(&self.value.to_lowercase()),
            "min" | "max" => numeric(v)
                .zip(self.value.parse::<f64>().ok())
                .is_some_and(|(x, y)| if self.op == "min" { x >= y } else { x <= y }),
            _ => false,
        }
    }
}
#[derive(PartialEq, PartialOrd)]
enum Key {
    Number(f64),
    Text(String),
    Missing,
}
fn key(v: &Value) -> Key {
    if v.is_null() {
        Key::Missing
    } else if let Some(x) = numeric(v) {
        Key::Number(x)
    } else {
        Key::Text(label(v).to_lowercase())
    }
}
fn compare(a: &Key, b: &Key, desc: bool) -> Ordering {
    let order = a.partial_cmp(b).unwrap_or(Ordering::Equal);
    if desc && !matches!(a, Key::Missing) && !matches!(b, Key::Missing) {
        order.reverse()
    } else {
        order
    }
}
pub(super) fn analyze(
    reader: &Reader,
    file: &File,
    session: u64,
    revision: u64,
    query: &str,
    opts: Options,
) -> Res<()> {
    let matcher = RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
        .map_err(err)?;
    let mut groups = HashMap::<String, (usize, f64)>::new();
    let mut children = HashMap::<String, HashMap<String, f64>>::new();
    let mut child_count = 0;
    let mut overflow = false;
    let mut hits = Vec::new();
    let mut sorted = Vec::new();
    let mut bytes = Vec::new();
    let mut offset = 0;
    let mut sum = 0.;
    let mut valid = 0;
    let mut text_bytes = 0;
    loop {
        let db = reader.0.lock().unwrap();
        if db.session != session || db.revision != revision {
            return Ok(());
        }
        if offset >= db.spans.len() {
            break;
        }
        let base = db.spans[offset].0;
        let spans: Vec<_> = db.spans[offset..]
            .iter()
            .take(4096)
            .take_while(|&&(s, _)| s - base < BLOCK as u64)
            .copied()
            .collect();
        drop(db);
        bytes.resize((spans.last().unwrap().1 - base) as usize, 0);
        file.read_exact_at(&mut bytes, base).map_err(err)?;
        for (j, &(start, end)) in spans.iter().enumerate() {
            let raw = &bytes[(start - base) as usize..(end - base) as usize];
            if !query.is_empty() && !matcher.is_match(raw) {
                continue;
            }
            let row: Value = serde_json::from_slice(raw).map_err(err)?;
            if !opts.filters.iter().all(|f| f.matches(&row)) {
                continue;
            }
            if opts.sort.is_empty() {
                hits.push(offset + j)
            } else {
                let k = key(&row[&opts.sort]);
                if let Key::Text(s) = &k {
                    text_bytes += s.len();
                    if text_bytes > 128 * 1024 * 1024 {
                        return Err("Sort keys exceed 128 MiB. Filter rows first.".into());
                    }
                }
                sorted.push((k, offset + j))
            }
            if !opts.group.is_empty() {
                let name = label(&row[&opts.group]);
                let amount = if opts.measure.is_empty() {
                    Some(1.)
                } else {
                    numeric(&row[&opts.measure]).filter(|x| *x >= 0.)
                };
                if let Some(n) = amount {
                    valid += 1;
                    sum += n;
                }
                if !overflow {
                    if name.len() > 512 || (groups.len() >= 50000 && !groups.contains_key(&name)) {
                        overflow = true;
                        groups.clear()
                    } else {
                        if !opts.split.is_empty() {
                            let sub = label(&row[&opts.split]);
                            let nested = children.entry(name.clone()).or_default();
                            if !nested.contains_key(&sub) {
                                child_count += 1;
                            }
                            if child_count > 50000 || sub.len() > 512 {
                                overflow = true;
                                groups.clear();
                                children.clear();
                                continue;
                            }
                            *nested.entry(sub).or_default() += amount.unwrap_or_default();
                        }
                        let cell = groups.entry(name).or_default();
                        cell.0 += 1;
                        cell.1 += amount.unwrap_or(0.);
                    }
                }
            }
        }
        offset += spans.len();
        let mut db = reader.0.lock().unwrap();
        if db.session != session || db.revision != revision {
            return Ok(());
        }
        db.searched = offset;
    }
    if !opts.sort.is_empty() {
        sorted.sort_unstable_by(|(a, i), (b, j)| compare(a, b, opts.desc).then(i.cmp(j)));
        hits = sorted.into_iter().map(|(_, i)| i).collect();
    }
    let mut ranked: Vec<_> = groups.into_iter().collect();
    ranked.sort_unstable_by(|(a, (_, x)), (b, (_, y))| y.total_cmp(x).then(a.cmp(b)));
    let distinct = ranked.len();
    let items: Vec<_> = ranked
        .into_iter()
        .take(100)
        .map(|(name, (rows, value))| {
            let mut sub: Vec<_> = children
                .remove(&name)
                .unwrap_or_default()
                .into_iter()
                .collect();
            sub.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            sub.truncate(8);
            json!({"name":name,"rows":rows,"value":value,"children":sub})
        })
        .collect();
    let mut db = reader.0.lock().unwrap();
    if db.session == session && db.revision == revision {
        db.stats =
            json!({"distinct":distinct,"sum":sum,"valid":valid,"items":items,"overflow":overflow});
        db.hits = Some(hits)
    }
    Ok(())
}

fn csv_cell(s: String) -> String {
    if s.trim_start().starts_with(['=', '+', '-', '@']) && s.parse::<f64>().is_err() {
        format!("'{s}")
    } else {
        s
    }
}
fn write_export(
    file: &File,
    spans: &[Span],
    fields: &[String],
    format: &str,
    path: &std::path::Path,
) -> Res<usize> {
    let dir = path.parent().ok_or("Missing output directory")?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    {
        let mut csv = csv::WriterBuilder::new().from_writer(Vec::new());
        let mut output = std::io::BufWriter::new(temp.as_file_mut());
        let mut buf = Vec::new();
        if format == "csv" {
            csv.write_record(fields.iter().cloned().map(csv_cell))
                .map_err(err)?;
        }
        for &(s, e) in spans {
            buf.resize((e - s) as usize, 0);
            file.read_exact_at(&mut buf, s).map_err(err)?;
            let row: std::collections::BTreeMap<String, &RawValue> =
                serde_json::from_slice(&buf).map_err(err)?;
            if format == "csv" {
                let record = fields.iter().map(|field| {
                    let raw = row.get(field).map(|v| v.get()).unwrap_or("null");
                    if raw == "null" {
                        String::new()
                    } else if raw.starts_with('"') {
                        csv_cell(serde_json::from_str(raw).unwrap_or_default())
                    } else {
                        raw.to_owned()
                    }
                });
                csv.write_record(record).map_err(err)?;
                if csv.get_ref().len() >= BLOCK {
                    output
                        .write_all(&csv.into_inner().map_err(err)?)
                        .map_err(err)?;
                    csv = csv::WriterBuilder::new().from_writer(Vec::new());
                }
            } else {
                let projected: std::collections::BTreeMap<_, _> = fields
                    .iter()
                    .filter_map(|k| Some((k, row.get(k)?)))
                    .collect();
                serde_json::to_writer(&mut output, &projected).map_err(err)?;
                output.write_all(b"\n").map_err(err)?;
            }
        }
        output
            .write_all(&csv.into_inner().map_err(err)?)
            .map_err(err)?;
        output.flush().map_err(err)?;
    }
    temp.persist_noclobber(path).map_err(err)?;
    Ok(spans.len())
}
#[tauri::command]
pub fn export_rows(
    window: WebviewWindow,
    reader: State<Reader>,
    session: u64,
    revision: u64,
    fields: Vec<String>,
    format: String,
) -> Res<bool> {
    if fields.is_empty() || fields.len() > 256 || !matches!(format.as_str(), "csv" | "jsonl") {
        return Err("Invalid export".into());
    }
    let (file, spans) = {
        let db = reader.0.lock().unwrap();
        if db.session != session
            || db.revision != revision
            || db.searching
            || !db.finished
            || db.error.is_some()
        {
            return Err("Wait for results".into());
        }
        let spans = match &db.hits {
            Some(ids) => ids.iter().map(|i| db.spans[*i]).collect(),
            None => db.spans.clone(),
        };
        (db.file.clone().ok_or("Closed report")?, spans)
    };
    let path = if std::env::var_os("LAB_SAMPLE").is_some()
        && std::env::var_os("LAB_TABLE_TEST").is_some()
    {
        window
            .app_handle()
            .path()
            .app_data_dir()
            .map_err(err)?
            .join(format!("test.{format}"))
    } else {
        let parent = window.gtk_window().map_err(err)?;
        let picker = gtk::FileChooserNative::new(
            Some("Export to a new file"),
            Some(&parent),
            gtk::FileChooserAction::Save,
            Some("Export"),
            Some("Cancel"),
        );
        picker.set_current_name(&format!("table.{format}"));
        if picker.run() != gtk::ResponseType::Accept {
            return Ok(false);
        }
        picker.filename().ok_or("Select a local destination")?
    };
    std::thread::spawn(move || {
        let result = match write_export(&file, &spans, &fields, &format, &path) {
            Ok(count) => json!({"count":count}),
            Err(_) => {
                json!({"error":"Could not write a new file. Check free space and choose an unused name."})
            }
        };
        let _ = window.eval(format!(
            "window.dispatchEvent(new CustomEvent('report-export',{{detail:{result}}}))"
        ));
    });
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filtered_export() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("input.jsonl");
        std::fs::write(&path,"{\"n\":20,\"tag\":\"A\"}\n{\"n\":2,\"tag\":\"A\"}\n{\"n\":1,\"tag\":\"B\"}\n{\"n\":2,\"tag\":\"A\"}").unwrap();
        let r = Reader::default();
        super::super::legacy::load(File::open(&path).unwrap(), &r, 0).unwrap();
        let fields = vec!["n".to_owned(), "tag".to_owned()];
        let f = File::open(&path).unwrap();
        let opts=serde_json::from_value(json!({"sort":"n","group":"tag","measure":"n","filters":[{"field":"tag","op":"eq","value":"A"},{"field":"n","op":"min","value":"2"}]})).unwrap();
        analyze(&r, &f, 0, 0, "", opts).unwrap();
        let db = r.0.lock().unwrap();
        let ids = db.hits.as_ref().unwrap();
        assert_eq!(ids, &vec![1, 3, 0]);
        assert_eq!(db.stats["sum"], 24.0);
        let spans: Vec<_> = ids.iter().map(|&i| db.spans[i]).collect();
        let out = d.path().join("rows.csv");
        assert_eq!(write_export(&f, &spans, &fields, "csv", &out).unwrap(), 3);
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "n,tag\n2,A\n2,A\n20,A\n"
        );
        assert!(write_export(&f, &spans, &fields, "csv", &out).is_err());
        assert_eq!(csv_cell("=1+2".into()), "'=1+2");
        let out = d.path().join("rows.jsonl");
        write_export(&f, &spans, &fields, "jsonl", &out).unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap().lines().count(), 3);
    }
    #[test]
    fn legacy_and_static() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("summary.html");
        std::fs::write(
            &p,
            r#"<script>const D={"one":[{},{}],"two":[{"x":42}]};</script>"#,
        )
        .unwrap();
        let reader = Reader::default();
        super::super::legacy::load(File::open(&p).unwrap(), &reader, 0).unwrap();
        let db = reader.0.lock().unwrap();
        assert_eq!(db.spans.len(), 2);
        assert_eq!(db.tables["two"].len(), 1);
        drop(db);
        std::fs::write(&p, "<table><tr><th>A</th></tr><tr><td>1</td></tr></table>").unwrap();
        let reader = Reader::default();
        super::super::legacy::load(File::open(&p).unwrap(), &reader, 0).unwrap();
        assert_eq!(reader.0.lock().unwrap().spans.len(), 1);
    }
}
