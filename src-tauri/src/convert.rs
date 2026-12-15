//! Offline local file conversion, image compression and ZIP archiving.
use flate2::{write::DeflateEncoder, Compression};
use image::{
    codecs::{
        bmp::BmpEncoder,
        gif::GifEncoder,
        ico::IcoEncoder,
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngEncoder},
        webp::WebPEncoder,
    },
    imageops::FilterType as ResizeFilter,
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage, Rgba, RgbaImage,
};
use serde::Serialize;
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{Cursor, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf, Prefix},
};

const MAX_INPUT: u64 = 64 * 1024 * 1024;
const MAX_ZIP_TOTAL: u64 = 256 * 1024 * 1024;
const MAX_PIXELS: u64 = 100_000_000;
const REPARSE: u32 = 0x400;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertResult {
    pub path: String,
    pub original_bytes: u64,
    pub output_bytes: u64,
}

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn inspect(value: &str) -> Result<(PathBuf, Metadata), String> {
    let path = PathBuf::from(value);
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
        return Err("Unsupported path".into());
    }
    for ancestor in path.ancestors() {
        let metadata = fs::symlink_metadata(ancestor).map_err(error)?;
        if metadata.file_attributes() & REPARSE != 0 {
            return Err("Symbolic links and junctions are not supported".into());
        }
    }
    let metadata = fs::symlink_metadata(&path).map_err(error)?;
    Ok((path, metadata))
}

fn open_file(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(0x00200000)
        .open(path)
        .map_err(error)?;
    let metadata = file.metadata().map_err(error)?;
    if !metadata.is_file() || metadata.file_attributes() & REPARSE != 0 {
        return Err("Unsupported file".into());
    }
    Ok(file)
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let file = open_file(path)?;
    if file.metadata().map_err(error)?.len() > limit {
        return Err(format!(
            "File exceeds the {} MiB limit",
            limit / (1024 * 1024)
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "File exceeds the {} MiB limit",
            limit / (1024 * 1024)
        ));
    }
    Ok(bytes)
}

fn valid_segment(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
        || name == "."
        || name == ".."
    {
        return Err("Invalid output filename".into());
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
    {
        return Err("Filename is reserved by Windows".into());
    }
    Ok(())
}

fn unique_dest(dir: &Path, stem: &str, ext: &str) -> Result<(PathBuf, File), String> {
    valid_segment(stem)?;
    valid_segment(ext)?;
    let clean_ext = ext.trim_start_matches('.');
    for index in 0..1000u32 {
        let filename = if index == 0 {
            format!("{stem}.{clean_ext}")
        } else {
            format!("{stem} ({}).{clean_ext}", index + 1)
        };
        let candidate = dir.join(filename);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(error(e)),
        }
    }
    Err("Too many files with the same name already exist".into())
}

fn write_unique(dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let (dest, mut file) = unique_dest(dir, stem, ext)?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.flush()) {
        drop(file);
        let _ = fs::remove_file(&dest);
        return Err(error(e));
    }
    Ok(dest)
}

fn flatten_white(img: &DynamicImage) -> RgbImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = RgbImage::new(w, h);
    for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
        let a = src[3] as u16;
        let inv = 255 - a;
        dst[0] = ((src[0] as u16 * a + 255 * inv) / 255) as u8;
        dst[1] = ((src[1] as u16 * a + 255 * inv) / 255) as u8;
        dst[2] = ((src[2] as u16 * a + 255 * inv) / 255) as u8;
    }
    rgb
}

fn encode_png_lossless(img: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let rgba = img.to_rgba8();
    let opaque = rgba.pixels().all(|p| p[3] == 255);
    let enc = PngEncoder::new_with_quality(&mut out, CompressionType::Best, FilterType::Adaptive);
    if opaque {
        let rgb = img.to_rgb8();
        rgb.write_with_encoder(enc).map_err(error)?;
    } else {
        rgba.write_with_encoder(enc).map_err(error)?;
    }
    Ok(out)
}

