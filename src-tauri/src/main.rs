#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod convert;
mod engine;
mod files;
mod integration;
mod preview;
mod shell;
mod vault;
use std::sync::Mutex;
use tauri::{Emitter, Manager};

#[derive(serde::Serialize)]
struct Launch {
    folder: String,
    select: String,
}
struct Pending(Mutex<Option<Launch>>);
fn launch(mut args: impl Iterator<Item = String>) -> Option<Launch> {
    let first = args.next()?;
    let lower = first.to_ascii_lowercase();
    let explicit = matches!(lower.as_str(), "/select," | "/select" | "--select")
        || lower.starts_with("/select,");
    let raw = if explicit {
        if lower.starts_with("/select,") && first.len() > 8 {
            first[8..].to_string()
        } else {
            args.next()?
        }
    } else {
        first
    };
    let path = destination(Some(raw))?;
    let p = std::path::Path::new(&path);
    if explicit || p.is_file() {
        return Some(Launch {
            folder: p.parent()?.to_str()?.to_owned(),
            select: path,
        });
    }
    Some(Launch {
        folder: path,
        select: String::new(),
    })
}
#[tauri::command]
async fn map_drive(window: tauri::WebviewWindow) -> Result<(), String> {
    #[link(name = "mpr")]
    extern "system" {
        fn WNetConnectionDialog(hwnd: isize, kind: u32) -> u32;
    }
    let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    tauri::async_runtime::spawn_blocking(move || {
        let result = unsafe { WNetConnectionDialog(hwnd, 1) };
        match result {
            0 | u32::MAX | 1223 => Ok(()),
            code => Err(std::io::Error::from_raw_os_error(code as i32).to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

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
fn take_destination(pending: tauri::State<'_, Pending>) -> Option<Launch> {
    pending.0.lock().unwrap().take()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_arguments() {
        for args in [
            vec![r"/select,C:\Test\a b.txt"],
            vec!["--select", r"C:\Test\a b.txt"],
        ] {
            let result = launch(args.into_iter().map(String::from)).unwrap();
            assert_eq!(result.folder, r"C:\Test");
            assert_eq!(result.select, r"C:\Test\a b.txt");
        }
    }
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
        .manage(Pending(Mutex::new(launch(std::env::args().skip(1)))))
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if let Some(path) = launch(args.into_iter().skip(1)) {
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
            convert::convert_image,
            convert::save_converted,
            convert::compress_zip,
            preview::preview,
            preview::thumbnail,
            preview::office_bytes,
            vault::view_document,
            preview::allow_media,
            vault::lock_folder,
            vault::unlock_folder,
            shell::start_drag,
            shell::open_with,
            vault::master_configured,
            vault::set_master,
            vault::view_vault,
            vault::view_entry,
            vault::close_vault,
            files::places,
            files::list,
            files::recent,
            files::open_path,
            files::reveal,
            files::mkdir,
            files::rename,
            files::transfer,
            files::inspect_dirs,
            files::recycle,
            engine::scan,
            engine::cancel_scan,
            engine::invalidate_index,
            take_destination,
            map_drive,
            integration::set_integration,
            integration::integration_status,
            engine::status,
            engine::search,
            engine::storage
        ])
        .run(tauri::generate_context!())
        .expect("Could not start Orbit");
}
