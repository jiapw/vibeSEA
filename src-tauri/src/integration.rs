//! OS shell integration: default-program file associations and the file
//! manager context menu. On Windows everything lives under HKCU (no admin
//! rights, fully reversible, survives as a portable app). On Linux we defer
//! to xdg-utils; on macOS defaults are user-controlled by design and we only
//! report guidance.

#[cfg(windows)]
use crate::fsops;
use serde::Serialize;

pub const CTX_EXTS: [&str; 10] =
    ["zip", "rar", "7z", "tar", "tgz", "txz", "tbz2", "cbz", "cbr", "cb7"];

#[derive(Serialize, Clone, Copy, Default)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationStatus {
    pub assoc_images: bool,
    pub assoc_videos: bool,
    pub context_menu: bool,
    pub supported: bool,
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegDeleteTreeW, RegDeleteValueW, RegGetValueW,
        RegSetValueExW, HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
    };
    use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

    const PROGID_IMAGE: &str = "VibeSEA.Image";
    const PROGID_VIDEO: &str = "VibeSEA.Video";

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn exe_path() -> String {
        std::env::current_exe()
            .ok()
            .and_then(|p| dunce::canonicalize(p).ok())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Set a REG_SZ value (`name` = None for the key's default value),
    /// creating intermediate keys as needed.
    fn set_value(subkey: &str, name: Option<&str>, data: &str) -> bool {
        unsafe {
            let mut hkey: HKEY = std::ptr::null_mut();
            let sk = wide(subkey);
            if RegCreateKeyW(HKEY_CURRENT_USER, sk.as_ptr(), &mut hkey) != ERROR_SUCCESS {
                return false;
            }
            let nm = name.map(wide);
            let data_w = wide(data);
            let ok = RegSetValueExW(
                hkey,
                nm.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                0,
                REG_SZ,
                data_w.as_ptr() as *const u8,
                (data_w.len() * 2) as u32,
            ) == ERROR_SUCCESS;
            RegCloseKey(hkey);
            ok
        }
    }

    fn read_value_at(root: HKEY, subkey: &str, name: Option<&str>) -> Option<String> {
        unsafe {
            let sk = wide(subkey);
            let nm = name.map(wide);
            let mut len: u32 = 0;
            if RegGetValueW(
                root,
                sk.as_ptr(),
                nm.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut len,
            ) != ERROR_SUCCESS
                || len == 0
            {
                return None;
            }
            let mut buf: Vec<u16> = vec![0; (len as usize).div_ceil(2)];
            if RegGetValueW(
                root,
                sk.as_ptr(),
                nm.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut _,
                &mut len,
            ) != ERROR_SUCCESS
            {
                return None;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..end]))
        }
    }

    fn read_value(subkey: &str, name: Option<&str>) -> Option<String> {
        read_value_at(HKEY_CURRENT_USER, subkey, name)
    }

    /// ProgIDs Explorer may actually build an extension's context menu from:
    /// the user's explicit choice plus the machine-wide default class. Archive
    /// types (.zip and friends) are namespace junctions — their menu comes
    /// from the ProgID's shell key, so extension-level SystemFileAssociations
    /// alone is not enough.
    fn effective_progids(ext: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Some(p) = read_value(
            &format!(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.{ext}\\UserChoice"
            ),
            Some("ProgId"),
        ) {
            out.push(p);
        }
        if let Some(p) = read_value_at(HKEY_CLASSES_ROOT, &format!(".{ext}"), None) {
            out.push(p);
        }
        out.retain(|p| !p.is_empty() && !p.starts_with("AppX"));
        out.dedup();
        out
    }

    fn delete_tree(subkey: &str) {
        unsafe {
            let sk = wide(subkey);
            RegDeleteTreeW(HKEY_CURRENT_USER, sk.as_ptr());
        }
    }

    fn delete_value(subkey: &str, name: &str) {
        unsafe {
            let mut hkey: HKEY = std::ptr::null_mut();
            let sk = wide(subkey);
            if RegCreateKeyW(HKEY_CURRENT_USER, sk.as_ptr(), &mut hkey) == ERROR_SUCCESS {
                let nm = wide(name);
                RegDeleteValueW(hkey, nm.as_ptr());
                RegCloseKey(hkey);
            }
        }
    }

    fn notify_shell() {
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
        }
    }

    /// Best effort: drop Explorer's per-extension UserChoice so the HKCU
    /// class default becomes effective. Windows re-derives it on the next
    /// "always open with" pick; we cannot write it ourselves (hash-protected).
    fn drop_user_choice(ext: &str) {
        delete_tree(&format!(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.{ext}\\UserChoice"
        ));
    }

    /// Extensions used at runtime; tests override via env to avoid touching
    /// real associations on developer machines.
    fn assoc_exts(images: bool) -> Vec<String> {
        if let Ok(over) = std::env::var("VIBESEA_ASSOC_EXTS") {
            return over.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        }
        let list: &[&str] = if images { &fsops::IMAGE_EXTENSIONS } else { &fsops::VIDEO_EXTENSIONS };
        list.iter().map(|s| s.to_string()).collect()
    }

    fn progid(images: bool) -> &'static str {
        if images { PROGID_IMAGE } else { PROGID_VIDEO }
    }

    fn write_common_app_entries(exe: &str) {
        // "Open with" registration + Default Apps capabilities plumbing.
        let app = "Software\\Classes\\Applications\\VibeSEA.exe";
        set_value(app, Some("FriendlyAppName"), "VibeSEA");
        set_value(&format!("{app}\\DefaultIcon"), None, &format!("\"{exe}\",0"));
        set_value(&format!("{app}\\shell\\open\\command"), None, &format!("\"{exe}\" \"%1\""));
        set_value("Software\\VibeSEA\\Capabilities", Some("ApplicationName"), "VibeSEA");
        set_value(
            "Software\\VibeSEA\\Capabilities",
            Some("ApplicationDescription"),
            "Fast image & video browser",
        );
        set_value("Software\\RegisteredApplications", Some("VibeSEA"), "Software\\VibeSEA\\Capabilities");
    }

    pub fn set_assoc(images: bool, on: bool) -> Result<(), String> {
        let exe = exe_path();
        if exe.is_empty() {
            return Err("cannot resolve executable path".into());
        }
        let pid = progid(images);
        let exts = assoc_exts(images);
        if on {
            write_common_app_entries(&exe);
            let base = format!("Software\\Classes\\{pid}");
            set_value(&base, None, if images { "VibeSEA Image" } else { "VibeSEA Video" });
            set_value(&format!("{base}\\DefaultIcon"), None, &format!("\"{exe}\",0"));
            set_value(&format!("{base}\\shell\\open\\command"), None, &format!("\"{exe}\" \"%1\""));
            for ext in &exts {
                let cls = format!("Software\\Classes\\.{ext}");
                // Remember what the extension pointed to before we claimed it.
                let prev = read_value(&cls, None).unwrap_or_default();
                if prev != pid {
                    set_value("Software\\VibeSEA\\Backup", Some(&format!(".{ext}")), &prev);
                }
                set_value(&cls, None, pid);
                set_value(&format!("{cls}\\OpenWithProgids"), Some(pid), "");
                set_value(
                    "Software\\VibeSEA\\Capabilities\\FileAssociations",
                    Some(&format!(".{ext}")),
                    pid,
                );
                set_value(
                    &format!("Software\\Classes\\Applications\\VibeSEA.exe\\SupportedTypes"),
                    Some(&format!(".{ext}")),
                    "",
                );
                drop_user_choice(ext);
            }
        } else {
            for ext in &exts {
                let cls = format!("Software\\Classes\\.{ext}");
                // Only restore extensions that still point at us.
                if read_value(&cls, None).as_deref() == Some(pid) {
                    let prev = read_value("Software\\VibeSEA\\Backup", Some(&format!(".{ext}")))
                        .unwrap_or_default();
                    if prev.is_empty() {
                        delete_value(&cls, "");
                    } else {
                        set_value(&cls, None, &prev);
                    }
                }
                delete_value(&format!("{cls}\\OpenWithProgids"), pid);
                delete_value("Software\\VibeSEA\\Capabilities\\FileAssociations", &format!(".{ext}"));
                delete_value("Software\\VibeSEA\\Backup", &format!(".{ext}"));
                drop_user_choice(ext);
            }
            delete_tree(&format!("Software\\Classes\\{pid}"));
            // With both media kinds unregistered, remove the Open-With /
            // Default-Apps plumbing too — a leftover Applications entry would
            // keep launching a stale exe path from "Open with…".
            let st = status();
            if !st.assoc_images && !st.assoc_videos {
                delete_tree("Software\\Classes\\Applications\\VibeSEA.exe");
                delete_tree("Software\\VibeSEA\\Capabilities");
                delete_tree("Software\\VibeSEA\\Backup");
                delete_value("Software\\RegisteredApplications", "VibeSEA");
            }
        }
        notify_shell();
        Ok(())
    }

    pub fn set_context_menu(on: bool, label: &str) -> Result<(), String> {
        let exe = exe_path();
        if exe.is_empty() {
            return Err("cannot resolve executable path".into());
        }
        let dir_key = "Software\\Classes\\Directory\\shell\\VibeSEA";
        let bg_key = "Software\\Classes\\Directory\\Background\\shell\\VibeSEA";
        // Compressed perceived-type catches archive types beyond the ProgID
        // route on stock Windows.
        let perceived_key = "Software\\Classes\\SystemFileAssociations\\compressed\\shell\\VibeSEA";
        if on {
            // Win10 + Win11 compatible static verb: MUIVerb is what Win11's
            // Explorer prefers for the caption (default value kept for
            // Win10), Icon without surrounding quotes (Win11 is picky),
            // and the command quoted the canonical way.
            let write_verb = |key: &str, arg: &str| {
                set_value(key, None, label);
                set_value(key, Some("MUIVerb"), label);
                set_value(key, Some("Icon"), &format!("{exe},0"));
                set_value(&format!("{key}\\command"), None, &format!("\"{exe}\" \"{arg}\""));
            };
            write_verb(dir_key, "%1");
            write_verb(bg_key, "%V");
            write_verb(perceived_key, "%1");
            // Archive files: verbs must live on the ProgID that actually owns
            // the type (zip & co. are namespace junctions — Explorer builds
            // their menu from the ProgID shell key, not the extension), plus
            // the extension-level SystemFileAssociations as a fallback.
            let mut touched: Vec<String> = Vec::new();
            for ext in CTX_EXTS {
                write_verb(
                    &format!("Software\\Classes\\SystemFileAssociations\\.{ext}\\shell\\VibeSEA"),
                    "%1",
                );
                for pid in effective_progids(ext) {
                    write_verb(&format!("Software\\Classes\\{pid}\\shell\\VibeSEA"), "%1");
                    if !touched.contains(&pid) {
                        touched.push(pid);
                    }
                }
            }
            set_value("Software\\VibeSEA", Some("CtxProgids"), &touched.join(";"));
            set_value("Software\\VibeSEA", Some("CtxLabel"), label);
        } else {
            delete_tree(dir_key);
            delete_tree(bg_key);
            delete_tree(perceived_key);
            for ext in CTX_EXTS {
                delete_tree(&format!("Software\\Classes\\SystemFileAssociations\\.{ext}\\shell\\VibeSEA"));
                for pid in effective_progids(ext) {
                    delete_tree(&format!("Software\\Classes\\{pid}\\shell\\VibeSEA"));
                }
            }
            // Also clear ProgIDs recorded at registration time — the default
            // handler may have changed since.
            if let Some(list) = read_value("Software\\VibeSEA", Some("CtxProgids")) {
                for pid in list.split(';').filter(|s| !s.is_empty()) {
                    delete_tree(&format!("Software\\Classes\\{pid}\\shell\\VibeSEA"));
                }
            }
            delete_value("Software\\VibeSEA", "CtxProgids");
            delete_value("Software\\VibeSEA", "CtxLabel");
        }
        notify_shell();
        Ok(())
    }

    pub fn status() -> IntegrationStatus {
        let has = |pid: &str| {
            read_value(&format!("Software\\Classes\\{pid}\\shell\\open\\command"), None).is_some()
        };
        IntegrationStatus {
            assoc_images: has(PROGID_IMAGE),
            assoc_videos: has(PROGID_VIDEO),
            context_menu: read_value(&format!("{}\\command", "Software\\Classes\\Directory\\shell\\VibeSEA"), None)
                .is_some(),
            supported: true,
        }
    }

    /// Re-point every registered command at the current exe location — a
    /// portable app can be moved between runs. Compiled out of debug builds
    /// so test binaries can never hijack a user's registration.
    pub fn heal_paths() {
        #[cfg(debug_assertions)]
        {
            return;
        }
        #[allow(unreachable_code)]
        {
            let exe = exe_path();
            if exe.is_empty() {
                return;
            }
            let cmd = read_value(
                "Software\\Classes\\Applications\\VibeSEA.exe\\shell\\open\\command",
                None,
            );
            // Missing or pointing elsewhere → (re)write. Keeping a valid
            // "Open with…" entry is harmless and self-heals moved installs.
            let openwith_stale = match &cmd {
                None => true,
                Some(c) => !c.contains(&exe),
            };
            // The context menu is checked on its own: an older exe may still
            // exist (so Open-With isn't "dead"), yet the verb should follow
            // whichever copy the user actually launches.
            let ctx_cmd = read_value("Software\\Classes\\Directory\\shell\\VibeSEA\\command", None);
            let ctx_stale = matches!(&ctx_cmd, Some(c) if !c.contains(&exe));
            if !openwith_stale && !ctx_stale {
                return;
            }
            // Repair the Open-With target unconditionally — a dangling
            // Applications entry launches a dead exe from "Open with…".
            write_common_app_entries(&exe);
            let st = status();
            if st.assoc_images {
                let _ = set_assoc(true, true);
            }
            if st.assoc_videos {
                let _ = set_assoc(false, true);
            }
            if st.context_menu {
                let label = read_value("Software\\VibeSEA", Some("CtxLabel"))
                    .unwrap_or_else(|| "View with VibeSEA".into());
                let _ = set_context_menu(true, &label);
            }
            notify_shell();
        }
    }

    /// Headless self-test used by the automated harness (never touches real
    /// media extensions): registers fake extensions, verifies the effective
    /// handler via AssocQueryStringW, unregisters, verifies cleanup.
    pub fn self_test() -> String {
        use windows_sys::Win32::UI::Shell::{AssocQueryStringW, ASSOCSTR_EXECUTABLE};
        fn effective_exe(ext: &str) -> String {
            unsafe {
                let q = wide(&format!(".{ext}"));
                let open = wide("open");
                let mut len: u32 = 0;
                AssocQueryStringW(0x40, ASSOCSTR_EXECUTABLE, q.as_ptr(), open.as_ptr(), std::ptr::null_mut(), &mut len);
                if len == 0 {
                    return String::new();
                }
                let mut buf: Vec<u16> = vec![0; len as usize];
                if AssocQueryStringW(0x40, ASSOCSTR_EXECUTABLE, q.as_ptr(), open.as_ptr(), buf.as_mut_ptr(), &mut len) != 0 {
                    return String::new();
                }
                let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                String::from_utf16_lossy(&buf[..end])
            }
        }
        let mut out = Vec::new();
        std::env::set_var("VIBESEA_ASSOC_EXTS", "vibeseaimgtest");
        let _ = set_assoc(true, true);
        out.push(format!("img-registered: {:?}", status().assoc_images));
        out.push(format!("img-effective: {}", effective_exe("vibeseaimgtest")));
        std::env::set_var("VIBESEA_ASSOC_EXTS", "vibeseavidtest");
        let _ = set_assoc(false, true);
        out.push(format!("vid-registered: {:?}", status().assoc_videos));
        let _ = set_context_menu(true, "View with VibeSEA (test)");
        out.push(format!("ctx-registered: {:?}", status().context_menu));
        out.push(format!(
            "ctx-dir-cmd: {}",
            read_value("Software\\Classes\\Directory\\shell\\VibeSEA\\command", None).unwrap_or_default()
        ));
        out.push(format!(
            "ctx-zip-cmd: {}",
            read_value("Software\\Classes\\SystemFileAssociations\\.zip\\shell\\VibeSEA\\command", None)
                .unwrap_or_default()
        ));
        let zip_pids = effective_progids("zip");
        out.push(format!("zip-progids: {zip_pids:?}"));
        for pid in &zip_pids {
            out.push(format!(
                "zip-progid-cmd[{pid}]: {}",
                read_value(&format!("Software\\Classes\\{pid}\\shell\\VibeSEA\\command"), None)
                    .unwrap_or_default()
            ));
        }
        out.push(format!(
            "ctx-perceived-cmd: {}",
            read_value(
                "Software\\Classes\\SystemFileAssociations\\compressed\\shell\\VibeSEA\\command",
                None
            )
            .unwrap_or_default()
        ));
        std::env::set_var("VIBESEA_ASSOC_EXTS", "vibeseaimgtest");
        let _ = set_assoc(true, false);
        std::env::set_var("VIBESEA_ASSOC_EXTS", "vibeseavidtest");
        let _ = set_assoc(false, false);
        let _ = set_context_menu(false, "");
        let st = status();
        out.push(format!(
            "after-cleanup: img={:?} vid={:?} ctx={:?}",
            st.assoc_images, st.assoc_videos, st.context_menu
        ));
        out.push(format!(
            "leftover-ext-cls: {:?}",
            read_value("Software\\Classes\\.vibeseaimgtest", None)
        ));
        out.push(format!(
            "leftover-zip-progid-verb: {:?}",
            effective_progids("zip").iter().find_map(|pid| read_value(
                &format!("Software\\Classes\\{pid}\\shell\\VibeSEA\\command"),
                None
            ))
        ));
        out.push(format!(
            "leftover-openwith: {:?}",
            read_value("Software\\Classes\\Applications\\VibeSEA.exe\\shell\\open\\command", None)
        ));
        out.push(format!(
            "leftover-registeredapps: {:?}",
            read_value("Software\\RegisteredApplications", Some("VibeSEA"))
        ));
        std::env::remove_var("VIBESEA_ASSOC_EXTS");
        out.join("\n")
    }
}