fn encode_png_quantized(img: &DynamicImage, quality: u8) -> Result<Vec<u8>, String> {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let sample = if quality >= 75 { 2 } else { 6 };
    let nq = color_quant::NeuQuant::new(sample, if quality < 50 { 64 } else { 256 }, rgba.as_raw());
    let colormap = nq.color_map_rgba();
    let mut palette = Vec::with_capacity(256 * 3);
    let mut trns = Vec::with_capacity(256);
    for c in colormap.as_chunks::<4>().0 {
        palette.extend_from_slice(&c[..3]);
        trns.push(c[3]);
    }
    let has_alpha = trns.iter().any(|&a| a < 255);
    let mut indices = Vec::with_capacity((w as usize) * (h as usize));
    for px in rgba.as_raw().as_chunks::<4>().0 {
        indices.push(nq.index_of(px) as u8);
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Indexed);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::High);
        enc.set_filter(png::Filter::Adaptive);
        enc.set_palette(palette);
        if has_alpha {
            enc.set_trns(trns);
        }
        let mut writer = enc.write_header().map_err(error)?;
        writer.write_image_data(&indices).map_err(error)?;
    }
    Ok(out)
}

fn encode_ico(img: &DynamicImage) -> Result<Vec<u8>, String> {
    let scaled = if img.width() > 256 || img.height() > 256 {
        img.resize(256, 256, ResizeFilter::Lanczos3)
    } else {
        img.clone()
    };
    let rgba = scaled.to_rgba8();
    let (w, h) = rgba.dimensions();
    let side = w.max(h).clamp(16, 256);
    let mut canvas = RgbaImage::from_pixel(side, side, Rgba([0, 0, 0, 0]));
    let ox = (side - w) / 2;
    let oy = (side - h) / 2;
    image::imageops::overlay(&mut canvas, &rgba, ox as i64, oy as i64);
    let mut out = Vec::new();
    DynamicImage::ImageRgba8(canvas)
        .write_with_encoder(IcoEncoder::new(&mut out))
        .map_err(error)?;
    Ok(out)
}

fn decode_image(bytes: &[u8]) -> Result<DynamicImage, String> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(error)?;
    let format = reader.format().ok_or("Unsupported image format")?;
    if !matches!(
        format,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::Gif
            | ImageFormat::WebP
            | ImageFormat::Bmp
            | ImageFormat::Ico
    ) {
        return Err("Unsupported image format".into());
    }
    let mut decoder = reader.into_decoder().map_err(error)?;
    let orientation = decoder.orientation().map_err(error)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || (w as u64) * (h as u64) > MAX_PIXELS {
        return Err("Image dimensions exceed supported limits".into());
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    decoder.set_limits(limits).map_err(error)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(error)?;
    img.apply_orientation(orientation);
    Ok(img)
}

// Each page embeds an RGB JPEG and preserves its aspect ratio.
fn make_pdf(images: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref};
    if images.is_empty() || images.len() > 200 {
        return Err("Choose between 1 and 200 pages".into());
    }
    let mut pdf = Pdf::new();
    let tree = Ref::new(2);
    pdf.catalog(Ref::new(1)).pages(tree);
    let pages: Vec<_> = (0..images.len())
        .map(|i| Ref::new(3 + i as i32 * 3))
        .collect();
    pdf.pages(tree)
        .kids(pages.iter().copied())
        .count(images.len() as i32);
    for (id, data) in pages.into_iter().zip(images) {
        let (width, height) = ImageReader::with_format(Cursor::new(data), ImageFormat::Jpeg)
            .into_dimensions()
            .map_err(error)?;
        let scale = 842.0 / width.max(height) as f32;
        let (w, h) = (width as f32 * scale, height as f32 * scale);
        let image_id = Ref::new(id.get() + 1);
        let stream_id = Ref::new(id.get() + 2);
        let name = Name(b"Photo");
        let mut page = pdf.page(id);
        page.media_box(Rect::new(0., 0., w, h))
            .parent(tree)
            .contents(stream_id);
        page.resources().x_objects().pair(name, image_id);
        page.finish();
        let mut image = pdf.image_xobject(image_id, data);
        image.filter(Filter::DctDecode);
        image
            .width(width as i32)
            .height(height as i32)
            .bits_per_component(8);
        image.color_space().device_rgb();
        image.finish();
        let mut stream = Content::new();
        stream.transform([w, 0., 0., h, 0., 0.]).x_object(name);
        pdf.stream(stream_id, &stream.finish());
    }
    Ok(pdf.finish())
}

