//! Versioned, bounded, independently authenticated frames. Never retire input before
//! a complete authenticated read-back and byte comparison with held source handles.
use argon2::{Algorithm, Argon2, Params, Version};
use bincode::Options;
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::os::windows::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::{FILETIME, INVALID_HANDLE_VALUE},
    Storage::FileSystem::*,
};
use zeroize::Zeroizing;

static ACTIVE: Mutex<()> = Mutex::new(());
const MAGIC: &[u8; 8] = b"ORBVLT01";
const CHUNK: usize = 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
type R<T> = Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn absent(p: &Path) -> R<()> {
    match fs::symlink_metadata(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err("Destination exists; nothing was overwritten".into()),
        Err(e) => Err(err(e)),
    }
}
fn safe_name(s: &str) -> bool {
    if s.is_empty()
        || s.ends_with([' ', '.'])
        || s.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
        || s == "."
        || s == ".."
    {
        return false;
    }
    let stem = s.split('.').next().unwrap_or("").to_uppercase();
    !["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}
fn checked_path(s: &str) -> R<PathBuf> {
    let p = PathBuf::from(s);
    if !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        || s.starts_with(r"\\")
    {
        return Err("Choose an ordinary absolute local path".into());
    }
    for a in p.ancestors() {
        if fs::symlink_metadata(a).map_err(err)?.file_attributes() & 0x400 != 0 {
            return Err("Links and reparse points are unsupported".into());
        }
    }
    if p.components().count() < 4 {
        return Err("Drive roots and broad top-level folders cannot be vaulted".into());
    }
    let lower = s.to_lowercase();
    for root in [
        std::env::var_os("WINDIR"),
        std::env::var_os("ProgramFiles"),
        std::env::var_os("ProgramFiles(x86)"),
        std::env::var_os("ProgramData"),
    ]
    .into_iter()
    .flatten()
    {
        let root = root.to_string_lossy().to_lowercase();
        if lower == root || lower.starts_with(&(root + "\\")) {
            return Err("System folders cannot be vaulted".into());
        }
    }
    if let Some(home) = dirs::home_dir() {
        if home.to_string_lossy().eq_ignore_ascii_case(s) {
            return Err("The entire user profile cannot be vaulted".into());
        }
    }
    for broad in [
        dirs::desktop_dir(),
        dirs::document_dir(),
        dirs::download_dir(),
        dirs::picture_dir(),
        dirs::audio_dir(),
        dirs::video_dir(),
    ]
    .into_iter()
    .flatten()
    {
        if broad.to_string_lossy().eq_ignore_ascii_case(s) {
            return Err(
                "Choose a folder inside this library, rather than the entire library".into(),
            );
        }
    }
    if !p
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(safe_name)
    {
        return Err("Unsupported folder name".into());
    }
    Ok(p)
}
fn held(p: &Path, delete: bool) -> R<File> {
    OpenOptions::new()
        .access_mode(0x80000000 | if delete { 0x10000 } else { 0 })
        .share_mode(1)
        .custom_flags(0x02000000 | 0x00200000)
        .open(p)
        .map_err(err)
}
fn inspect(p: &Path, f: &File) -> R<fs::Metadata> {
    let m = f.metadata().map_err(err)?;
    // Fail closed on metadata this format cannot faithfully represent (cloud,
    // EFS, compression, sparse files, read-only, hidden/system, reparse points).
    if m.file_attributes() & !(0x10 | 0x20 | 0x80) != 0 || !(m.is_dir() || m.is_file()) {
        return Err("Unsupported file attributes; original retained".into());
    }
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    if m.is_file() && info.nNumberOfLinks != 1 {
        return Err("Hard-linked files are unsupported".into());
    }
    let mut data: WIN32_FIND_STREAM_DATA = unsafe { std::mem::zeroed() };
    let h = unsafe {
        FindFirstStreamW(
            wide(p).as_ptr(),
            FindStreamInfoStandard,
            &mut data as *mut _ as _,
            0,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        // Directories may have no streams, reported as ERROR_HANDLE_EOF.
        if std::io::Error::last_os_error().raw_os_error() != Some(38) {
            return Err("Cannot verify alternate data streams".into());
        }
    } else {
        let result: R<()> = (|| {
            loop {
                let n = data
                    .cStreamName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(data.cStreamName.len());
                if String::from_utf16_lossy(&data.cStreamName[..n]) != "::$DATA" {
                    return Err("Alternate data streams are unsupported".into());
                }
                if unsafe { FindNextStreamW(h, &mut data as *mut _ as _) } == 0 {
                    if std::io::Error::last_os_error().raw_os_error() != Some(38) {
                        return Err("Cannot enumerate data streams".into());
                    }
                    break;
                }
            }
            Ok(())
        })();
        unsafe { FindClose(h) };
        result?;
    }
    Ok(m)
}
#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Item {
    name: String,
    dir: bool,
    size: u64,
    created: u64,
    accessed: u64,
    modified: u64,
    security: Vec<u8>,
}

#[link(name = "ntdll")]
extern "system" {
    fn RtlValidRelativeSecurityDescriptor(descriptor: *const u8, len: u32, required: u32) -> u8;
}
#[link(name = "advapi32")]
extern "system" {
    fn GetFileSecurityW(
        path: *const u16,
        info: u32,
        descriptor: *mut u8,
        size: u32,
        needed: *mut u32,
    ) -> i32;
    fn SetFileSecurityW(path: *const u16, info: u32, descriptor: *const u8) -> i32;
    fn GetSecurityDescriptorControl(
        descriptor: *const u8,
        control: *mut u16,
        revision: *mut u32,
    ) -> i32;
}
fn security(path: &Path) -> R<Vec<u8>> {
    let path = wide(path);
    let mut needed = 0;
    unsafe {
        GetFileSecurityW(path.as_ptr(), 7, std::ptr::null_mut(), 0, &mut needed);
    }
    if needed == 0 || needed > 65536 {
        return Err("Cannot preserve folder security metadata".into());
    }
    let mut descriptor = vec![0; needed as usize];
    if unsafe {
        GetFileSecurityW(
            path.as_ptr(),
            7,
            descriptor.as_mut_ptr(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err("Cannot read file security metadata".into());
    }
    Ok(descriptor)
}
fn restore_security(path: &Path, descriptor: &[u8]) -> R<()> {
    // These bytes have already passed authentication. Still validate the native
    // self-relative descriptor before passing it to Windows.
    if descriptor.len() < 20
        || descriptor.len() > 65536
        || unsafe {
            RtlValidRelativeSecurityDescriptor(descriptor.as_ptr(), descriptor.len() as u32, 7)
        } == 0
    {
        return Err("Invalid security descriptor".into());
    }
    let mut control = 0;
    let mut revision = 0;
    if unsafe { GetSecurityDescriptorControl(descriptor.as_ptr(), &mut control, &mut revision) }
        == 0
    {
        return Err("Invalid security descriptor control".into());
    }
    let protection = if control & 0x1000 != 0 {
        0x80000000
    } else {
        0x20000000
    };
    if unsafe { SetFileSecurityW(wide(path).as_ptr(), 7 | protection, descriptor.as_ptr()) } == 0 {
        return Err("Cannot restore original access permissions; encrypted vault retained".into());
    }
    Ok(())
}
struct Source {
    item: Item,
    file: File,
}
fn inventory(root: &Path, path: &Path, result: &mut Vec<Source>) -> R<()> {
    if result.len() >= MAX_ENTRIES {
        return Err("Too many entries for one vault".into());
    }
    let f = held(path, true)?;
    let m = inspect(path, &f)?;
    let name = path
        .strip_prefix(root)
        .map_err(err)?
        .components()
        .map(|c| {
            c.as_os_str()
                .to_str()
                .ok_or("Non-Unicode names are unsupported")
        })
        .collect::<Result<Vec<_>, _>>()?
        .join("/");
    if !name.is_empty() && !name.split('/').all(safe_name) {
        return Err("Unsupported entry name".into());
    }
    let dir = m.is_dir();
    result.push(Source {
        item: Item {
            name,
            dir,
            size: if dir { 0 } else { m.len() },
            created: m.creation_time(),
            accessed: m.last_access_time(),
            modified: m.last_write_time(),
            security: security(path)?,
        },
        file: f,
    });
    if dir {
        let mut children = fs::read_dir(path)
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        children.sort_by_key(|e| e.file_name());
        for e in children {
            inventory(root, &e.path(), result)?;
        }
    }
    Ok(())
}
struct Crypto {
    cipher: XChaCha20Poly1305,
    header: [u8; 40],
    counter: u64,
}
impl Crypto {
    fn new(pass: &str, header: [u8; 40]) -> R<Self> {
        let params = Params::new(65536, 3, 1, Some(32)).map_err(err)?;
        let mut key = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(pass.as_bytes(), &header[8..24], &mut *key)
            .map_err(err)?;
        Ok(Self {
            cipher: XChaCha20Poly1305::new_from_slice(&*key).map_err(err)?,
            header,
            counter: 0,
        })
    }
    fn nonce(&mut self) -> R<[u8; 24]> {
        let mut n = [0; 24];
        n[..16].copy_from_slice(&self.header[24..]);
        n[16..].copy_from_slice(&self.counter.to_le_bytes());
        self.counter = self.counter.checked_add(1).ok_or("Vault frame limit")?;
        Ok(n)
    }
    fn write(&mut self, f: &mut File, plain: &[u8]) -> R<()> {
        let nonce = self.nonce()?;
        let c = self
            .cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plain,
                    aad: &self.header,
                },
            )
            .map_err(|_| "Encryption failed")?;
        f.write_all(&(c.len() as u32).to_le_bytes()).map_err(err)?;
        f.write_all(&c).map_err(err)
    }
    fn read(&mut self, f: &mut File) -> R<Zeroizing<Vec<u8>>> {
        let mut len = [0; 4];
        f.read_exact(&mut len).map_err(|_| "Vault is truncated")?;
        let len = u32::from_le_bytes(len) as usize;
        if !(17..=CHUNK + 17).contains(&len) {
            return Err("Invalid vault frame".into());
        }
        let mut c = vec![0; len];
        f.read_exact(&mut c).map_err(|_| "Vault is truncated")?;
        let nonce = self.nonce()?;
        self.cipher
            .decrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &c,
                    aad: &self.header,
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| "Incorrect passcode or damaged vault".into())
    }
}
fn encode(item: &Item) -> R<Vec<u8>> {
    bincode::DefaultOptions::new()
        .with_limit(CHUNK as u64)
        .serialize(item)
        .map_err(err)
}
fn decode(bytes: &[u8]) -> R<Item> {
    bincode::DefaultOptions::new()
        .with_limit(CHUNK as u64)
        .reject_trailing_bytes()
        .deserialize(bytes)
        .map_err(err)
}
fn reader(f: &mut File, pass: &str) -> R<Crypto> {
    f.seek(SeekFrom::Start(0)).map_err(err)?;
    let mut h = [0; 40];
    f.read_exact(&mut h).map_err(|_| "Invalid vault header")?;
    if &h[..8] != MAGIC {
        return Err("Unsupported vault version".into());
    }
    Crypto::new(pass, h)
}
fn write_archive(f: &mut File, sources: &mut [Source], pass: &str) -> R<()> {
    let mut h = [0; 40];
    h[..8].copy_from_slice(MAGIC);
    OsRng.try_fill_bytes(&mut h[8..]).map_err(err)?;
    f.write_all(&h).map_err(err)?;
    let mut c = Crypto::new(pass, h)?;
    let mut buf = Zeroizing::new(vec![0; CHUNK]);
    for s in sources {
        let mut entry = vec![1];
        entry.extend(encode(&s.item)?);
        c.write(f, &entry)?;
        if !s.item.dir {
            s.file.seek(SeekFrom::Start(0)).map_err(err)?;
            let mut remaining = s.item.size;
            while remaining > 0 {
                let n = remaining.min((CHUNK - 1) as u64) as usize;
                buf[0] = 2;
                s.file.read_exact(&mut buf[1..n + 1]).map_err(err)?;
                c.write(f, &buf[..n + 1])?;
                remaining -= n as u64;
            }
            c.write(f, &[3])?;
        }
    }
    c.write(f, &[4])?;
    f.sync_all().map_err(err)
}
// Check complete framing, membership, sizes and source bytes, or extract to a
// fresh staging directory. Authenticated EOF and physical EOF are mandatory.
fn read_archive(
    f: &mut File,
    pass: &str,
    sources: Option<&mut [Source]>,
    output: Option<&Path>,
) -> R<Vec<Item>> {
    read_indexed(f, pass, sources, output, None)
}
fn read_indexed(
    f: &mut File,
    pass: &str,
    mut sources: Option<&mut [Source]>,
    output: Option<&Path>,
    mut positions: Option<&mut Vec<(u64, u64)>>,
) -> R<Vec<Item>> {
    let mut c = reader(f, pass)?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut dirs = HashSet::new();
    loop {
        let frame = c.read(f)?;
        if frame.as_slice() == [4] {
            break;
        }
        if frame.first() != Some(&1) {
            return Err("Invalid entry frame".into());
        }
        let item = decode(&frame[1..])?;
        if items.len() >= MAX_ENTRIES
            || item.name.len() > 32767
            || (items.is_empty() && (!item.name.is_empty() || !item.dir))
            || (!items.is_empty() && (item.name.is_empty() || !item.name.split('/').all(safe_name)))
            || !seen.insert(item.name.to_lowercase())
        {
            return Err("Unsafe or duplicate vault entry".into());
        }
        if item.dir && item.size != 0 {
            return Err("Invalid directory size".into());
        }
        if !item.name.is_empty() {
            let parent = item.name.rsplit_once('/').map(|(a, _)| a).unwrap_or("");
            if !dirs.contains(parent) {
                return Err("Missing parent directory".into());
            }
        }
        if item.dir {
            dirs.insert(item.name.clone());
        }
        if let Some(pos) = positions.as_mut() {
            pos.push((f.stream_position().map_err(err)?, c.counter));
        }
        let i = items.len();
        if let Some(ref mut s) = sources {
            if s.get(i).map(|s| &s.item) != Some(&item) {
                return Err("Source inventory changed".into());
            }
            s[i].file.seek(SeekFrom::Start(0)).map_err(err)?;
        }
        let mut out = if let Some(root) = output {
            let p = root.join(item.name.replace('/', "\\"));
            if item.dir {
                if i > 0 {
                    fs::create_dir(p).map_err(err)?;
                }
                None
            } else {
                Some(
                    OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(p)
                        .map_err(err)?,
                )
            }
        } else {
            None
        };
        if !item.dir {
            let mut count = 0u64;
            loop {
                let bytes = c.read(f)?;
                if bytes.as_slice() == [3] {
                    break;
                }
                if bytes.first() != Some(&2) || bytes.len() < 2 {
                    return Err("Invalid file frame".into());
                }
                count = count
                    .checked_add((bytes.len() - 1) as u64)
                    .ok_or("File size overflow")?;
                if count > item.size {
                    return Err("Invalid file length".into());
                }
                if let Some(ref mut s) = sources {
                    let mut original = Zeroizing::new(vec![0; bytes.len() - 1]);
                    s[i].file.read_exact(&mut original).map_err(err)?;
                    if original.as_slice() != &bytes[1..] {
                        return Err("Archive/source verification failed".into());
                    }
                }
                if let Some(ref mut out) = out {
                    out.write_all(&bytes[1..]).map_err(err)?;
                }
            }
            if count != item.size {
                return Err("Truncated file".into());
            }
            if let Some(out) = out {
                out.sync_all().map_err(err)?;
            }
        }
        items.push(item);
    }
    let mut tail = [0];
    if f.read(&mut tail).map_err(err)? != 0
        || sources.as_ref().is_some_and(|s| s.len() != items.len())
    {
        return Err("Unexpected vault tail or missing entries".into());
    }
    Ok(items)
}
fn retire(f: File) -> R<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle(),
            FileDispositionInfo,
            &disposition as *const _ as _,
            std::mem::size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(err(std::io::Error::last_os_error()));
    }
    drop(f);
    Ok(())
}
fn move_new(a: &Path, b: &Path) -> R<()> {
    if unsafe { MoveFileW(wide(a).as_ptr(), wide(b).as_ptr()) } == 0 {
        Err(err(std::io::Error::last_os_error()))
    } else {
        Ok(())
    }
}
fn temporary(parent: &Path) -> R<PathBuf> {
    let mut r = [0; 16];
    OsRng.try_fill_bytes(&mut r).map_err(err)?;
    Ok(parent.join(format!(
        ".orbit-{}.partial",
        r.iter().map(|b| format!("{b:02x}")).collect::<String>()
    )))
}
fn pass_check(pass: &str) -> R<()> {
    if pass.chars().count() < 12 || pass.len() > 1024 {
        Err("Use a passcode of 12–1024 characters".into())
    } else {
        Ok(())
    }
}
fn lock_sync(path: String, pass: Zeroizing<String>) -> R<String> {
    pass_check(&pass)?;
    let path = checked_path(&path)?;
    if !path.is_dir() {
        return Err("Select a folder".into());
    }
    let target = path.with_file_name(format!(
        "{}.orbitvault",
        path.file_name()
            .unwrap()
            .to_str()
            .ok_or("Unsupported name")?
    ));
    absent(&target)?;
    let mut sources = Vec::new();
    inventory(&path, &path, &mut sources)?;
    let temp = temporary(path.parent().unwrap())?;
    let result = (|| {
        let mut archive = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&temp)
            .map_err(err)?;
        write_archive(&mut archive, &mut sources, &pass)?;
        read_archive(&mut archive, &pass, Some(&mut sources), None)?;
        // Directory additions are possible despite held handles: check membership
        // once more before publishing. No recursive deletion is ever used here.
        let names: HashSet<_> = sources.iter().map(|s| s.item.name.as_str()).collect();
        for s in &sources {
            if s.item.dir {
                let p = path.join(s.item.name.replace('/', "\\"));
                for e in fs::read_dir(p).map_err(err)? {
                    let e = e.map_err(err)?;
                    let rel = e
                        .path()
                        .strip_prefix(&path)
                        .map_err(err)?
                        .to_string_lossy()
                        .replace('\\', "/");
                    if !names.contains(rel.as_str()) {
                        return Err("Folder changed during encryption; original retained".into());
                    }
                }
            }
        }
        drop(archive);
        move_new(&temp, &target)?;
        for s in sources.drain(..).rev() {
            retire(s.file).map_err(|_|"Vault verified and saved, but some originals could not be removed. Plaintext remains in the source folder.".to_string())?;
        }
        Ok(target.to_string_lossy().into_owned())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
fn time(v: u64) -> FILETIME {
    FILETIME {
        dwLowDateTime: v as u32,
        dwHighDateTime: (v >> 32) as u32,
    }
}
fn unlock_sync(path: String, pass: Zeroizing<String>) -> R<String> {
    pass_check(&pass)?;
    let path = checked_path(&path)?;
    let name = path
        .file_name()
        .unwrap()
        .to_str()
        .ok_or("Unsupported name")?;
    let name = name
        .strip_suffix(".orbitvault")
        .ok_or("Select an .orbitvault file")?;
    if !safe_name(name) {
        return Err("Unsafe output folder name".into());
    }
    let target = path.with_file_name(name);
    absent(&target)?;
    let mut archive = held(&path, true)?;
    if !inspect(&path, &archive)?.is_file() {
        return Err("Select a vault file".into());
    }
    // Full authentication before creating any plaintext.
    read_archive(&mut archive, &pass, None, None)?;
    let temp = temporary(path.parent().unwrap())?;
    fs::create_dir(&temp).map_err(err)?;
    let result = (|| {
        let items = read_archive(&mut archive, &pass, None, Some(&temp))?;
        // Verify extracted bytes against a fresh authenticated archive read.
        let mut extracted = Vec::new();
        inventory(&temp, &temp, &mut extracted)?;
        // inventory order matches writer's sorted traversal; restoration below
        // sets stored times only after content verification.
        for (s, stored) in extracted.iter_mut().zip(&items) {
            if s.item.name != stored.name {
                return Err("Unexpected extracted entry".into());
            }
            s.item.created = stored.created;
            s.item.accessed = stored.accessed;
            s.item.modified = stored.modified;
            // Security is restored only after content verification.
            s.item.security = stored.security.clone();
        }
        read_archive(&mut archive, &pass, Some(&mut extracted), None)?;
        drop(extracted);
        for i in items.iter().rev() {
            let p = temp.join(i.name.replace('/', "\\"));
            let f = OpenOptions::new()
                .access_mode(0x100)
                .custom_flags(0x02000000)
                .open(&p)
                .map_err(err)?;
            if unsafe {
                SetFileTime(
                    f.as_raw_handle(),
                    &time(i.created),
                    &time(i.accessed),
                    &time(i.modified),
                )
            } == 0
            {
                return Err(err(std::io::Error::last_os_error()));
            }
            drop(f);
            restore_security(&p, &i.security)?;
        }
        move_new(&temp, &target)?;
        retire(archive).map_err(|_| {
            "Folder restored and verified, but encrypted vault could not be removed".to_string()
        })?;
        Ok(target.to_string_lossy().into_owned())
    })();
    if result.is_err() && temp.exists() {
        let _ = fs::remove_dir_all(&temp);
    }
    result
}
#[tauri::command]
pub async fn lock_folder(path: String, passcode: String, master: bool) -> R<String> {
    let passcode = Zeroizing::new(passcode);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ACTIVE
            .try_lock()
            .map_err(|_| "Another vault operation is running")?;
        if master {
            verify_master(&passcode)?;
        }
        lock_sync(path, passcode)
    })
    .await
    .map_err(err)?
}
#[tauri::command]
pub async fn unlock_folder(path: String, passcode: String) -> R<String> {
    let passcode = Zeroizing::new(passcode);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ACTIVE
            .try_lock()
            .map_err(|_| "Another vault operation is running")?;
        unlock_sync(path, passcode)
    })
    .await
    .map_err(err)?
}

