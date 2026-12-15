use crate::Entry;
use serde::Serialize;
use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

#[derive(Serialize)]
pub struct Drive {
    pub name: String,
    pub path: String,
    pub total: u64,
    pub free: u64,
}
#[derive(Serialize)]
pub struct Places {
    pub drives: Vec<Drive>,
    pub folders: Vec<Entry>,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn link(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & 0x400 != 0
}
fn inspect(path: &Path) -> Result<fs::Metadata, String> {
    // Check every ancestor: junctions and other reparse points must not be followed.
    for ancestor in path.ancestors() {
        let meta = fs::symlink_metadata(ancestor).map_err(err)?;
        if link(&meta) {
            return Err("Symbolic links and junctions are not supported for this operation".into());
        }
    }
    fs::symlink_metadata(path).map_err(err)
}
fn absolute(path: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(path);
    if !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err("Choose an absolute path without parent directory components".into());
    }
    Ok(p)
}
fn entry(path: &Path, meta: &fs::Metadata) -> Entry {
    Entry {
        name: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
        path: path.to_string_lossy().into_owned(),
        dir: meta.is_dir(),
        size: if meta.is_file() { meta.len() } else { 0 },
        modified: meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|t| t.as_secs())
            .unwrap_or(0),
    }
}
fn child(parent: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
        || name == "."
        || name == ".."
    {
        return Err("Enter a valid file or folder name".into());
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
    {
        return Err("That name is reserved by Windows".into());
    }
    Ok(parent.join(name))
}
fn absent(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err("The destination already exists; nothing was overwritten".into()),
        Err(e) => Err(err(e)),
    }
}