fn encode_image_bytes(img: DynamicImage, format: &str, quality: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    match format {
        "png" => {
            let lossless = encode_png_lossless(&img)?;
            if quality < 100 {
                let quantized = encode_png_quantized(&img, quality)?;
                return Ok(if quantized.len() < lossless.len() {
                    quantized
                } else {
                    lossless
                });
            }
            return Ok(lossless);
        }
        "pdf" => return make_pdf(&[encode_image_bytes(img, "jpg", quality)?]),
        "jpg" | "jpeg" => {
            let rgb = flatten_white(&img);
            rgb.write_with_encoder(JpegEncoder::new_with_quality(
                &mut out,
                quality.clamp(20, 95),
            ))
            .map_err(error)?;
        }
        "webp" => {
            img.write_with_encoder(WebPEncoder::new_lossless(&mut out))
                .map_err(error)?;
        }
        "ico" => return encode_ico(&img),
        "bmp" => {
            let rgb = flatten_white(&img);
            rgb.write_with_encoder(BmpEncoder::new(&mut out))
                .map_err(error)?;
        }
        "gif" => {
            let mut enc = GifEncoder::new(&mut out);
            enc.encode_frame(image::Frame::new(img.to_rgba8()))
                .map_err(error)?;
        }
        _ => return Err("Unsupported target image format".into()),
    }
    Ok(out)
}

fn convert_image_sync(
    path: String,
    format: String,
    quality: u8,
    max_dim: u32,
    suffix: Option<String>,
) -> Result<ConvertResult, String> {
    let (src, meta) = inspect(&path)?;
    if !meta.is_file() {
        return Err("Select an image file".into());
    }
    let raw = read_bounded(&src, MAX_INPUT)?;
    let original_bytes = raw.len() as u64;
    let mut img = decode_image(&raw)?;
    if max_dim > 0 && (img.width() > max_dim || img.height() > max_dim) {
        img = img.resize(max_dim, max_dim, ResizeFilter::Lanczos3);
    }
    let ext = format.trim().trim_start_matches('.').to_ascii_lowercase();
    let encoded = encode_image_bytes(img, &ext, quality)?;
    if suffix.as_deref() == Some("-compressed") && encoded.len() as u64 >= original_bytes {
        return Err("This would not reduce the size. Try a smaller dimension or lower quality. No copy was written.".into());
    }
    let dir = src.parent().ok_or("Missing parent folder")?;
    let base = src.file_stem().ok_or("Invalid filename")?.to_string_lossy();
    let stem = match suffix.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(sfx) => format!("{base}{sfx}"),
        None => base.into_owned(),
    };
    let dest = write_unique(dir, &stem, &ext, &encoded)?;
    Ok(ConvertResult {
        path: dest.to_string_lossy().into_owned(),
        original_bytes,
        output_bytes: encoded.len() as u64,
    })
}

#[tauri::command]
pub async fn convert_image(
    path: String,
    format: String,
    quality: u8,
    max_dim: u32,
    suffix: Option<String>,
) -> Result<ConvertResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        convert_image_sync(path, format, quality, max_dim, suffix)
    })
    .await
    .map_err(error)?
}

fn save_converted_sync(
    source_path: String,
    stem: String,
    ext: String,
    bytes: Vec<u8>,
) -> Result<ConvertResult, String> {
    if bytes.len() as u64 > MAX_INPUT {
        return Err("Converted file exceeds the 64 MiB limit".into());
    }
    let (src, meta) = inspect(&source_path)?;
    let original_bytes = if meta.is_file() { meta.len() } else { 0 };
    let dir = if meta.is_dir() {
        src.as_path()
    } else {
        src.parent().ok_or("Missing parent folder")?
    };
    let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if !matches!(
        clean_ext.as_str(),
        "pdf"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "ico"
            | "bmp"
            | "gif"
            | "csv"
            | "xlsx"
            | "xls"
            | "txt"
    ) {
        return Err("Unsupported output format".into());
    }
    let dest = write_unique(dir, stem.trim(), &clean_ext, &bytes)?;
    Ok(ConvertResult {
        path: dest.to_string_lossy().into_owned(),
        original_bytes,
        output_bytes: bytes.len() as u64,
    })
}

#[tauri::command]
pub async fn save_converted(
    source_path: String,
    stem: String,
    ext: String,
    parts: Vec<String>,
) -> Result<ConvertResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use base64::{engine::general_purpose::STANDARD, Engine};
        if parts.is_empty()
            || parts.len() > 200
            || parts.iter().map(String::len).sum::<usize>() > 88 * 1024 * 1024
        {
            return Err("Export exceeds the supported size or page count".into());
        }
        let mut decoded = parts
            .into_iter()
            .map(|part| STANDARD.decode(part).map_err(error))
            .collect::<Result<Vec<_>, _>>()?;
        let bytes = if ext == "pdf" {
            make_pdf(&decoded)?
        } else if decoded.len() == 1 {
            decoded.pop().unwrap()
        } else {
            return Err("Select one image to export".into());
        };
        save_converted_sync(source_path, stem, ext, bytes)
    })
    .await
    .map_err(error)?
}

