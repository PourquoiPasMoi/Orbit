//! Per-user folder associations. Only these named values may be written or restored.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::PathBuf,
};
use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ},
    types::ToRegValue,
    RegKey,
};

const SHORTCUT: &str = r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\OpenNewWindow\command";
const VERB: &str = "Orbit.Open";
struct Change {
    key: String,
    name: &'static str,
    value: String,
}
fn plan(exe: &str) -> Vec<Change> {
    let mut ops = Vec::new();
    let mut put = |key: String, name, value| ops.push(Change { key, name, value });
    for class in ["Directory", "Drive"] {
        let shell = format!(r"{class}\shell");
        let verb = format!(r"{shell}\{VERB}");
        // A final dot protects the closing quote if Windows substitutes a drive root.
        put(format!(r"{verb}\command"), "", format!(r#""{exe}" "%1\.""#));
        put(verb.clone(), "Icon", format!(r#""{exe}",0"#));
        put(verb, "", "Open in Orbit".into());
        put(shell, "", VERB.into());
    }
    put(SHORTCUT.into(), "", format!(r#""{exe}" --home"#));
    put(SHORTCUT.into(), "DelegateExecute", String::new());
    ops
}
#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Saved {
    value: String,
    expand: bool,
}
#[derive(Serialize, Deserialize)]
struct Backup {
    exe: String,
    originals: Vec<Option<Saved>>,
    created: Vec<String>,
}

fn optional<T>(value: io::Result<T>) -> io::Result<Option<T>> {
    match value {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn classes() -> io::Result<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Classes")
}
fn location() -> io::Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or_else(|| io::Error::other("Missing local app data folder"))?
        .join("Orbit")
        .join("associations-v1.json"))
}
fn read(base: &RegKey, c: &Change) -> io::Result<Option<Saved>> {
    let Some(key) = optional(base.open_subkey(&c.key))? else {
        return Ok(None);
    };
    let Some(raw) = optional(key.get_raw_value(c.name))? else {
        return Ok(None);
    };
    if !matches!(raw.vtype, REG_SZ | REG_EXPAND_SZ) {
        return Err(io::Error::other(
            "Unexpected registry type. Existing association preserved.",
        ));
    }
    Ok(Some(Saved {
        value: key.get_value(c.name)?,
        expand: raw.vtype == REG_EXPAND_SZ,
    }))
}
fn matches(base: &RegKey, c: &Change) -> io::Result<bool> {
    Ok(read(base, c)?.is_some_and(|s| s.value == c.value && !s.expand))
}
fn parents(key: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(key), |path| {
        path.rsplit_once('\\').map(|(parent, _)| parent)
    })
    .take_while(|k| *k != "CLSID")
}
fn load(path: &std::path::Path) -> io::Result<Option<Backup>> {
    optional(fs::read(path))?
        .map(|b| serde_json::from_slice(&b).map_err(io::Error::other))
        .transpose()
}
fn notify() {
    unsafe {
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        )
    }
}
fn revert(base: &RegKey, b: &Backup) -> io::Result<()> {
    let ops = plan(&b.exe);
    if b.originals.len() != ops.len() {
        return Err(io::Error::other("Unsupported association backup"));
    }
    for (c, old) in ops.iter().zip(&b.originals).rev() {
        // Never overwrite a new default selected outside Orbit.
        if !matches(base, c)? {
            continue;
        }
        let key = base.open_subkey_with_flags(&c.key, KEY_SET_VALUE)?;
        if let Some(s) = old {
            let mut raw = s.value.to_reg_value();
            if s.expand {
                raw.vtype = REG_EXPAND_SZ
            }
            key.set_raw_value(c.name, &raw)?;
        } else {
            key.delete_value(c.name)?
        }
    }
    // Prune only empty keys that did not exist before our changes.
    for name in &b.created {
        if !ops.iter().any(|c| parents(&c.key).any(|k| k == name)) {
            continue;
        }
        if let Some(key) = optional(base.open_subkey(name))? {
            let info = key.query_info()?;
            drop(key);
            if info.sub_keys == 0 && info.values == 0 {
                base.delete_subkey(name)?;
            }
        }
    }
    Ok(())
}
fn apply(base: &RegKey, path: &std::path::Path, exe: String, enable: bool) -> io::Result<()> {
    if let Some(b) = load(path)? {
        if enable {
            if plan(&b.exe)
                .iter()
                .all(|c| matches(base, c).unwrap_or(false))
            {
                return Ok(());
            }
            return Err(io::Error::other(
                "Integration has changed. Restore before enabling it again.",
            ));
        }
        revert(base, &b)?;
        fs::remove_file(path)?;
        return Ok(());
    }
    if !enable {
        return Ok(());
    }
    let ops = plan(&exe);
    let mut created = Vec::new();
    for c in &ops {
        for k in parents(&c.key) {
            if optional(base.open_subkey(k))?.is_none() {
                created.push(k.to_string())
            }
        }
    }
    created.sort();
    created.dedup();
    created.reverse();
    let originals = ops
        .iter()
        .map(|c| read(base, c))
        .collect::<io::Result<_>>()?;
    let backup = Backup {
        exe,
        originals,
        created,
    };
    let bytes = serde_json::to_vec_pretty(&backup)?;
    fs::create_dir_all(path.parent().unwrap())?;
    let mut file = fs::File::create_new(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    let update = || -> io::Result<()> {
        for c in &ops {
            base.create_subkey(&c.key)?.0.set_value(c.name, &c.value)?
        }
        for c in &ops {
            if !matches(base, c)? {
                return Err(io::Error::other("Could not verify Windows integration"));
            }
        }
        Ok(())
    };
    if let Err(err) = update() {
        revert(base, &backup)?;
        fs::remove_file(path)?;
        return Err(err);
    }
    Ok(())
}

#[tauri::command]
pub fn integration_status() -> Result<&'static str, String> {
    let Some(backup) = load(&location().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?
    else {
        return Ok("off");
    };
    let base = classes().map_err(|e| e.to_string())?;
    let ok = std::path::Path::new(&backup.exe).is_file()
        && plan(&backup.exe)
            .iter()
            .all(|c| matches(&base, c).unwrap_or(false));
    Ok(if ok { "on" } else { "partial" })
}
#[tauri::command]
pub fn set_integration(enabled: bool) -> Result<(), String> {
    let result = (|| -> io::Result<()> {
        let exe = std::env::current_exe()?.to_string_lossy().into_owned();
        apply(&classes()?, &location()?, exe, enabled)
    })();
    notify();
    result.map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_round_trip() -> io::Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let tag = format!(
            "OrbitTest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let key = format!(r"Software\{tag}");
        let base = hkcu.create_subkey(&key)?.0;
        let path = std::env::temp_dir().join(tag);
        let shell = base.create_subkey(r"Directory\shell")?.0;
        shell.set_value("", &"Previous")?;
        shell.set_value("Unrelated", &"Keep")?;
        let exe = r"C:\Program Files\Orbit\Orbit.exe".to_owned();
        apply(&base, &path, exe.clone(), true)?;
        apply(&base, &path, exe.clone(), true)?;
        assert_eq!(shell.get_value::<String, _>("")?, VERB);
        base.open_subkey_with_flags(r"Drive\shell", KEY_SET_VALUE)?
            .set_value("", &"NewChoice")?;
        apply(&base, &path, exe, false)?;
        assert_eq!(shell.get_value::<String, _>("")?, "Previous");
        assert_eq!(shell.get_value::<String, _>("Unrelated")?, "Keep");
        assert_eq!(
            base.open_subkey(r"Drive\shell")?
                .get_value::<String, _>("")?,
            "NewChoice"
        );
        assert!(base.open_subkey(SHORTCUT).is_err());
        assert!(!path.exists());
        hkcu.delete_subkey_all(key)
    }
}
