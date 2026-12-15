use crate::Entry;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::{Instant, UNIX_EPOCH},
};

const LIMIT: usize = 300;
const CACHE_VERSION: u32 = 1;

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    root: String,
    scanning: bool,
    indexed: u64,
    files: u64,
    folders: u64,
    bytes: u64,
    skipped: u64,
    elapsed_ms: u64,
    cached: bool,
    loading: bool,
    error: Option<String>,
}

// The directory table stores ranges of contiguous child records. Paths are only
// reconstructed for the small set of entries crossing the UI boundary.
#[derive(Serialize, Deserialize, Default, Clone, Copy)]
struct Folder {
    first: u32,
    end: u32,
    owner: u32,
    files: u32,
    folders: u32,
    bytes: u64,
}
#[derive(Serialize, Deserialize)]
struct Node {
    size: u64,
    modified: u64,
    parent: u32,
    child: u32,
    offset: u32,
    len: u16,
    folded: u16,
}
impl Node {
    fn dir(&self) -> bool {
        self.child != 0
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Snapshot {
    root: String,
    entries: Vec<Node>,
    names: String,
    dirs: Vec<Folder>,
    skipped: u64,
    elapsed_ms: u64,
}
impl Snapshot {
    fn new(root: String) -> Self {
        Self {
            root,
            dirs: vec![Folder::default()],
            ..Self::default()
        }
    }
    fn name(&self, n: &Node) -> &str {
        let off = n.offset as usize;
        &self.names[off..off + n.len as usize]
    }
    fn lower(&self, n: &Node) -> &str {
        if n.folded == 0 {
            return self.name(n);
        }
        let off = n.offset as usize + n.len as usize;
        &self.names[off..off + n.folded as usize]
    }
    fn entry(&self, i: usize) -> Entry {
        let n = &self.entries[i];
        let mut parts = vec![self.name(n)];
        let mut id = n.parent;
        while id != 0 {
            let p = &self.entries[self.dirs[id as usize].owner as usize];
            parts.push(self.name(p));
            id = p.parent;
        }
        let mut path = PathBuf::from(&self.root);
        for s in parts.iter().rev() {
            path.push(s)
        }
        Entry {
            name: parts[0].to_owned(),
            path: path.to_string_lossy().into_owned(),
            size: n.size,
            modified: n.modified,
            dir: n.dir(),
        }
    }
    fn find_dir(&self, path: &str) -> Option<usize> {
        let mut id = 0;
        for part in Path::new(path).strip_prefix(&self.root).ok()?.iter() {
            let dir = self.dirs[id];
            id = self.entries[dir.first as usize..dir.end as usize]
                .iter()
                .find(|e| e.dir() && self.name(e) == part.to_string_lossy())?
                .child as usize;
        }
        Some(id)
    }
    fn aggregate(&mut self) {
        // Parents are allocated before children, independent of worker ordering.
        for i in (1..self.dirs.len()).rev() {
            let f = self.dirs[i];
            let p = &mut self.dirs[self.entries[f.owner as usize].parent as usize];
            p.bytes = p.bytes.saturating_add(f.bytes);
            p.files += f.files;
            p.folders += f.folders + 1;
        }
    }
    fn status(&self, cached: bool) -> Status {
        let f = self.dirs[0];
        Status {
            root: self.root.clone(),
            files: f.files as u64,
            folders: f.folders as u64,
            indexed: self.entries.len() as u64,
            bytes: f.bytes,
            cached,
            skipped: self.skipped,
            elapsed_ms: self.elapsed_ms,
            ..Status::default()
        }
    }
}
struct Inner {
    snapshot: RwLock<Arc<Snapshot>>,
    status: Mutex<Status>,
    generation: AtomicU64,
}
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

fn cache_path() -> Option<PathBuf> {
    dirs::cache_dir().map(|p| p.join("Orbit").join("index-v1.bin"))
}
impl Default for Engine {
    fn default() -> Self {
        let inner = Arc::new(Inner {
            snapshot: RwLock::new(Arc::new(Snapshot::new(String::new()))),
            status: Mutex::new(Status {
                loading: true,
                ..Default::default()
            }),
            generation: AtomicU64::new(0),
        });
        let loading = inner.clone();
        std::thread::spawn(move || {
            let cache = cache_path()
                .and_then(|p| fs::File::open(p).ok())
                .and_then(|file| {
                    let mut reader = std::io::BufReader::with_capacity(262144, file);
                    if bincode::deserialize_from::<_, u32>(&mut reader).ok()? != CACHE_VERSION {
                        return None;
                    }
                    bincode::deserialize_from::<_, Snapshot>(reader).ok()
                });
            let mut status = loading.status.lock().unwrap();
            if loading.generation.load(Ordering::SeqCst) != 0 {
                return;
            }
            status.loading = false;
            if let Some(s) = cache.filter(|s| !s.dirs.is_empty()) {
                *status = s.status(true);
                *loading.snapshot.write().unwrap() = Arc::new(s);
            }
        });
        Self { inner }
    }
}
fn is_link(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}
struct Build<'a> {
    data: Mutex<Snapshot>,
    inner: &'a Inner,
    generation: u64,
    start: Instant,
}
impl Build<'_> {
    fn canceled(&self) -> bool {
        self.inner.generation.load(Ordering::Relaxed) != self.generation
    }
    fn walk<'a>(&'a self, scope: &rayon::Scope<'a>, path: PathBuf, id: u32) {
        if self.canceled() {
            return;
        }
        let Ok(rd) = fs::read_dir(&path) else {
            self.data.lock().unwrap().skipped += 1;
            return;
        };
        let mut batch = Vec::new();
        let mut names = String::new();
        let mut children = Vec::new();
        let mut skipped = 0;
        let mut files = 0;
        let mut bytes = 0u64;
        for item in rd {
            let Ok(item) = item else {
                skipped += 1;
                continue;
            };
            let Ok(meta) = item.metadata() else {
                skipped += 1;
                continue;
            };
            if is_link(&meta) {
                skipped += 1;
                continue;
            }
            let Ok(name) = item.file_name().into_string() else {
                skipped += 1;
                continue;
            };
            if name.starts_with(".orbit-") && name.ends_with(".partial") {
                continue;
            }
            let offset = names.len() as u32;
            names.push_str(&name);
            let lower = name.to_lowercase();
            let folded = if lower == name {
                0
            } else {
                names.push_str(&lower);
                lower.len() as u16
            };
            let size = if meta.is_dir() {
                children.push((batch.len(), path.join(name.as_str())));
                0
            } else {
                files += 1;
                bytes = bytes.saturating_add(meta.len());
                meta.len()
            };
            batch.push(Node {
                offset,
                len: name.len() as u16,
                folded,
                size,
                parent: id,
                child: 0,
                modified: meta
                    .modified()
                    .ok()
                    .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs()),
            });
        }
        let first_dir;
        {
            let mut d = self.data.lock().unwrap();
            let first = d.entries.len() as u32;
            first_dir = d.dirs.len() as u32;
            for &(i, _) in &children {
                batch[i].child = d.dirs.len() as u32;
                d.dirs.push(Folder {
                    owner: first + i as u32,
                    ..Default::default()
                });
            }
            let base = d.names.len() as u32;
            for e in &mut batch {
                e.offset += base
            }
            d.names.push_str(&names);
            d.entries.append(&mut batch);
            d.dirs[id as usize] = Folder {
                first,
                end: d.entries.len() as u32,
                files,
                bytes,
                ..d.dirs[id as usize]
            };
            d.skipped += skipped;
            if let Ok(mut s) = self.inner.status.try_lock() {
                if !self.canceled() {
                    s.indexed = d.entries.len() as u64;
                    s.skipped = d.skipped;
                    s.elapsed_ms = self.start.elapsed().as_millis() as u64;
                }
            }
        }
        for (i, (_, path)) in children.into_iter().enumerate() {
            scope.spawn(move |sc| self.walk(sc, path, first_dir + i as u32));
        }
    }
}
fn build(inner: &Inner, root: String, generation: u64) -> Option<Snapshot> {
    let b = Build {
        inner,
        data: Mutex::new(Snapshot::new(root.clone())),
        generation,
        start: Instant::now(),
    };
    rayon::scope(|s| b.walk(s, PathBuf::from(root), 0));
    if b.canceled() {
        return None;
    }
    let mut data = b.data.into_inner().unwrap();
    data.aggregate();
    data.entries.shrink_to_fit();
    data.dirs.shrink_to_fit();
    data.names.shrink_to_fit();
    data.elapsed_ms = b.start.elapsed().as_millis() as u64;
    Some(data)
}
#[tauri::command]
pub async fn scan(root: String, state: tauri::State<'_, Engine>) -> Result<Status, String> {
    let root = tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(root.trim());
        if p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
            || !p.is_absolute()
            || !p.is_dir()
            || p.ancestors()
                .any(|a| fs::symlink_metadata(a).map_or(true, |m| is_link(&m)))
        {
            return Err("Choose an accessible drive or folder without junctions".to_string());
        }
        fs::read_dir(&p).map_err(|e| e.to_string())?;
        Ok(p.components()
            .collect::<PathBuf>()
            .to_string_lossy()
            .into_owned())
    })
    .await
    .map_err(|e| e.to_string())??;
    let inner = state.inner.clone();
    let initial = Status {
        root: root.clone(),
        scanning: true,
        ..Status::default()
    };
    let generation;
    {
        let mut status = inner.status.lock().unwrap();
        generation = inner.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *status = initial.clone();
    }
    std::thread::spawn(move || {
        let Some(data) = build(&inner, root, generation) else {
            return;
        };
        let snapshot = Arc::new(data);
        {
            let mut status = inner.status.lock().unwrap();
            if inner.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            *inner.snapshot.write().unwrap() = snapshot.clone();
            *status = snapshot.status(false);
        }
        if let Some(target) = cache_path() {
            if let Some(parent) = target.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let temp = target.with_extension(format!("{}-{generation}.tmp", std::process::id()));
            if let Ok(f) = fs::File::create(&temp) {
                use std::io::Write;
                let mut w = std::io::BufWriter::with_capacity(262144, f);
                let ok = bincode::serialize_into(&mut w, &(CACHE_VERSION, snapshot.as_ref()))
                    .is_ok()
                    && w.flush().is_ok();
                drop(w);
                let _s = inner.status.lock().unwrap();
                if ok && inner.generation.load(Ordering::SeqCst) == generation {
                    let _ = fs::rename(&temp, target);
                }
                let _ = fs::remove_file(temp);
            }
        }
    });
    Ok(initial)
}
#[tauri::command]
pub fn invalidate_index(state: tauri::State<'_, Engine>) {
    let mut current = state.inner.status.lock().unwrap();
    state.inner.generation.fetch_add(1, Ordering::SeqCst);
    *current = Status::default();
    *state.inner.snapshot.write().unwrap() = Arc::new(Snapshot::new(String::new()));
    if let Some(path) = cache_path() {
        let _ = std::fs::remove_file(path);
    }
}
#[tauri::command]
pub fn cancel_scan(state: tauri::State<'_, Engine>) -> Status {
    let mut current = state.inner.status.lock().unwrap();
    if current.scanning {
        state.inner.generation.fetch_add(1, Ordering::SeqCst);
        *current = state.inner.snapshot.read().unwrap().status(true);
    }
    current.clone()
}
#[tauri::command]
pub fn status(state: tauri::State<'_, Engine>) -> Status {
    state.inner.status.lock().unwrap().clone()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    entries: Vec<Entry>,
    total: usize,
    elapsed_ms: u64,
    fallback: bool,
}