fn master_path() -> R<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or("No local profile")?
        .join("Orbit")
        .join("master.phc"))
}
#[tauri::command]
pub fn master_configured() -> R<bool> {
    master_path()?.try_exists().map_err(err)
}
fn verify_master(pass: &str) -> R<()> {
    let value = fs::read_to_string(master_path()?).map_err(err)?;
    verify_hash(pass, &value)
}
fn verify_hash(pass: &str, value: &str) -> R<()> {
    use argon2::{PasswordHash, PasswordVerifier};
    let hash = PasswordHash::new(value).map_err(err)?;
    Argon2::default()
        .verify_password(pass.as_bytes(), &hash)
        .map_err(|_| "Incorrect master passcode".into())
}
#[tauri::command]
pub async fn set_master(passcode: String, current: String) -> R<()> {
    use argon2::{password_hash::SaltString, PasswordHasher};
    let pass = Zeroizing::new(passcode);
    let old = Zeroizing::new(current);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ACTIVE.try_lock().map_err(|_| "Vault busy")?;
        pass_check(&pass)?;
        if master_configured()? {
            verify_master(&old)?;
        }
        let salt = SaltString::generate(&mut OsRng);
        let hash = Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(65536, 3, 1, Some(32)).map_err(err)?,
        )
        .hash_password(pass.as_bytes(), &salt)
        .map_err(err)?
        .to_string();
        let path = master_path()?;
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent).map_err(err)?;
        let temp = temporary(parent)?;
        fs::write(&temp, hash).map_err(err)?;
        fs::rename(temp, path).map_err(err)
    })
    .await
    .map_err(err)?
}

