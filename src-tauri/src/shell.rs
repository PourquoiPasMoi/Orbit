use windows::{
    core::HSTRING,
    Win32::{
        System::{
            Com::IDataObject,
            Ole::{IDropSource, DROPEFFECT_COPY},
        },
        UI::Shell::{
            BHID_DataObject, Common::ITEMIDLIST, ILCreateFromPathW, ILFree,
            SHCreateShellItemArrayFromIDLists, SHDoDragDrop,
        },
    },
};

struct Items(Vec<*const ITEMIDLIST>);
impl Drop for Items {
    fn drop(&mut self) {
        for ptr in &self.0 {
            unsafe { ILFree(Some(*ptr)) }
        }
    }
}

// Run on the webview STA. The shell supplies CF_HDROP and its normal drag image.
#[tauri::command]
pub fn start_drag(paths: Vec<String>, window: tauri::WebviewWindow) -> Result<(), String> {
    if paths.is_empty() || paths.len() > 2048 {
        return Err("Select up to 2,048 items to drag".into());
    }
    let mut ids = Items(Vec::new());
    for p in paths {
        if !std::path::Path::new(&p).is_absolute() || p.contains('\0') {
            return Err("Invalid path".into());
        }
        let id = unsafe { ILCreateFromPathW(&HSTRING::from(p)) };
        if id.is_null() {
            return Err("Windows couldn't prepare the selected file".into());
        }
        ids.0.push(id);
    }
    let hwnd = window.hwnd().map_err(|e| e.to_string())?;
    unsafe {
        let items = SHCreateShellItemArrayFromIDLists(&ids.0).map_err(|e| e.to_string())?;
        let data: IDataObject = items
            .BindToHandler(None, &BHID_DataObject)
            .map_err(|e| e.to_string())?;
        SHDoDragDrop(
            Some(windows::Win32::Foundation::HWND(hwnd.0)),
            &data,
            None::<&IDropSource>,
            DROPEFFECT_COPY,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}
#[tauri::command]
pub fn open_with(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{
        SHOpenWithDialog, OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OPENASINFO,
    };
    let p = std::path::Path::new(&path);
    if !p.is_absolute() || path.contains('\0') || !p.is_file() {
        return Err("Select a file".into());
    }
    let wide: Vec<_> = path.encode_utf16().chain(Some(0)).collect();
    let info = OPENASINFO {
        pcszFile: wide.as_ptr(),
        pcszClass: std::ptr::null(),
        oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION,
    };
    let hwnd = window.hwnd().map_err(|e| e.to_string())?;
    let result = unsafe { SHOpenWithDialog(hwnd.0, &info) };
    if result < 0 && result as u32 != 0x800704c7 {
        return Err(format!("Open with failed ({result:X})"));
    }
    Ok(())
}

pub fn exe_icon(path: &std::path::Path) -> Result<image::RgbaImage, String> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Graphics::Gdi::*,
        UI::{
            Shell::ExtractIconExW,
            WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL},
        },
    };
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut icon = null_mut();
    // Extract resources without starting the program. Render into a top-down BGRA bitmap.
    unsafe {
        ExtractIconExW(wide.as_ptr(), 0, &mut icon, null_mut(), 1);
        if icon.is_null() {
            return Err("No application icon".into());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 48,
                biHeight: -48,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(null_mut());
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut result = None;
        if !bmp.is_null() && !dc.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bmp);
            if !old.is_null() {
                std::ptr::write_bytes(bits.cast::<u8>(), 0, 48 * 48 * 4);
                if DrawIconEx(dc, 0, 0, icon, 48, 48, 0, null_mut(), DI_NORMAL) != 0 {
                    GdiFlush();
                    let mut pixels =
                        std::slice::from_raw_parts(bits.cast::<u8>(), 48 * 48 * 4).to_vec();
                    let opaque = pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
                    for p in pixels.as_chunks_mut::<4>().0 {
                        p.swap(0, 2);
                        if opaque && p[..3] != [0, 0, 0] {
                            p[3] = 255
                        }
                    }
                    result = image::RgbaImage::from_raw(48, 48, pixels);
                }
                SelectObject(dc, old);
            }
        }
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        DestroyIcon(icon);
        result.ok_or_else(|| "Icon unavailable".to_string())
    }
}
#[test]
fn reads_executable_icon() {
    let path = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("explorer.exe");
    let image = exe_icon(&path).unwrap();
    assert!(image.pixels().any(|p| p[3] != 0));
}
