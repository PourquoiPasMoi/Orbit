//! Local, bounded previews. SVG/HTML and other active content are never rendered.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use image::{ImageFormat, ImageReader, Limits};
use serde::Serialize;
use std::{
    collections::VecDeque,
    fs::{self, File, Metadata, OpenOptions},
    io::{Cursor, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf, Prefix},
    sync::{Mutex, OnceLock},
    time::SystemTime,
};

const MAX_SOURCE: u64 = 16 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_000_000;
const TEXT_LIMIT: usize = 64 * 1024;
const FOLDER_LIMIT: usize = 128;
const REPARSE: u32 = 0x400;
static DECODE: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
pub struct PreviewEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

#[derive(Serialize)]
pub struct Preview {
    pub kind: &'static str,
    pub name: String,
    pub size: u64,
    pub mime: Option<&'static str>,
    pub data: Option<String>,
    pub entries: Vec<PreviewEntry>,
    pub truncated: bool,
}

struct Cached {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
    data: String,
}
static CACHE: OnceLock<Mutex<VecDeque<Cached>>> = OnceLock::new();

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn inspect(value: &str) -> Result<(PathBuf, Metadata), String> {
    let path = PathBuf::from(value);
    // Exclude device namespaces, alternate data streams and ambiguous relative paths.
    let prefix = match path.components().next() {
        Some(Component::Prefix(p)) => p.kind(),
        _ => return Err("Choose an absolute file or folder path".into()),
    };
    if !path.is_absolute()
        || !matches!(
            prefix,
            Prefix::Disk(_)
                | Prefix::VerbatimDisk(_)
                | Prefix::UNC(_, _)
                | Prefix::VerbatimUNC(_, _)
        )
        || path.components().any(|c| {
            matches!(c, Component::ParentDir | Component::CurDir)
                || matches!(c, Component::Normal(name) if name.to_string_lossy().contains(':'))
        })
    {
        return Err("Unsupported preview path".into());
    }
    for ancestor in path.ancestors() {
        let metadata = fs::symlink_metadata(ancestor).map_err(error)?;
        if metadata.file_attributes() & REPARSE != 0 {
            return Err("Previews do not follow symbolic links or junctions".into());
        }
    }
    let metadata = fs::symlink_metadata(&path).map_err(error)?;
    Ok((path, metadata))
}

fn open_file(path: &Path) -> Result<File, String> {
    // OPEN_REPARSE_POINT also rejects a final component replaced since inspect().
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(0x00200000)
        .open(path)
        .map_err(error)?;
    let metadata = file.metadata().map_err(error)?;
    if !metadata.is_file() || metadata.file_attributes() & REPARSE != 0 {
        return Err("Unsupported preview file".into());
    }
    Ok(file)
}

