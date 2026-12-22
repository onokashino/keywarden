//! Скрыть окна приложения от записи и демонстрации экрана.
//!
//! Windows умеет сам: окно пропадает из любой записи и снимков. macOS умеет частично: новые
//! программы записи (ScreenCaptureKit, macOS 15 и новее) флаг не слушают. В Linux на Wayland
//! окно скрывает только композитор по своему правилу: правило для niri приложение пишет в
//! отдельный файл рядом с конфигом; в остальных окружениях способа нет.

use crate::platform;
use crate::tr;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Что система может сделать с окном.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Support {
    /// окно пропадает из любой записи
    Full,
    /// только из старых программ записи
    Partial,
    /// правило в конфиге композитора (niri)
    Compositor,
    None,
}

/// Окно сообщило, что сессия идёт в niri. У службы, запущенной systemd, переменной
/// `NIRI_SOCKET` может не быть, а правило в конфиг композитора пишет именно она.
static NIRI_SESSION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn assume_niri() {
    NIRI_SESSION.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn in_niri() -> bool {
    std::env::var_os("NIRI_SOCKET").is_some()
        || NIRI_SESSION.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn support() -> Support {
    if cfg!(windows) {
        Support::Full
    } else if cfg!(target_os = "macos") {
        Support::Partial
    } else if in_niri() && niri_dir().is_some() {
        Support::Compositor
    } else {
        Support::None
    }
}

/// Скрыты ли окна приложения (`keywarden` или `keywarden-wallet`). Где скрывает сама система,
/// это настройка (по умолчанию включена); в niri правда в его конфиге.
pub fn enabled(app: &str) -> bool {
    match support() {
        Support::Full | Support::Partial => prefs().get(app).copied().unwrap_or(true),
        Support::Compositor => niri_dir().is_some_and(|dir| niri_enabled(&dir, app)),
        Support::None => false,
    }
}

pub fn set(app: &str, on: bool) -> Result<(), String> {
    match support() {
        Support::Full | Support::Partial => {
            let mut all = prefs();
            all.insert(app.to_string(), on);
            let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(platform::config_dir()).map_err(|e| e.to_string())?;
            std::fs::write(prefs_file(), text).map_err(|e| e.to_string())
        }
        Support::Compositor => {
            let dir = niri_dir().ok_or(tr!("конфиг niri не найден"))?;
            niri_set(&dir, app, on, &|config| {
                std::process::Command::new("niri")
                    .arg("validate")
                    .arg("-c")
                    .arg(config)
                    .output()
                    .is_ok_and(|o| o.status.success())
            })
        }
        Support::None => Err(tr!("в этом окружении скрыть окна нельзя").into()),
    }
}

/// Пояснение к переключателю: что именно получится в этой системе.
pub fn hint() -> &'static str {
    match support() {
        Support::Full => tr!("Окон не видно в записи, демонстрации экрана и на снимках"),
        Support::Partial => {
            tr!("Работает не во всех программах записи: новые окно всё равно видят")
        }
        Support::Compositor => {
            tr!("Добавляет правило в конфиг niri: в записи на месте окон чёрный прямоугольник")
        }
        Support::None => tr!("В этом окружении приложение не может скрыть свои окна"),
    }
}

fn prefs_file() -> PathBuf {
    platform::config_dir().join("capture.json")
}

fn prefs() -> BTreeMap<String, bool> {
    std::fs::read_to_string(prefs_file())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Каталог конфига niri, если в нём есть `config.kdl`.
fn niri_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| platform::home().join(".config"))
        .join("niri");
    dir.join("config.kdl").is_file().then_some(dir)
}

fn niri_file(app: &str) -> String {
    format!("{app}-capture.kdl")
}

fn niri_include(app: &str) -> String {
    format!("include \"{}\"", niri_file(app))
}

/// Правила niri для окон приложения. Окна поверх всех (поиск, подтверждение, разблокировка)
/// у Keywarden идут через layer-shell, им нужно своё правило.
fn niri_rules(app: &str) -> String {
    let mut text = format!(
        "// Written by Keywarden (Settings: hide from screen capture). Rewritten on every change.\n\
         window-rule {{\n    match app-id=\"^{app}$\"\n    block-out-from \"screen-capture\"\n}}\n"
    );
    if app == "keywarden" {
        text.push_str(
            "layer-rule {\n    match namespace=\"^keywarden-launcher$\"\n    block-out-from \"screen-capture\"\n}\n",
        );
    }
    text
}

fn niri_enabled(dir: &Path, app: &str) -> bool {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    read(&niri_file(app)).contains("block-out-from")
        && read("config.kdl")
            .lines()
            .any(|line| line.trim() == niri_include(app))
}