#[derive(Serialize)]
pub struct Listed {
    name: String,
    dir: bool,
    size: u64,
}
struct Viewer {
    id: String,
    file: File,
    crypto: Crypto,
    positions: Vec<(u64, u64)>,
}
static VIEWER: Mutex<Option<Viewer>> = Mutex::new(None);
fn browse(path: String, pass: &str, id: String) -> R<(Viewer, Vec<Listed>)> {
    let p = checked_path(&path)?;
    let mut file = held(&p, false)?;
    if !file.metadata().map_err(err)?.is_file() {
        return Err("Choose a vault".into());
    }
    let mut positions = Vec::new();
    let items = read_indexed(&mut file, pass, None, None, Some(&mut positions))?;
    let crypto = reader(&mut file, pass)?;
    let list = items
        .into_iter()
        .map(|i| Listed {
            name: i.name,
            dir: i.dir,
            size: i.size,
        })
        .collect();
    Ok((
        Viewer {
            id,
            file,
            crypto,
            positions,
        },
        list,
    ))
}
#[tauri::command]
pub async fn view_vault(path: String, passcode: String, id: String) -> R<Vec<Listed>> {
    let pass = Zeroizing::new(passcode);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ACTIVE.try_lock().map_err(|_| "Vault busy")?;
        let (viewer, list) = browse(path, &pass, id)?;
        *VIEWER.lock().map_err(err)? = Some(viewer);
        Ok(list)
    })
    .await
    .map_err(err)?
}
#[tauri::command]
pub fn close_vault(id: String) -> R<()> {
    let mut state = VIEWER.lock().map_err(err)?;
    if state.as_ref().is_some_and(|s| s.id == id) {
        *state = None
    }
    Ok(())
}
impl Viewer {
    fn bytes(&mut self, index: usize) -> R<Zeroizing<Vec<u8>>> {
        let (offset, counter) = *self.positions.get(index).ok_or("Unknown file")?;
        self.file.seek(SeekFrom::Start(offset)).map_err(err)?;
        self.crypto.counter = counter;
        let mut data = Zeroizing::new(Vec::new());
        loop {
            let frame = self.crypto.read(&mut self.file)?;
            if frame.as_slice() == [3] {
                return Ok(data);
            }
            if frame.first() != Some(&2) || data.len() + frame.len() - 1 > 16 * 1024 * 1024 {
                return Err("Preview unavailable".into());
            }
            data.extend_from_slice(&frame[1..]);
        }
    }
}
#[tauri::command]
pub async fn view_document(id: String, index: usize) -> R<tauri::ipc::Response> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut data = VIEWER
            .lock()
            .map_err(err)?
            .as_mut()
            .filter(|s| s.id == id)
            .ok_or("Vault locked")?
            .bytes(index)?;
        Ok(tauri::ipc::Response::new(std::mem::take(&mut *data)))
    })
    .await
    .map_err(err)?
}
#[tauri::command]
pub async fn view_entry(id: String, index: usize) -> R<(String, String)> {
    tauri::async_runtime::spawn_blocking(move || {
        let data = VIEWER
            .lock()
            .map_err(err)?
            .as_mut()
            .filter(|s| s.id == id)
            .ok_or("Vault locked")?
            .bytes(index)?;
        if let Ok(uri) = crate::preview::image_bytes(&data, 1400, 1000) {
            return Ok(("image".into(), uri));
        }
        let text = std::str::from_utf8(&data).map_err(|_| "No preview for this file type")?;
        if text.contains('\0') {
            return Err("No preview for this file type".into());
        }
        Ok(("text".into(), text.chars().take(65536).collect()))
    })
    .await
    .map_err(err)?
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pass() -> Zeroizing<String> {
        Zeroizing::new("test passcode only 123".into())
    }
    #[test]
    fn master_verification() {
        use argon2::{password_hash::SaltString, PasswordHasher};
        let hash = Argon2::default()
            .hash_password(pass().as_bytes(), &SaltString::generate(&mut OsRng))
            .unwrap()
            .to_string();
        assert!(verify_hash(&pass(), &hash).is_ok());
        assert!(verify_hash("incorrect password", &hash).is_err());
    }
    #[test]
    fn invalid_security_offsets_are_rejected() {
        let mut descriptor = [0xffu8; 20];
        descriptor[0] = 1;
        assert_eq!(
            restore_security(Path::new(""), &descriptor).unwrap_err(),
            "Invalid security descriptor"
        );
    }
    #[test]
    fn rejects_hardlinks_streams_and_traversal() {
        let root = temporary(&std::env::temp_dir()).unwrap();
        fs::create_dir(&root).unwrap();
        let folder = root.join("source");
        fs::create_dir(&folder).unwrap();
        let original = folder.join("data");
        fs::write(&original, b"must survive").unwrap();
        let linked = root.join("linked");
        fs::hard_link(&original, &linked).unwrap();
        assert!(lock_sync(folder.to_string_lossy().into(), pass()).is_err());
        assert_eq!(fs::read(&original).unwrap(), b"must survive");
        fs::remove_file(linked).unwrap();
        let stream = folder.join("data:private");
        fs::write(&stream, b"also survives").unwrap();
        assert!(lock_sync(folder.to_string_lossy().into(), pass()).is_err());
        assert_eq!(fs::read(&stream).unwrap(), b"also survives");
        fs::remove_file(stream).unwrap();
        // An authenticated but malicious archive must never escape extraction.
        let mut sources = Vec::new();
        inventory(&folder, &folder, &mut sources).unwrap();
        sources[1].item.name = "../escape".into();
        let archive = root.join("crafted.orbitvault");
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&archive)
            .unwrap();
        write_archive(&mut file, &mut sources, &pass()).unwrap();
        drop(file);
        drop(sources);
        assert!(unlock_sync(archive.to_string_lossy().into(), pass()).is_err());
        assert!(!root.join("escape").exists());
        assert!(!root.join("crafted").exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn roundtrip_wrong_password_tamper_and_conflicts() {
        let root = temporary(&std::env::temp_dir()).unwrap();
        fs::create_dir(&root).unwrap();
        let folder = root.join("sample");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(folder.join("empty")).unwrap();
        fs::write(folder.join("hello.txt"), b"hello vault").unwrap();
        fs::write(folder.join("large.bin"), vec![42u8; CHUNK + 99]).unwrap();
        let vault = lock_sync(folder.to_string_lossy().into(), pass()).unwrap();
        assert!(!folder.exists());
        {
            let (mut view, list) = browse(vault.clone(), &pass(), "test".into()).unwrap();
            let index = list.iter().position(|x| x.name == "hello.txt").unwrap();
            assert_eq!(view.bytes(index).unwrap().as_slice(), b"hello vault");
            assert!(view.bytes(list.len()).is_err());
            assert!(!folder.exists());
            assert!(Path::new(&vault).exists());
        }
        assert!(unlock_sync(vault.clone(), Zeroizing::new("wrong passcode 123".into())).is_err());
        assert!(!folder.exists());
        fs::create_dir(&folder).unwrap();
        assert!(unlock_sync(vault.clone(), pass()).is_err());
        fs::remove_dir(&folder).unwrap();
        let mut bytes = fs::read(&vault).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let bad = root.join("bad.orbitvault");
        fs::write(&bad, &bytes).unwrap();
        assert!(unlock_sync(bad.to_string_lossy().into(), pass()).is_err());
        assert!(!root.join("bad").exists());
        let restored = unlock_sync(vault.clone(), pass()).unwrap();
        assert_eq!(
            fs::read(Path::new(&restored).join("hello.txt")).unwrap(),
            b"hello vault"
        );
        assert!(Path::new(&restored).join("empty").is_dir());
        assert!(!Path::new(&vault).exists());
        fs::write(&vault, b"keep").unwrap();
        assert!(lock_sync(restored, pass()).is_err());
        assert_eq!(fs::read(&vault).unwrap(), b"keep");
        fs::remove_dir_all(root).unwrap();
    }
}
