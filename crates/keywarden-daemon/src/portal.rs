//! Автоввод в GNOME и KDE на Wayland: портал RemoteDesktop (xdg-desktop-portal).
//!
//! Виртуальной клавиатуры Wayland (её берёт wtype) в GNOME и KDE нет, а портал даёт
//! нажимать клавиши после разрешения человека: в первый раз рабочий стол спрашивает сам.
//! Разрешение запоминается (persist_mode = 2): следующий запуск службы начинает сеанс без
//! вопроса, пока человек не отзовёт разрешение в настройках рабочего стола.
//!
//! Активное окно эти рабочие столы не сообщают: запись выбирают в лаунчере, и после его
//! закрытия набор идёт в окно, которое снова получило фокус.

use futures_util::StreamExt;
use keywarden_core::autotype::Action;
use std::collections::HashMap;
use std::time::Duration;
use zbus::{Connection, Proxy};
use zbus::{OwnedObjectPath, OwnedVariant as OwnedValue, Variant as Value};

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const REMOTE: &str = "org.freedesktop.portal.RemoteDesktop";
/// SelectDevices: только клавиатура
const KEYBOARD: u32 = 1;
/// разрешение живёт, пока его не отзовут
const PERSIST: u32 = 2;

/// Рабочий стол, где печатать можно только через портал.
pub fn needed() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_uppercase();
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        && (desktop.contains("GNOME") || desktop.contains("KDE"))
}

/// Клавиша X11 (keysym) для символа: латиница и Latin-1 своим кодом, остальное Unicode.
pub fn keysym_of_char(c: char) -> u32 {
    match c {
        '\n' => 0xff0d,
        '\t' => 0xff09,
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32,
        c => 0x0100_0000 + c as u32,
    }
}

/// Keysym по имени клавиши из последовательности автоввода (имена как у wtype и xkb).
pub fn keysym_of_name(name: &str) -> Option<u32> {
    Some(match name {
        "Tab" => 0xff09,
        "Return" => 0xff0d,
        "space" => 0x20,
        "BackSpace" => 0xff08,
        "Delete" => 0xffff,
        "Insert" => 0xff63,
        "Up" => 0xff52,
        "Down" => 0xff54,
        "Left" => 0xff51,
        "Right" => 0xff53,
        "Home" => 0xff50,
        "End" => 0xff57,
        "Prior" => 0xff55,
        "Next" => 0xff56,
        "Escape" => 0xff1b,
        f if f.starts_with('F') => {
            let n: u32 = f[1..].parse().ok().filter(|n| (1..=12).contains(n))?;
            0xffbe + n - 1
        }
        _ => return None,
    })
}

fn modifier(name: &str) -> u32 {
    match name {
        "shift" => 0xffe1,
        "alt" => 0xffe9,
        "logo" | "super" => 0xffeb,
        _ => 0xffe3,
    }
}

struct Session {
    conn: Connection,
    handle: OwnedObjectPath,
}

/// Открытый сеанс портала живёт вместе со службой: каждый набор без нового вопроса.
static SESSION: tokio::sync::Mutex<Option<Session>> = tokio::sync::Mutex::const_new(None);

