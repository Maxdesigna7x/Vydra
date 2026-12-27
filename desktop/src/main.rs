mod report;
mod runner;
mod store;
use rusqlite::Connection;
use serde_json::Value;
use std::sync::{Arc, Condvar, Mutex};
use store::Store;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

struct Lab {
    db: Mutex<Store>,
    wake: Condvar,
}
#[tauri::command]
fn request(state: tauri::State<Arc<Lab>>, action: String, data: Value) -> Result<Value, String> {
    let db = state.db.lock().map_err(|_| "Database unavailable")?;
    if action == "page" {
        return db.page(
            data["offset"].as_i64().unwrap_or(0),
            data["search"].as_str().unwrap_or(""),
        );
    }
    let result = db.change(
        &action,
        data["id"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        &data,
    )?;
    if action != "get" {
        state.wake.notify_one();
    }
    Ok(result)
}
#[tauri::command]
fn measured(result: Value) {
    if std::env::var_os("LAB_SAMPLE").is_some() {
        println!("LAB {result}");
    }
}
fn main() {
    let port = std::env::var("LAB_BENCH_PORT")
        .ok()
        .map(|s| s.parse::<u16>().unwrap());
    let sample = std::env::var("LAB_SAMPLE")
        .ok()
        .map(|s| s.parse::<usize>().unwrap().min(100000));
    tauri::Builder::default()
        .manage(report::Reader::default())
        .invoke_handler(tauri::generate_handler![
            request,
            measured,
            report::open_report,
            report::legacy::switch_table,
            report::tools::export_rows,
            report::report_state,
            report::find_rows,
            report::report_rows,
            runner::engine_status,
            runner::open_scientific_report
        ])
        .setup(move |app| {
            let url = match port {
                Some(p) => WebviewUrl::External(format!("http://127.0.0.1:{p}/").parse()?),
                None => WebviewUrl::App("index.html".into()),
            };
            let mut builder = WebviewWindowBuilder::new(app, "main", url)
                .title("Vydra Lab · Simulation")
                .inner_size(1220., 870.)
                .min_inner_size(820., 600.)
                .on_navigation(move |u| match port {
                    Some(p) => u.host_str() == Some("127.0.0.1") && u.port() == Some(p),
                    None => matches!(u.host_str(), Some("localhost" | "tauri.localhost")),
                });
            if port.is_none() {
                let dir = app.path().app_data_dir()?;
                std::fs::create_dir_all(&dir)?;
                let conn = if sample.is_some() {
                    Connection::open_in_memory()?
                } else {
                    let lock = std::fs::OpenOptions::new()
                        .write(true)
                        .create(true)
                        .truncate(false)
                        .open(dir.join("lab.lock"))?;
                    lock.try_lock().map_err(|e| {
                        format!("Cannot lock Lab profile. Close other instances. {e}")
                    })?;
                    app.manage(lock);
                    Connection::open(dir.join("simulation.sqlite"))?
                };
                let lab = Arc::new(Lab {
                    db: Mutex::new(Store::open(conn, sample.unwrap_or(3))?),
                    wake: Condvar::new(),
                });
                app.manage(lab.clone());
                if sample.is_some() {
                    builder = builder.initialization_script(format!(
                        "window.addEventListener('DOMContentLoaded',()=>{{ {} }});",
                        if std::env::var_os("LAB_TABLE_TEST").is_some() {
                            include_str!("../bench/table-probe.js")
                        } else if std::env::var_os("LAB_REPORT").is_some() {
                            include_str!("../bench/report-probe.js")
                        } else if std::env::var_os("LAB_E2E").is_some() {
                            include_str!("../bench/e2e.js")
                        } else {
                            include_str!("../bench/probe.js")
                        }
                    ));
                }
                let window = builder.build()?;
                let is_sample = sample.is_some();
                std::thread::spawn(move || loop {
                    let mut real_job = None;
                    {
                        let mut db = lab.db.lock().unwrap();
                        loop {
                            if !is_sample {
                                if let Ok(Some(job)) = db.active_real_job() {
                                    real_job = Some(job);
                                    break;
                                }
                            }
                            match db.tick() {
                                Ok(true) => {
                                    if !is_sample {
                                        if let Ok(Some(job)) = db.active_real_job() {
                                            real_job = Some(job);
                                        }
                                    }
                                    break;
                                }
                                Ok(false) => db = lab.wake.wait(db).unwrap(),
                                Err(e) => {
                                    eprintln!("{e}");
                                    return;
                                }
                            }
                        }
                    }
                    if let Some((id, input, output, device, model)) = real_job {
                        let _ = window.eval("window.dispatchEvent(new Event('lab-change'))");
                        let res = runner::run_real_job(
                            std::path::Path::new(&input),
                            std::path::Path::new(&output),
                            &model,
                            &device,
                        );
                        let db = lab.db.lock().unwrap();
                        match res {
                            Ok((report_path, secs, _count)) => {
                                let _ = db.complete_real_job(
                                    id,
                                    secs.round() as i64,
                                    &report_path.to_string_lossy(),
                                );
                            }
                            Err(err_msg) => {
                                let _ = db.fail_real_job(id, 0, &err_msg);
                            }
                        }
                        drop(db);
                        if window
                            .eval("window.dispatchEvent(new Event('lab-change'))")
                            .is_err()
                        {
                            return;
                        }
                        continue;
                    }
                    if window
                        .eval("window.dispatchEvent(new Event('lab-change'))")
                        .is_err()
                    {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                });
            } else {
                builder.build()?;
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Vydra Lab");
}