struct ZipEntry {
    name: String,
    data: Option<Vec<u8>>,
}

fn collect_zip_entries(
    disk_path: &Path,
    rel_name: &str,
    depth: u32,
    total_bytes: &mut u64,
    out: &mut Vec<ZipEntry>,
) -> Result<(), String> {
    if out.len() >= 65534 || rel_name.len() > 4096 {
        return Err("Too many ZIP entries or path too long".into());
    }
    if depth > 64 {
        return Err("Folder nesting is too deep".into());
    }
    let meta = fs::symlink_metadata(disk_path).map_err(error)?;
    if meta.file_attributes() & REPARSE != 0 {
        return Err("Symbolic links and junctions are not supported".into());
    }
    if meta.is_dir() {
        let dir_name = format!("{}/", rel_name.trim_end_matches('/'));
        out.push(ZipEntry {
            name: dir_name.clone(),
            data: None,
        });
        for item in fs::read_dir(disk_path).map_err(error)? {
            let item = item.map_err(error)?;
            let name = item.file_name().to_string_lossy().into_owned();
            collect_zip_entries(
                &item.path(),
                &format!("{dir_name}{name}"),
                depth + 1,
                total_bytes,
                out,
            )?;
        }
    } else if meta.is_file() {
        *total_bytes = total_bytes
            .checked_add(meta.len())
            .filter(|&t| t <= MAX_ZIP_TOTAL)
            .ok_or("Selected files exceed the 256 MiB archive limit")?;
        let data = read_bounded(disk_path, meta.len())?;
        if data.len() as u64 != meta.len() {
            return Err("A file changed during compression".into());
        }
        out.push(ZipEntry {
            name: rel_name.to_owned(),
            data: Some(data),
        });
    }
    Ok(())
}