#[derive(Default)]
struct Query {
    words: Vec<String>,
    ext: Vec<String>,
    kind: Option<String>,
    min: Option<u64>,
    max: Option<u64>,
    after: Option<u64>,
    within: Option<String>,
}

fn size_value(raw: &str) -> Option<u64> {
    let text = raw.to_lowercase();
    let split = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let number: f64 = text[..split].parse().ok()?;
    let unit = match text[split..].trim() {
        "" | "b" => 1.,
        "k" | "kb" | "kib" => 1024.,
        "m" | "mb" | "mib" => 1048576.,
        "g" | "gb" | "gib" => 1073741824.,
        "t" | "tb" | "tib" => 1099511627776.,
        _ => return None,
    };
    if number.is_finite() && number >= 0. {
        Some((number * unit) as u64)
    } else {
        None
    }
}

impl Query {
    fn parse(raw: &str) -> Self {
        let mut q = Self::default();
        for word in raw.split_whitespace().map(str::to_lowercase) {
            if let Some(folder) = word.strip_prefix("in:") {
                q.within = Some(folder.to_owned());
            } else if let Some(age) = word.strip_prefix("newer:") {
                if let Some(days) = age.strip_suffix('d').and_then(|s| s.parse::<u64>().ok()) {
                    let now = std::time::SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                    q.after = Some(now.saturating_sub(days.saturating_mul(86400)));
                } else {
                    q.words.push(word)
                }
            } else if let Some(ext) = word.strip_prefix("ext:") {
                q.ext
                    .extend(ext.split(',').map(|s| s.trim_start_matches('.').to_owned()));
            } else if let Some(kind) = word.strip_prefix("type:") {
                q.kind = Some(kind.to_owned());
            } else if let Some(size) = word.strip_prefix("size:") {
                if let Some(v) = size.strip_prefix(">=").and_then(size_value) {
                    q.min = Some(v);
                } else if let Some(v) = size.strip_prefix("<=").and_then(size_value) {
                    q.max = Some(v);
                } else if let Some(v) = size.strip_prefix('>').and_then(size_value) {
                    q.min = Some(v.saturating_add(1));
                } else if let Some(v) = size.strip_prefix('<').and_then(size_value) {
                    q.max = v.checked_sub(1);
                    if v == 0 {
                        q.min = Some(1);
                        q.max = Some(0);
                    }
                } else if let Some((low, high)) = size.split_once("..") {
                    q.min = size_value(low);
                    q.max = size_value(high);
                } else if let Some(v) = size_value(size) {
                    q.min = Some(v);
                    q.max = Some(v);
                } else {
                    q.words.push(word);
                }
            } else {
                q.words.push(word.trim_matches('"').to_owned());
            }
        }
        q
    }
    fn accepts(&self, entry: &Node, name: &str) -> bool {
        if self.after.is_some_and(|t| entry.modified < t)
            || self.min.is_some_and(|v| entry.dir() || entry.size < v)
            || self.max.is_some_and(|v| entry.dir() || entry.size > v)
        {
            return false;
        }
        let ext = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
        if !self.ext.is_empty() && (entry.dir() || !self.ext.iter().any(|e| e == ext)) {
            return false;
        }
        match self.kind.as_deref() {
            None => true,
            Some("folder" | "dir" | "directory") => entry.dir(),
            Some("file") => !entry.dir(),
            Some(kind) => {
                let kind = match kind {
                    "image" => "images",
                    "video" => "videos",
                    "document" => "documents",
                    "archive" => "archives",
                    "application" => "applications",
                    other => other,
                };
                !entry.dir() && category(ext).eq_ignore_ascii_case(kind)
            }
        }
    }
}