#[tauri::command]
pub async fn places() -> Result<Places, String> {
    blocking(|| {
        use windows_sys::Win32::Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        };
        let mask = unsafe { GetLogicalDrives() };
        let mut drives = Vec::new();
        for i in 0..26 {
            if mask & (1 << i) != 0 {
                let path = format!("{}:\\", (b'A' + i) as char);
                let wide: Vec<u16> = std::ffi::OsStr::new(&path)
                    .encode_wide()
                    .chain(Some(0))
                    .collect();
                let (mut available, mut total, mut free) = (0, 0, 0);
                if unsafe {
                    GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free)
                } == 0
                {
                    continue;
                }
                let mut label = [0u16; 261];
                unsafe {
                    GetVolumeInformationW(
                        wide.as_ptr(),
                        label.as_mut_ptr(),
                        label.len() as u32,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        0,
                    );
                }
                let length = label.iter().position(|&c| c == 0).unwrap_or(label.len());
                let label = if length > 0 {
                    String::from_utf16_lossy(&label[..length])
                } else {
                    match unsafe { GetDriveTypeW(wide.as_ptr()) } {
                        4 => "Network drive",
                        2 => "Removable drive",
                        5 => "Disc",
                        _ => "Local disk",
                    }
                    .into()
                };
                drives.push(Drive {
                    name: format!("{label} ({}:)", (b'A' + i) as char),
                    path,
                    total,
                    free: available,
                });
            }
        }
        let mut folders = Vec::new();
        for (name, path) in [
            ("Home", dirs::home_dir()),
            ("Desktop", dirs::desktop_dir()),
            ("Documents", dirs::document_dir()),
            ("Downloads", dirs::download_dir()),
            ("Pictures", dirs::picture_dir()),
            ("Music", dirs::audio_dir()),
            ("Videos", dirs::video_dir()),
        ] {
            if let Some(path) = path {
                if let Ok(meta) = inspect(&path) {
                    let mut item = entry(&path, &meta);
                    item.name = name.into();
                    folders.push(item);
                }
            }
        }
        Ok(Places { drives, folders })
    })
    .await
}
#[tauri::command]
pub async fn list(path: String, hidden: bool) -> Result<Vec<Entry>, String> {
    blocking(move || {
        let path = absolute(&path)?;
        inspect(&path)?;
        let mut result = Vec::new();
        for item in fs::read_dir(path).map_err(err)? {
            let item = item.map_err(err)?;
            // Unreadable individual entries do not prevent browsing the folder.
            if let Ok(meta) = item.metadata() {
                if link(&meta) || (!hidden && meta.file_attributes() & 0x2 != 0) {
                    continue;
                }
                result.push(entry(&item.path(), &meta));
            }
        }
        result.sort_by_cached_key(|a| (!a.dir, a.name.to_lowercase()));
        Ok(result)
    })
    .await
}
#[tauri::command]
pub async fn recent() -> Result<Vec<Entry>, String> {
    blocking(|| {
        let mut result = Vec::new();
        for root in [
            dirs::document_dir(),
            dirs::download_dir(),
            dirs::desktop_dir(),
            dirs::picture_dir(),
        ]
        .into_iter()
        .flatten()
        {
            if inspect(&root).is_err() {
                continue;
            }
            if let Ok(items) = fs::read_dir(root) {
                for item in items.flatten() {
                    if let Ok(meta) = item.metadata() {
                        if meta.is_file() && !link(&meta) && meta.file_attributes() & 0x2 == 0 {
                            result.push(entry(&item.path(), &meta));
                        }
                    }
                }
            }
        }
        result.sort_by_key(|a| std::cmp::Reverse(a.modified));
        result.dedup_by(|a, b| a.path == b.path);
        result.truncate(100);
        Ok(result)
    })
    .await
}
#[tauri::command]
pub async fn open_path(path: String) -> Result<(), String> {
    blocking(move || {
        let path = absolute(&path)?;
        inspect(&path)?;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                std::ptr::null(),
                wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if result as isize <= 32 {
            Err("Windows could not open this item".into())
        } else {
            Ok(())
        }
    })
    .await
}
#[tauri::command]
pub async fn reveal(path: String) -> Result<(), String> {
    blocking(move || {
        let path = absolute(&path)?;
        inspect(&path)?;
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .map_err(err)?;
        Ok(())
    })
    .await
}
#[tauri::command]
pub async fn rename(path: String, name: String) -> Result<(), String> {
    blocking(move || {
        let path = absolute(&path)?;
        inspect(&path)?;
        let parent = path.parent().ok_or("Cannot rename a drive root")?;
        let destination = child(parent, &name)?;
        absent(&destination)?;
        move_item(&path, &destination)
    })
    .await
}
#[tauri::command]
pub async fn mkdir(path: String, name: String) -> Result<(), String> {
    blocking(move || {
        let path = absolute(&path)?;
        inspect(&path)?;
        fs::create_dir(child(&path, &name)?).map_err(err)
    })
    .await
}
fn copy_tree(source: &Path, destination: &Path) -> Result<(), String> {
    let meta = inspect(source)?;
    if meta.is_dir() {
        fs::create_dir(destination).map_err(err)?;
        for item in fs::read_dir(source).map_err(err)? {
            let item = item.map_err(err)?;
            copy_tree(&item.path(), &destination.join(item.file_name()))?;
        }
    } else if meta.is_file() {
        let mut input = fs::File::open(source).map_err(err)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(err)?;
        io::copy(&mut input, &mut output).map_err(err)?;
        output.sync_all().map_err(err)?;
    } else {
        return Err("Unsupported file type".into());
    }
    Ok(())
}
fn move_item(source: &Path, destination: &Path) -> Result<(), String> {
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::MoveFileW(source.as_ptr(), destination.as_ptr())
    } == 0
    {
        Err(err(io::Error::last_os_error()))
    } else {
        Ok(())
    }
}
fn transfer_sync(paths: Vec<String>, destination: String, cut: bool) -> Result<(), String> {
    let destination = absolute(&destination)?;
    if !inspect(&destination)?.is_dir() {
        return Err("Destination must be a folder".into());
    }
    let mut operations = Vec::new();
    for source in paths {
        let source = absolute(&source)?;
        inspect(&source)?;
        let target = destination.join(source.file_name().ok_or("Cannot transfer a drive root")?);
        absent(&target)?;
        let canonical_source = fs::canonicalize(&source).map_err(err)?;
        let canonical_destination = fs::canonicalize(&destination).map_err(err)?;
        let from = canonical_source.to_string_lossy().to_lowercase();
        let to = canonical_destination.to_string_lossy().to_lowercase();
        if Path::new(&to).starts_with(&from) {
            return Err("Cannot transfer a folder into itself".into());
        }
        if operations.iter().any(|(_, p)| p == &target) {
            return Err("Selected items have duplicate names".into());
        }
        operations.push((source, target));
    }
    for (source, target) in operations {
        if cut {
            move_item(&source, &target).map_err(|e| format!("Move failed: {e}. Cross-drive moves are not supported; copy first, then recycle the originals. Earlier items may have moved."))?;
        } else {
            copy_tree(&source, &target).map_err(|e| {
                format!("Copy failed: {e}. A partial copy may remain; originals are unchanged.")
            })?;
        }
    }
    Ok(())
}
#[tauri::command]
pub async fn transfer(paths: Vec<String>, destination: String, cut: bool) -> Result<(), String> {
    blocking(move || transfer_sync(paths, destination, cut)).await
}
#[tauri::command]
pub async fn inspect_dirs(paths: Vec<String>) -> Result<Vec<Entry>, String> {
    blocking(move || Ok(inspect_dirs_sync(paths))).await
}
fn inspect_dirs_sync(paths: Vec<String>) -> Vec<Entry> {
    paths
        .into_iter()
        .filter_map(|raw| {
            let p = absolute(&raw).ok()?;
            p.parent()?;
            let meta = fs::metadata(&p).ok()?;
            meta.is_dir().then(|| entry(&p, &meta))
        })
        .collect()
}
#[tauri::command]
pub async fn recycle(paths: Vec<String>) -> Result<(), String> {
    blocking(move || {
        let paths: Vec<PathBuf> = paths
            .iter()
            .map(|p| absolute(p))
            .collect::<Result<_, _>>()?;
        for path in &paths {
            inspect(path)?;
            if path.parent().is_none() {
                return Err("Cannot recycle a drive root".into());
            }
        }
        trash::delete_all(paths).map_err(err)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_copy_safety() {
        let root = std::env::temp_dir().join(format!(
            "explorer-files-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        assert!(child(&root, "../escape").is_err());
        assert!(child(&root, "CON.txt").is_err());
        let source = root.join("source");
        let target = root.join("target");
        fs::write(&source, b"original").unwrap();
        fs::write(&target, b"keep").unwrap();
        assert!(copy_tree(&source, &target).is_err());
        assert!(move_item(&source, &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        let folder = root.join("folder");
        fs::create_dir(&folder).unwrap();
        transfer_sync(
            vec![source.to_string_lossy().into_owned()],
            folder.to_string_lossy().into_owned(),
            false,
        )
        .unwrap();
        assert_eq!(fs::read(folder.join("source")).unwrap(), b"original");
        assert!(source.exists());
        assert!(transfer_sync(
            vec![folder.to_string_lossy().into_owned()],
            folder.to_string_lossy().into_owned(),
            false
        )
        .is_err());
        let other = root.join("renamed");
        move_item(&source, &other).unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read(other).unwrap(), b"original");
        let dirs = inspect_dirs_sync(vec![
            folder.to_string_lossy().into_owned(),
            root.join("renamed").to_string_lossy().into_owned(),
            "relative".into(),
        ]);
        assert_eq!(dirs.len(), 1);
        assert_eq!(dirs[0].path, folder.to_string_lossy());
        fs::remove_dir_all(root).unwrap();
    }
}