fn build_zip(entries: &[ZipEntry]) -> Result<Vec<u8>, String> {
    let mut archive = Vec::new();
    let mut central = Vec::new();
    let count = u16::try_from(entries.len()).map_err(|_| "Too many entries for ZIP")?;
    for entry in entries {
        let name_bytes = entry.name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| "Path too long for ZIP")?;
        let (method, crc, raw_len, payload): (u16, u32, u32, Vec<u8>) = match &entry.data {
            None => (0, 0, 0, Vec::new()),
            Some(raw) => {
                let raw_len = u32::try_from(raw.len()).map_err(|_| "File too large for ZIP")?;
                let crc = crc32fast::hash(raw);
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
                enc.write_all(raw).map_err(error)?;
                let compressed = enc.finish().map_err(error)?;
                if compressed.len() < raw.len() {
                    (8, crc, raw_len, compressed)
                } else {
                    (0, crc, raw_len, raw.clone())
                }
            }
        };
        let comp_len = u32::try_from(payload.len()).map_err(|_| "Compressed data too large")?;
        let offset = u32::try_from(archive.len()).map_err(|_| "Archive exceeds 4 GiB")?;

        // Local file header (UTF-8 flag 0x0800).
        archive.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        archive.extend_from_slice(&20u16.to_le_bytes());
        archive.extend_from_slice(&0x0800u16.to_le_bytes());
        archive.extend_from_slice(&method.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&crc.to_le_bytes());
        archive.extend_from_slice(&comp_len.to_le_bytes());
        archive.extend_from_slice(&raw_len.to_le_bytes());
        archive.extend_from_slice(&name_len.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(name_bytes);
        archive.extend_from_slice(&payload);

        // Central directory header.
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&comp_len.to_le_bytes());
        central.extend_from_slice(&raw_len.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        let ext_attr: u32 = if entry.data.is_none() { 0x10 } else { 0 };
        central.extend_from_slice(&ext_attr.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(archive.len()).map_err(|_| "Archive exceeds 4 GiB")?;
    let cd_size =
        u32::try_from(central.len()).map_err(|_| "Archive central directory too large")?;
    archive.extend_from_slice(&central);

    // End of central directory.
    archive.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&cd_size.to_le_bytes());
    archive.extend_from_slice(&cd_offset.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    Ok(archive)
}

fn compress_zip_sync(paths: Vec<String>) -> Result<ConvertResult, String> {
    if paths.is_empty() {
        return Err("Select at least one file or folder".into());
    }
    let mut entries = Vec::new();
    let mut total_bytes = 0u64;
    let mut first_path: Option<PathBuf> = None;
    for raw in paths {
        let (p, _) = inspect(&raw)?;
        if p.parent().is_none() {
            return Err("Cannot archive a drive root".into());
        }
        let name = p
            .file_name()
            .ok_or("Invalid item name")?
            .to_string_lossy()
            .into_owned();
        if first_path.is_none() {
            first_path = Some(p.clone());
        }
        collect_zip_entries(&p, &name, 0, &mut total_bytes, &mut entries)?;
    }
    let first = first_path.ok_or("No items to archive")?;
    let dir = first.parent().ok_or("Missing parent folder")?;
    let stem = first
        .file_stem()
        .unwrap_or_else(|| first.file_name().unwrap_or_default())
        .to_string_lossy()
        .into_owned();
    let mut names = std::collections::HashSet::new();
    if entries
        .iter()
        .any(|e| !names.insert(e.name.trim_end_matches('/').to_lowercase()))
    {
        return Err("Duplicate paths in ZIP. Select items with distinct names.".into());
    }
    let zip_bytes = build_zip(&entries)?;
    let dest = write_unique(dir, &stem, "zip", &zip_bytes)?;
    Ok(ConvertResult {
        path: dest.to_string_lossy().into_owned(),
        original_bytes: total_bytes,
        output_bytes: zip_bytes.len() as u64,
    })
}

#[tauri::command]
pub async fn compress_zip(paths: Vec<String>) -> Result<ConvertResult, String> {
    tauri::async_runtime::spawn_blocking(move || compress_zip_sync(paths))
        .await
        .map_err(error)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "orbit-convert-{}-{}",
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
    fn converts_and_compresses_images_without_overwriting() {
        let temp = Temp::new();
        let src = temp.path("sample.png");
        let mut img = RgbaImage::new(320, 200);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = Rgba([
                ((x * 255) / 320) as u8,
                ((y * 255) / 200) as u8,
                (((x + y) * 127) / 520) as u8,
                if x < 20 { 128 } else { 255 },
            ]);
        }
        DynamicImage::ImageRgba8(img).save(&src).unwrap();

        let pdf = convert_image_sync(
            src.to_string_lossy().into_owned(),
            "pdf".into(),
            90,
            0,
            None,
        )
        .unwrap();
        let data = fs::read(pdf.path).unwrap();
        assert!(data.starts_with(b"%PDF-"));
        assert!(data.windows(10).any(|w| w == b"/DCTDecode"));
        // PNG -> JPG, JPEG, ICO, WEBP, BMP + duplicate non-overwrite
        for ext in ["jpg", "jpeg", "ico", "webp", "bmp", "gif"] {
            let res =
                convert_image_sync(src.to_string_lossy().into_owned(), ext.into(), 85, 0, None)
                    .unwrap();
            let out = Path::new(&res.path);
            assert!(out.exists());
            let decoded = image::open(out).unwrap();
            assert!(decoded.width() > 0 && decoded.height() > 0);
        }
        let dup = convert_image_sync(
            src.to_string_lossy().into_owned(),
            "jpg".into(),
            85,
            0,
            None,
        )
        .unwrap();
        assert!(dup.path.ends_with("sample (2).jpg"));

        // PNG quantized compression produces valid smaller PNG and resizes cleanly
        let compressed = convert_image_sync(
            src.to_string_lossy().into_owned(),
            "png".into(),
            55,
            160,
            Some("-compressed".into()),
        )
        .unwrap();
        assert!(compressed.output_bytes < compressed.original_bytes);
        let small = image::open(&compressed.path).unwrap();
        assert_eq!((small.width(), small.height()), (160, 100));
    }

    #[test]
    fn compresses_files_and_folders_to_valid_zip() {
        let temp = Temp::new();
        let folder = temp.path("Docs");
        fs::create_dir(&folder).unwrap();
        let text = vec![b'A'; 4096];
        fs::write(folder.join("Café.txt"), &text).unwrap();
        let res = compress_zip_sync(vec![folder.to_string_lossy().into_owned()]).unwrap();
        assert!(res.path.ends_with("Docs.zip"));
        assert!(res.output_bytes < res.original_bytes);
        let raw = fs::read(&res.path).unwrap();
        assert_eq!(&raw[..4], b"PK\x03\x04");
        assert!(raw
            .windows("Docs/Café.txt".len())
            .any(|w| w == b"Docs/Caf\xc3\xa9.txt"));
    }
}