fn category(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "svg" | "bmp" | "tif" | "tiff"
        | "raw" | "avif" | "ico" => "Images",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" => "Videos",
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" => "Audio",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "csv" | "rtf"
        | "odt" => "Documents",
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "iso" => "Archives",
        "exe" | "dll" | "msi" | "msix" | "sys" => "Applications",
        "rs" | "js" | "ts" | "tsx" | "jsx" | "py" | "html" | "css" | "json" | "toml" | "yaml"
        | "yml" | "c" | "cpp" | "h" | "go" | "java" => "Code",
        "vpk" | "pak" | "ucas" | "utoc" | "uasset" | "upk" | "bsa" | "ba2" | "rpf" | "wad"
        | "pck" => "Games",
        "bin" | "dat" | "vhd" | "vhdx" | "vmdk" | "img" | "db" | "sqlite" | "sqlite3" | "bak"
        | "mdf" | "gguf" | "safetensors" | "parquet" | "dmp" => "Data",
        _ => "Other",
    }
}

// Bounded edit distance, evaluated only when ordinary search has no matches.
fn close_word(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() && a.len().abs_diff(b.len()) > 2 {
        return false;
    }
    let a: Vec<_> = a.chars().take(65).collect();
    let b: Vec<_> = b.chars().take(65).collect();
    let limit = if a.len() >= 6 { 2 } else { 1 };
    if a.len() > 64 || b.len() > 64 || a.len().abs_diff(b.len()) > limit {
        return false;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut next = vec![0; b.len() + 1];
    for (i, ac) in a.iter().enumerate() {
        next[0] = i + 1;
        for (j, bc) in b.iter().enumerate() {
            next[j + 1] = (prev[j + 1] + 1)
                .min(next[j] + 1)
                .min(prev[j] + usize::from(ac != bc));
        }
        if *next.iter().min().unwrap_or(&0) > limit {
            return false;
        }
        std::mem::swap(&mut prev, &mut next);
    }
    prev[b.len()] <= limit
}

fn score(q: &Query, entry: &Node, name: &str, fuzzy: bool) -> Option<i32> {
    if !q.accepts(entry, name) {
        return None;
    }
    let mut score = if entry.dir() { 5 } else { 0 };
    for word in &q.words {
        if name == word {
            score += 1000;
        } else if name.starts_with(word) {
            score += 400;
        } else if let Some(pos) = name.find(word) {
            score += if name[..pos].ends_with([' ', '-', '_', '.']) {
                250
            } else {
                150
            };
        } else if fuzzy
            && name
                .split(|c: char| !c.is_alphanumeric())
                .any(|part| close_word(word, part))
        {
            score += 30;
        } else {
            return None;
        }
    }
    Some(score - (name.chars().count().min(100) as i32))
}

#[derive(Default)]
struct Hits {
    heap: BinaryHeap<Reverse<(i32, usize)>>,
    total: usize,
}
impl Hits {
    fn push(&mut self, hit: (i32, usize)) {
        if self.heap.len() == LIMIT && self.heap.peek().unwrap().0 >= hit {
            return;
        }
        self.heap.push(Reverse(hit));
        if self.heap.len() > LIMIT {
            self.heap.pop();
        }
    }
}

fn find(snapshot: &Snapshot, q: &Query, fuzzy: bool) -> Hits {
    let root_matches = q
        .within
        .as_ref()
        .is_some_and(|folder| snapshot.root.to_lowercase().contains(folder));
    snapshot
        .entries
        .par_iter()
        .with_min_len(16384)
        .enumerate()
        .fold(Hits::default, |mut hits, (i, entry)| {
            let name = snapshot.lower(entry);
            if let Some(score) = score(q, entry, name, fuzzy) {
                if let Some(folder) = &q.within {
                    let mut id = entry.parent;
                    let mut found = false;
                    while id != 0 {
                        let parent = &snapshot.entries[snapshot.dirs[id as usize].owner as usize];
                        if snapshot.lower(parent).contains(folder) {
                            found = true;
                            break;
                        }
                        id = parent.parent;
                    }
                    if !found && !root_matches {
                        return hits;
                    }
                }
                hits.total += 1;
                hits.push((score, i));
            }
            hits
        })
        .reduce(Hits::default, |mut a, b| {
            a.total += b.total;
            for Reverse(hit) in b.heap {
                a.push(hit);
            }
            a
        })
}

fn run_search(snapshot: Arc<Snapshot>, query: String) -> SearchResult {
    let started = Instant::now();
    let q = Query::parse(&query);
    let mut hits = find(&snapshot, &q, false);
    let fallback = hits.total == 0 && !q.words.is_empty() && q.words.len() <= 3;
    if fallback {
        hits = find(&snapshot, &q, true);
    }
    let mut ranked: Vec<_> = hits.heap.into_iter().map(|Reverse(v)| v).collect();
    ranked.sort_unstable_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| {
                snapshot
                    .name(&snapshot.entries[a.1])
                    .cmp(snapshot.name(&snapshot.entries[b.1]))
            })
            .then_with(|| a.1.cmp(&b.1))
    });
    SearchResult {
        entries: ranked.into_iter().map(|(_, i)| snapshot.entry(i)).collect(),
        total: hits.total,
        elapsed_ms: started.elapsed().as_millis() as u64,
        fallback,
    }
}