#[cfg(windows)]
pub use win::{heal_paths, self_test, set_assoc, set_context_menu, status};

#[cfg(target_os = "linux")]
mod nix {
    use super::*;

    fn mimes(images: bool) -> Vec<String> {
        let list: &[(&str, &str)] = if images {
            &[
                ("jpg", "image/jpeg"),
                ("png", "image/png"),
                ("gif", "image/gif"),
                ("webp", "image/webp"),
                ("avif", "image/avif"),
                ("bmp", "image/bmp"),
                ("svg", "image/svg+xml"),
                ("tiff", "image/tiff"),
                ("heic", "image/heic"),
                ("heif", "image/heif"),
                ("hdr", "image/vnd.radiance"),
                ("exr", "image/x-exr"),
            ]
        } else {
            &[
                ("mp4", "video/mp4"),
                ("webm", "video/webm"),
                ("ogv", "video/ogg"),
                ("mov", "video/quicktime"),
                ("avi", "video/x-msvideo"),
                ("mkv", "video/x-matroska"),
                ("wmv", "video/x-ms-wmv"),
                ("flv", "video/x-flv"),
                ("mpg", "video/mpeg"),
                ("3gp", "video/3gpp"),
            ]
        };
        list.iter().map(|(_, m)| m.to_string()).collect()
    }

