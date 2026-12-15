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