fn image_data(path: &Path, width: u32, height: u32) -> Result<String, String> {
    // Bound concurrent decoding as well as each individual decoder's allocation.
    let _guard = DECODE.lock().map_err(error)?;
    let file = open_file(path)?;
    if file.metadata().map_err(error)?.len() > MAX_SOURCE {
        return Err("Image exceeds the 16 MiB preview limit".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() as u64 > MAX_SOURCE {
        return Err("Image exceeds the 16 MiB preview limit".into());
    }
    image_bytes(&bytes, width, height)
}
pub fn image_bytes(bytes: &[u8], width: u32, height: u32) -> Result<String, String> {
    let format = image::guess_format(bytes).map_err(error)?;
    if !matches!(
        format,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::Gif
            | ImageFormat::WebP
            | ImageFormat::Bmp
            | ImageFormat::Ico
    ) {
        return Err("This image format has no preview".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_000);
    limits.max_image_height = Some(16_000);
    limits.max_alloc = Some(64 * 1024 * 1024);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits.clone());
    let (w, h) = reader.into_dimensions().map_err(error)?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err("Image exceeds the 16 megapixel preview limit".into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let image = reader.decode().map_err(error)?.thumbnail(width, height);
    let mut output = Cursor::new(Vec::new());
    image
        .write_to(&mut output, ImageFormat::Png)
        .map_err(error)?;
    Ok(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(output.into_inner())
    ))
}

fn thumbnail_sync(value: &str) -> Result<String, String> {
    let (path, metadata) = inspect(value)?;
    if !metadata.is_file() {
        return Err("Only files have image thumbnails".into());
    }
    let modified = metadata.modified().ok();
    let cache = CACHE.get_or_init(|| Mutex::new(VecDeque::new()));
    if let Some(hit) =
        cache.lock().map_err(error)?.iter().find(|item| {
            item.path == path && item.size == metadata.len() && item.modified == modified
        })
    {
        return Ok(hit.data.clone());
    }
    let data = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        let icon = crate::shell::exe_icon(&path)?;
        let mut out = Cursor::new(Vec::new());
        icon.write_to(&mut out, ImageFormat::Png).map_err(error)?;
        format!(
            "data:image/png;base64,{}",
            STANDARD.encode(out.into_inner())
        )
    } else {
        image_data(&path, 256, 256)?
    };
    let mut cache = cache.lock().map_err(error)?;
    if cache.len() >= 64 {
        cache.pop_front();
    }
    cache.push_back(Cached {
        path,
        size: metadata.len(),
        modified,
        data: data.clone(),
    });
    Ok(data)
}

fn preview_sync(value: &str) -> Result<Preview, String> {
    let (path, metadata) = inspect(value)?;
    let mut result = Preview {
        kind: "unsupported",
        name: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
        size: if metadata.is_file() {
            metadata.len()
        } else {
            0
        },
        mime: None,
        data: None,
        entries: Vec::new(),
        truncated: false,
    };
    if metadata.is_dir() {
        result.kind = "folder";
        // Limit entries examined, including unreadable/reparse entries; never recurse.
        for (index, entry) in fs::read_dir(&path).map_err(error)?.enumerate() {
            if index >= FOLDER_LIMIT {
                result.truncated = true;
                break;
            }
            let Ok(entry) = entry else { continue };
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.file_attributes() & REPARSE != 0 {
                continue;
            }
            result.entries.push(PreviewEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                size: if meta.is_file() { meta.len() } else { 0 },
                is_dir: meta.is_dir(),
            });
        }
        result
            .entries
            .sort_by_cached_key(|item| (!item.is_dir, item.name.to_lowercase()));
        return Ok(result);
    }
    if !metadata.is_file() {
        return Ok(result);
    }
    let extension = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico"
    ) {
        result.data = Some(image_data(&path, 1400, 1000)?);
        result.kind = "image";
        result.mime = Some("image/png");
    } else if matches!(
        extension.as_str(),
        "txt"
            | "md"
            | "markdown"
            | "csv"
            | "tsv"
            | "json"
            | "jsonl"
            | "log"
            | "xml"
            | "html"
            | "htm"
            | "svg"
            | "css"
            | "js"
            | "jsx"
            | "ts"
            | "tsx"
            | "rs"
            | "py"
            | "toml"
            | "yaml"
            | "yml"
            | "ini"
            | "cfg"
            | "sql"
            | "sh"
            | "ps1"
            | "bat"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "java"
            | "go"
            | "rb"
    ) {
        let mut bytes = Vec::new();
        open_file(&path)?
            .take((TEXT_LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(error)?;
        result.truncated = bytes.len() > TEXT_LIMIT;
        bytes.truncate(TEXT_LIMIT);
        // A truncated UTF-8 sequence is expected at the boundary; invalid interior
        // bytes and NUL-containing binary data are not treated as text.
        let text = match std::str::from_utf8(&bytes) {
            Ok(text) => text,
            Err(e) if result.truncated && e.error_len().is_none() => {
                std::str::from_utf8(&bytes[..e.valid_up_to()]).map_err(error)?
            }
            Err(_) => return Ok(result),
        };
        if !text.contains('\0') {
            result.kind = "text";
            result.mime = Some("text/plain");
            result.data = Some(text.trim_start_matches('\u{feff}').into());
        }
    }
    Ok(result)
}

fn office_bytes_sync(path: &str) -> Result<Vec<u8>, String> {
    let (p, meta) = inspect(path)?;
    let ext = p
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if !meta.is_file() || !matches!(ext.as_str(), "doc" | "docx" | "xls" | "xlsx" | "csv") {
        return Err("Unsupported document".to_string());
    }
    let mut bytes = Vec::new();
    if meta.len() > MAX_SOURCE {
        return Err("Document preview limit is 16 MiB".into());
    }
    open_file(&p)?
        .take(MAX_SOURCE + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() as u64 > MAX_SOURCE {
        return Err("Document preview limit is 16 MiB".into());
    }
    Ok(bytes)
}

#[tauri::command]
pub async fn office_bytes(path: String) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        office_bytes_sync(&path).map(tauri::ipc::Response::new)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
pub async fn thumbnail(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || thumbnail_sync(&path))
        .await
        .map_err(error)?
}

#[tauri::command]
pub async fn preview(path: String) -> Result<Preview, String> {
    tauri::async_runtime::spawn_blocking(move || preview_sync(&path))
        .await
        .map_err(error)?
}

#[tauri::command]
pub async fn allow_media(app: tauri::AppHandle, path: String) -> Result<(), String> {
    use tauri::Manager;
    let (p, meta) = inspect(&path)?;
    let ext = p
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if !meta.is_file()
        || !matches!(
            ext.as_str(),
            "mp4" | "m4v" | "mov" | "webm" | "mp3" | "m4a" | "ogg" | "wav" | "flac" | "aac" | "pdf"
        )
        || (ext == "pdf" && meta.len() > 64 * 1024 * 1024)
    {
        return Err("Preview unavailable for this format or size".into());
    }
    app.asset_protocol_scope().allow_file(p).map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "orbit-preview-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn bounded_images_and_invalid_media() {
        let temp = Temp::new();
        let path = temp.path("test.png");
        image::RgbImage::new(400, 200).save(&path).unwrap();
        let data = thumbnail_sync(path.to_str().unwrap()).unwrap();
        let bytes = STANDARD
            .decode(data.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let image = image::load_from_memory(&bytes).unwrap();
        assert_eq!((image.width(), image.height()), (256, 128));
        fs::write(&path, b"invalid image").unwrap();
        assert!(thumbnail_sync(path.to_str().unwrap()).is_err());
        let file = File::create(&path).unwrap();
        file.set_len(MAX_SOURCE + 1).unwrap();
        assert!(thumbnail_sync(path.to_str().unwrap()).is_err());
        assert!(inspect("relative.txt").is_err());
    }
    #[test]
    fn bounded_plain_text_and_folders() {
        let temp = Temp::new();
        let path = temp.path("text.html");
        fs::write(&path, "<script>alert(1)</script>").unwrap();
        let preview = preview_sync(path.to_str().unwrap()).unwrap();
        assert_eq!(preview.kind, "text");
        assert_eq!(preview.mime, Some("text/plain"));
        fs::write(&path, vec![b'a'; TEXT_LIMIT + 20]).unwrap();
        let preview = preview_sync(path.to_str().unwrap()).unwrap();
        assert!(preview.truncated);
        assert_eq!(preview.data.unwrap().len(), TEXT_LIMIT);
        fs::write(&path, b"binary\0data").unwrap();
        assert_eq!(
            preview_sync(path.to_str().unwrap()).unwrap().kind,
            "unsupported"
        );
        for i in 0..FOLDER_LIMIT + 1 {
            fs::write(temp.path(&format!("entry-{i}")), b"abc").unwrap();
        }
        let preview = preview_sync(temp.0.to_str().unwrap()).unwrap();
        assert!(preview.truncated);
        assert_eq!(preview.entries.len(), FOLDER_LIMIT);
        assert!(preview.entries.iter().all(|entry| entry.size > 0));
    }
    #[test]
    fn bounded_office_documents() {
        let temp = Temp::new();
        for ext in ["doc", "docx", "xls", "xlsx", "CSV"] {
            let path = temp.path(&format!("sample.{ext}"));
            fs::write(&path, b"sample-bytes").unwrap();
            assert_eq!(
                office_bytes_sync(path.to_str().unwrap()).unwrap(),
                b"sample-bytes"
            );
        }
        let txt = temp.path("note.txt");
        fs::write(&txt, b"plain").unwrap();
        assert!(office_bytes_sync(txt.to_str().unwrap()).is_err());
        let big = temp.path("huge.xlsx");
        let file = File::create(&big).unwrap();
        file.set_len(MAX_SOURCE + 1).unwrap();
        assert!(office_bytes_sync(big.to_str().unwrap()).is_err());
        assert!(office_bytes_sync("relative.docx").is_err());
    }
}