/// Включить или выключить правило. Конфиг, который niri после правки не принимает,
/// возвращается как был: сломанный конфиг оставил бы человека без его настроек.
fn niri_set(dir: &Path, app: &str, on: bool, valid: &dyn Fn(&Path) -> bool) -> Result<(), String> {
    let (config, file) = (dir.join("config.kdl"), dir.join(niri_file(app)));
    let before = std::fs::read_to_string(&config).map_err(|e| e.to_string())?;
    let rules = std::fs::read_to_string(&file).ok();
    let included = before.lines().any(|line| line.trim() == niri_include(app));
    if !on {
        // строка include остаётся: пустой файл ничего не делает, а конфиг лишний раз не трогаем
        return match included || rules.is_some() {
            true => std::fs::write(&file, "// Keywarden: hiding from screen capture is off.\n")
                .map_err(|e| e.to_string()),
            false => Ok(()),
        };
    }
    std::fs::write(&file, niri_rules(app)).map_err(|e| e.to_string())?;
    if !included {
        let gap = if before.ends_with('\n') { "" } else { "\n" };
        std::fs::write(&config, format!("{before}{gap}{}\n", niri_include(app)))
            .map_err(|e| e.to_string())?;
    }
    if valid(&config) {
        return Ok(());
    }
    std::fs::write(&config, before).map_err(|e| e.to_string())?;
    match rules {
        Some(text) => std::fs::write(&file, text).map_err(|e| e.to_string())?,
        None => std::fs::remove_file(&file).map_err(|e| e.to_string())?,
    }
    Err(tr!("niri не принял правило, конфиг оставлен как был").into())
}

/// Windows: окно пропадает из записи экрана и снимков (WDA_EXCLUDEFROMCAPTURE, Windows 10 2004
/// и новее; на старых вызов просто ничего не меняет).
#[cfg(windows)]
pub fn hide_hwnd(hwnd: isize, on: bool) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowDisplayAffinity(hwnd: isize, affinity: u32) -> i32;
    }
    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;
    // SAFETY: вызов Win32 с описателем живого окна и числовым флагом, указателей нет
    unsafe { SetWindowDisplayAffinity(hwnd, if on { WDA_EXCLUDEFROMCAPTURE } else { 0 }) };
}

/// macOS: `[[view window] setSharingType:]`, 0 = NSWindowSharingNone, 1 = только чтение
/// (обычное окно). Звать из главного потока.
///
/// # Safety
/// `view` должен быть указателем на живой NSView.
#[cfg(target_os = "macos")]
pub unsafe fn hide_ns_view(view: *mut std::ffi::c_void, on: bool) {
    use std::ffi::{c_char, c_void};
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_msgSend();
        fn sel_registerName(name: *const c_char) -> *mut c_void;
    }
    type Get = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
    type Set = unsafe extern "C" fn(*mut c_void, *mut c_void, usize);
    // SAFETY: objc_msgSend зовут через указатель с точной подписью метода; view живой по
    // условию, окна у него может не быть, и тогда выходим
    unsafe {
        let get: Get = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let set: Set = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let window = get(view, sel_registerName(c"window".as_ptr()));
        if !window.is_null() {
            set(
                window,
                sel_registerName(c"setSharingType:".as_ptr()),
                usize::from(!on),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_with(config: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.kdl"), config).unwrap();
        dir
    }

    #[test]
    fn rule_is_added_once_and_turned_off_without_touching_the_config() {
        let dir = dir_with("binds {}");
        let read = || std::fs::read_to_string(dir.path().join("config.kdl")).unwrap();
        niri_set(dir.path(), "keywarden", true, &|_| true).unwrap();
        niri_set(dir.path(), "keywarden", true, &|_| true).unwrap();
        assert_eq!(read(), "binds {}\ninclude \"keywarden-capture.kdl\"\n");
        assert!(niri_enabled(dir.path(), "keywarden"));
        // у кошелька свой файл и своя строка
        assert!(!niri_enabled(dir.path(), "keywarden-wallet"));
        let rules = std::fs::read_to_string(dir.path().join("keywarden-capture.kdl")).unwrap();
        assert!(rules.contains("match app-id=\"^keywarden$\"") && rules.contains("layer-rule"));
        assert!(!niri_rules("keywarden-wallet").contains("layer-rule"));

        let before = read();
        niri_set(dir.path(), "keywarden", false, &|_| true).unwrap();
        assert!(!niri_enabled(dir.path(), "keywarden"));
        assert_eq!(read(), before);
    }

    #[test]
    fn rejected_rule_leaves_the_config_as_it_was() {
        let dir = dir_with("binds {}\n");
        assert!(niri_set(dir.path(), "keywarden", true, &|_| false).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config.kdl")).unwrap(),
            "binds {}\n"
        );
        assert!(!dir.path().join("keywarden-capture.kdl").exists());
        // выключение там, где ничего не включали, файлов не создаёт
        niri_set(dir.path(), "keywarden", false, &|_| true).unwrap();
        assert!(!dir.path().join("keywarden-capture.kdl").exists());
    }
}
