#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod engine;
mod files;
mod integration;
mod preview;
mod shell;
mod vault;
use std::sync::Mutex;
use tauri::{Emitter, Manager};

struct Pending(Mutex<Option<String>>);

fn destination(arg: Option<String>) -> Option<String> {
    let arg = arg?;
    if arg == "--home" {
        return Some(String::new());
    }
    let path = std::path::Path::new(&arg);
    if !path.is_absolute()
        || arg.contains('"')
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(
        path.components()
            .collect::<std::path::PathBuf>()
            .to_string_lossy()
            .into_owned(),
    )
}

#[tauri::command]
fn take_destination(pending: tauri::State<'_, Pending>) -> Option<String> {
    pending.0.lock().unwrap().take()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_arguments() {
        assert_eq!(
            destination(Some(r"C:\Scanned files\日本語\.".into())).unwrap(),
            r"C:\Scanned files\日本語"
        );
        assert_eq!(destination(Some(r"C:\\.".into())).unwrap(), r"C:\");
        assert_eq!(destination(Some("--home".into())), Some(String::new()));
        assert_eq!(destination(Some("--enable-integration".into())), None);
        assert_eq!(destination(Some("relative".into())), None);
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize, Debug)]
pub struct Entry {
    name: String,
    path: String,
    dir: bool,
    size: u64,
    modified: u64,
}

fn main() {
    let arg = std::env::args_os()
        .nth(1)
        .and_then(|s| s.into_string().ok());
    if let Some(flag @ ("--enable-integration" | "--restore-integration")) = arg.as_deref() {
        if let Err(e) = integration::set_integration(flag == "--enable-integration") {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    tauri::Builder::default()
        .manage(Pending(Mutex::new(destination(arg))))
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if let Some(path) = destination(args.get(1).cloned()) {
                *app.state::<Pending>().0.lock().unwrap() = Some(path);
                let _ = app.emit("orbit-navigate", ());
            }
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            app.manage(engine::Engine::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            preview::preview,
            preview::thumbnail,
            preview::allow_media,
            vault::lock_folder,
            vault::unlock_folder,
            shell::start_drag,
            files::places,
            files::list,
            files::recent,
            files::open_path,
            files::reveal,
            files::mkdir,
            files::rename,
            files::transfer,
            files::recycle,
            engine::scan,
            engine::cancel_scan,
            engine::invalidate_index,
            take_destination,
            integration::set_integration,
            integration::integration_status,
            engine::status,
            engine::search,
            engine::storage
        ])
        .run(tauri::generate_context!())
        .expect("Could not start Orbit");
}