    pub fn set_assoc(images: bool, on: bool) -> Result<(), String> {
        if !on {
            // xdg has no "unset"; users pick another default in their DE.
            return Ok(());
        }
        let desktop = "vibesea.desktop";
        let mut failed = 0;
        for m in mimes(images) {
            let ok = std::process::Command::new("xdg-mime")
                .args(["default", desktop, &m])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok {
                failed += 1;
            }
        }
        if failed > 0 {
            Err(format!("xdg-mime failed for {failed} types (is xdg-utils installed?)"))
        } else {
            Ok(())
        }
    }

    pub fn set_context_menu(_on: bool, _label: &str) -> Result<(), String> {
        Err("file-manager context menus are not standardized on Linux".into())
    }

    pub fn status() -> IntegrationStatus {
        IntegrationStatus { supported: true, ..Default::default() }
    }

    pub fn heal_paths() {}

    pub fn self_test() -> String {
        "not supported on this platform".into()
    }
}

#[cfg(target_os = "linux")]
pub use nix::{heal_paths, self_test, set_assoc, set_context_menu, status};

#[cfg(all(not(windows), not(target_os = "linux")))]
mod other {
    use super::*;

    pub fn set_assoc(_images: bool, _on: bool) -> Result<(), String> {
        Err("On macOS, choose VibeSEA via Finder: Get Info → Open with → Change All".into())
    }

    pub fn set_context_menu(_on: bool, _label: &str) -> Result<(), String> {
        Err("not supported on this platform".into())
    }

    pub fn status() -> IntegrationStatus {
        IntegrationStatus::default()
    }

    pub fn heal_paths() {}

    pub fn self_test() -> String {
        "not supported on this platform".into()
    }
}

#[cfg(all(not(windows), not(target_os = "linux")))]
pub use other::{heal_paths, self_test, set_assoc, set_context_menu, status};