#[tauri::command]
pub async fn search(
    query: String,
    state: tauri::State<'_, Engine>,
) -> Result<SearchResult, String> {
    let snapshot = state.inner.snapshot.read().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || run_search(snapshot, query))
        .await
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct Category {
    name: String,
    bytes: u64,
    files: u64,
}
#[derive(Serialize)]
pub struct StorageChild {
    name: String,
    path: String,
    dir: bool,
    bytes: u64,
    files: u64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageResult {
    path: String,
    total_bytes: u64,
    files: u64,
    folders: u64,
    categories: Vec<Category>,
    children: Vec<StorageChild>,
    largest: Vec<Entry>,
}

fn run_storage(snapshot: Arc<Snapshot>, path: String) -> StorageResult {
    let path = if path.is_empty() {
        snapshot.root.clone()
    } else {
        path
    };
    let id = snapshot.find_dir(&path);
    let a = id.map(|i| snapshot.dirs[i]).unwrap_or_default();
    let mut children = Vec::new();
    for i in a.first..a.end {
        let n = &snapshot.entries[i as usize];
        let f = snapshot.dirs[n.child as usize];
        let e = snapshot.entry(i as usize);
        children.push(StorageChild {
            name: e.name,
            path: e.path,
            dir: n.dir(),
            bytes: if n.dir() { f.bytes } else { e.size },
            files: if n.dir() { f.files as u64 } else { 1 },
        });
    }
    children.sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    let mut categories = HashMap::<&str, (u64, u64)>::new();
    let mut largest = BinaryHeap::<Reverse<(u64, usize)>>::new();
    let mut todo = vec![a];
    while let Some(dir) = todo.pop() {
        for i in dir.first as usize..dir.end as usize {
            let n = &snapshot.entries[i];
            if n.dir() {
                todo.push(snapshot.dirs[n.child as usize]);
                continue;
            }
            let ext = snapshot
                .lower(n)
                .rsplit_once('.')
                .map_or("", |(_, ext)| ext);
            let c = categories.entry(category(ext)).or_default();
            c.0 = c.0.saturating_add(n.size);
            c.1 += 1;
            if largest.len() < 50 || largest.peek().unwrap().0 .0 < n.size {
                largest.push(Reverse((n.size, i)));
                if largest.len() > 50 {
                    largest.pop();
                }
            }
        }
    }
    let mut categories: Vec<_> = categories
        .into_iter()
        .map(|(name, (bytes, files))| Category {
            name: name.into(),
            bytes,
            files,
        })
        .collect();
    categories.sort_unstable_by_key(|c| Reverse(c.bytes));
    let mut largest: Vec<_> = largest.into_iter().map(|Reverse(v)| v).collect();
    largest.sort_unstable_by_key(|v| Reverse(*v));
    StorageResult {
        path,
        total_bytes: a.bytes,
        files: a.files as u64,
        folders: a.folders as u64,
        categories,
        children,
        largest: largest
            .into_iter()
            .map(|(_, i)| snapshot.entry(i))
            .collect(),
    }
}

#[tauri::command]
pub async fn storage(
    path: String,
    state: tauri::State<'_, Engine>,
) -> Result<StorageResult, String> {
    let snapshot = state.inner.snapshot.read().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || run_storage(snapshot, path))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexes_tree_searches_filters_and_aggregates() {
        let root = std::env::temp_dir().join(format!(
            "orbit-engine-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("photos")).unwrap();
        fs::write(root.join("photos").join("Holiday.jpg"), [0u8; 128]).unwrap();
        fs::write(root.join("notes.txt"), [0u8; 32]).unwrap();
        let inner = test_inner();
        let snapshot = Arc::new(build(&inner, root.to_string_lossy().into_owned(), 1).unwrap());
        assert_eq!(
            snapshot
                .entry(
                    snapshot
                        .entries
                        .iter()
                        .position(|n| snapshot.name(n) == "Holiday.jpg")
                        .unwrap()
                )
                .path,
            root.join("photos").join("Holiday.jpg").to_string_lossy()
        );
        assert_eq!(snapshot.entries.len(), 3);
        assert_eq!(
            run_search(snapshot.clone(), "holiday ext:jpg size:>100b".into()).total,
            1
        );
        assert_eq!(run_search(snapshot.clone(), "type:folder".into()).total, 1);
        assert_eq!(
            run_search(snapshot.clone(), "in:photos newer:7d".into()).total,
            1
        );
        assert_eq!(run_search(snapshot.clone(), "in:missing".into()).total, 0);
        let bytes = bincode::serialize(&(CACHE_VERSION, snapshot.as_ref())).unwrap();
        let (_, restored): (u32, Snapshot) = bincode::deserialize(&bytes).unwrap();
        let nested = run_storage(
            Arc::new(restored),
            root.join("photos").to_string_lossy().into_owned(),
        );
        assert_eq!((nested.files, nested.total_bytes), (1, 128));
        let typo = run_search(snapshot.clone(), "holidya".into());
        assert!(typo.fallback);
        assert_eq!(typo.total, 1);
        let storage = run_storage(snapshot, String::new());
        assert_eq!(storage.total_bytes, 160);
        assert_eq!(storage.files, 2);
        assert_eq!(storage.folders, 1);
        assert_eq!(storage.children[0].bytes, 128);
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn parses_sizes_and_word_filters() {
        assert_eq!(size_value("1.5mb"), Some(1572864));
        assert_eq!(size_value("garbage"), None);
        let q = Query::parse("annual report ext:pdf,docx size:1kb..2mb");
        assert_eq!(q.words, ["annual", "report"]);
        assert_eq!(q.ext.len(), 2);
        assert_eq!(q.min, Some(1024));
        assert_eq!(q.max, Some(2097152));
    }

    fn test_inner() -> Inner {
        Inner {
            snapshot: RwLock::new(Arc::new(Snapshot::default())),
            status: Mutex::new(Status::default()),
            generation: AtomicU64::new(1),
        }
    }
    #[test]
    #[ignore = "Interactive local benchmark; only prints aggregates"]
    fn benchmark_cache() {
        let start = Instant::now();
        let engine = Engine::default();
        loop {
            let status = engine.inner.status.lock().unwrap().clone();
            if !status.loading {
                println!(
                    "Cache loaded {} items in {} ms",
                    status.indexed,
                    start.elapsed().as_millis()
                );
                assert!(status.cached);
                break;
            }
            assert!(start.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    #[test]
    #[ignore = "Interactive local benchmark; only prints aggregates"]
    fn benchmark_drive() {
        let inner = test_inner();
        let snapshot =
            Arc::new(build(&inner, std::env::var("SystemDrive").unwrap() + r"\", 1).unwrap());
        println!(
            "{}",
            serde_json::to_string(&snapshot.status(false)).unwrap()
        );
        println!(
            "Index capacity {} MiB",
            (snapshot.entries.capacity() * std::mem::size_of::<Node>()
                + snapshot.names.capacity()
                + snapshot.dirs.capacity() * std::mem::size_of::<Folder>())
                / 1048576
        );
        for q in [
            "explorer.exe",
            "type:folder windows",
            "ext:pdf",
            "size:>1gb",
            "a",
            "explorerrrrz",
        ] {
            let r = run_search(snapshot.clone(), q.into());
            println!("{q} -> {} hits, {}ms", r.total, r.elapsed_ms);
        }
        let now = Instant::now();
        let usage = run_storage(snapshot.clone(), String::new());
        println!("storage {} ms", now.elapsed().as_millis());
        assert_eq!(usage.files, snapshot.status(false).files);
        assert_eq!(
            usage.total_bytes,
            usage.categories.iter().map(|c| c.bytes).sum::<u64>()
        );
    }
}
