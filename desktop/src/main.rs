#[cfg(target_os = "linux")]
#[allow(dead_code)]
mod report;
mod runner;
#[allow(dead_code)]
mod store;

use runner::DesktopQueue;
use tauri::{WebviewUrl, WebviewWindowBuilder};
#[cfg(target_os = "linux")]
use webkit2gtk::{HardwareAccelerationPolicy, SettingsExt, WebViewExt};

fn main() {
    let queue = DesktopQueue::open();
    let worker_queue = queue.clone();

    let mut builder = tauri::Builder::default().manage(queue);
    #[cfg(target_os = "linux")]
    {
        builder = builder.manage(report::Reader::default());
    }
    builder
        .invoke_handler(tauri::generate_handler![
            runner::engine_status,
            runner::list_runs,
            runner::create_run,
            runner::cancel_run,
            runner::delete_run,
            runner::setup_status,
            runner::set_storage_dir,
            runner::start_model_install,
            runner::open_scientific_report,
            runner::open_folder,
            runner::pick_fasta_file,
            runner::pick_fasta_folder,
            runner::pick_output_folder,
            runner::pick_and_open_report,
        ])
        .setup(move |app| {
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Vydra")
                .inner_size(1160., 760.)
                .min_inner_size(760., 540.)
                .on_navigation(|u| {
                    matches!(u.host_str(), Some("localhost" | "tauri.localhost" | "127.0.0.1"))
                })
                .build()?;

            #[cfg(target_os = "linux")]
            let _ = window.with_webview(|webview| {
                let wv = webview.inner();
                if let Some(settings) = wv.settings() {
                    settings.set_enable_smooth_scrolling(false);
                    settings.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Always);
                    settings.set_enable_back_forward_navigation_gestures(false);
                }
            });

            std::thread::spawn(move || loop {
                let next_id = {
                    let mut q = worker_queue.queue.lock().unwrap();
                    while q.is_empty() {
                        q = worker_queue.wake.wait(q).unwrap();
                    }
                    q.pop_front()
                };
                if let Some(id) = next_id {
                    let _ = window.eval("window.dispatchEvent(new Event('vydra-runs-updated'))");
                    worker_queue.execute_one(&id);
                    if window
                        .eval("window.dispatchEvent(new Event('vydra-runs-updated'))")
                        .is_err()
                    {
                        return;
                    }
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Vydra");
}