fn token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!("keywarden{}_{nanos}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Подписаться на ответ запроса портала до самого вызова: иначе ответ может прийти раньше.
async fn response_stream(
    conn: &Connection,
    token: &str,
) -> zbus::Result<zbus::proxy::SignalStream<'static>> {
    let sender = conn
        .unique_name()
        .map(|n| n.trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let request = Proxy::new(conn, DEST, path, "org.freedesktop.portal.Request").await?;
    request.receive_signal("Response").await
}

async fn answer(
    stream: &mut zbus::proxy::SignalStream<'static>,
) -> Result<HashMap<String, OwnedValue>, String> {
    let message = tokio::time::timeout(Duration::from_secs(120), stream.next())
        .await
        .map_err(|_| tr!("автоввод: рабочий стол не ответил на запрос разрешения").to_string())?
        .ok_or_else(|| tr!("автоввод: портал закрыл запрос").to_string())?;
    let (code, results): (u32, HashMap<String, OwnedValue>) =
        message.body().deserialize().map_err(|e| e.to_string())?;
    match code {
        0 => Ok(results),
        1 => Err(tr!("автоввод: разрешение на ввод не дано").into()),
        _ => Err(tr!("автоввод: портал отказал").into()),
    }
}

fn options(token: &str) -> HashMap<&'static str, Value<'_>> {
    HashMap::from([("handle_token", Value::from(token))])
}

/// Начать сеанс: с прежним разрешением без вопроса. Ответ: сеанс и новое разрешение.
async fn start(restore: Option<&str>) -> Result<(Session, Option<String>), String> {
    let err = |e: zbus::Error| tr!("автоввод через портал: {e}", e = e).to_string();
    let conn = Connection::session().await.map_err(err)?;
    let portal = Proxy::new(&conn, DEST, PATH, REMOTE).await.map_err(err)?;

    let t = token();
    let mut stream = response_stream(&conn, &t).await.map_err(err)?;
    let mut opts = options(&t);
    let session_token = token();
    opts.insert("session_handle_token", Value::from(session_token.as_str()));
    portal
        .call_method("CreateSession", &(opts,))
        .await
        .map_err(err)?;
    let created = answer(&mut stream).await?;
    let handle: String = created
        .get("session_handle")
        .and_then(|v| String::try_from(v.clone()).ok())
        .ok_or_else(|| tr!("автоввод: портал не создал сеанс").to_string())?;
    let handle = OwnedObjectPath::try_from(handle).map_err(|e| e.to_string())?;

    let t = token();
    let mut stream = response_stream(&conn, &t).await.map_err(err)?;
    let mut opts = options(&t);
    opts.insert("types", Value::from(KEYBOARD));
    opts.insert("persist_mode", Value::from(PERSIST));
    if let Some(saved) = restore {
        opts.insert("restore_token", Value::from(saved));
    }
    portal
        .call_method("SelectDevices", &(&handle, opts))
        .await
        .map_err(err)?;
    answer(&mut stream).await?;

    let t = token();
    let mut stream = response_stream(&conn, &t).await.map_err(err)?;
    portal
        .call_method("Start", &(&handle, "", options(&t)))
        .await
        .map_err(err)?;
    let started = answer(&mut stream).await?;
    let granted = started
        .get("devices")
        .and_then(|v| u32::try_from(v.clone()).ok())
        .unwrap_or(0);
    if granted & KEYBOARD == 0 {
        return Err(tr!("автоввод: клавиатуру не разрешили").into());
    }
    let token = started
        .get("restore_token")
        .and_then(|v| String::try_from(v.clone()).ok());
    Ok((Session { conn, handle }, token))
}

async fn press(session: &Session, keysym: u32, down: bool) -> zbus::Result<()> {
    let empty: HashMap<&str, Value<'_>> = HashMap::new();
    session
        .conn
        .call_method(
            Some(DEST),
            PATH,
            Some(REMOTE),
            "NotifyKeyboardKeysym",
            &(&session.handle, empty, keysym as i32, u32::from(down)),
        )
        .await
        .map(|_| ())
}

async fn tap(session: &Session, mods: &[&str], keysym: u32) -> zbus::Result<()> {
    for m in mods {
        press(session, modifier(m), true).await?;
    }
    press(session, keysym, true).await?;
    press(session, keysym, false).await?;
    for m in mods.iter().rev() {
        press(session, modifier(m), false).await?;
    }
    // программы теряют символы, если клавиши идут без паузы
    tokio::time::sleep(Duration::from_millis(8)).await;
    Ok(())
}

async fn play(session: &Session, actions: &[Action]) -> zbus::Result<()> {
    for a in actions {
        match a {
            Action::Text(t) => {
                for c in t.chars() {
                    tap(session, &[], keysym_of_char(c)).await?;
                }
            }
            Action::Key { name, mods } => {
                if let Some(k) = keysym_of_name(name) {
                    tap(session, mods, k).await?;
                }
            }
            Action::Chord { ch, mods } => tap(session, mods, keysym_of_char(*ch)).await?,
            Action::Delay(ms) => tokio::time::sleep(Duration::from_millis(*ms)).await,
        }
    }
    Ok(())
}

/// Набрать действия через портал. `restore`: разрешение с прошлого раза. Ответ: новое
/// разрешение, если рабочий стол его выдал (его стоит сохранить).
pub async fn type_actions(
    actions: &[Action],
    restore: Option<String>,
) -> Result<Option<String>, String> {
    let mut slot = SESSION.lock().await;
    let mut fresh = None;
    if slot.is_none() {
        let (session, token) = start(restore.as_deref()).await?;
        *slot = Some(session);
        fresh = token;
    }
    let session = slot.as_ref().expect("сеанс открыт выше");
    if let Err(e) = play(session, actions).await {
        // сеанс закрыли (человек отозвал разрешение): в следующий раз начнём заново
        *slot = None;
        return Err(tr!("автоввод через портал: {e}", e = e));
    }
    Ok(fresh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_and_keys_map_to_keysyms() {
        assert_eq!(keysym_of_char('a'), 0x61);
        assert_eq!(keysym_of_char('Z'), 0x5a);
        assert_eq!(keysym_of_char('é'), 0xe9);
        assert_eq!(keysym_of_char('ж'), 0x0100_0436);
        assert_eq!(keysym_of_char('\n'), 0xff0d);
        assert_eq!(keysym_of_name("Tab"), Some(0xff09));
        assert_eq!(keysym_of_name("F12"), Some(0xffc9));
        assert_eq!(keysym_of_name("F13"), None);
        assert_eq!(keysym_of_name("Prior"), Some(0xff55));
        assert_eq!(modifier("ctrl"), 0xffe3);
    }
}
