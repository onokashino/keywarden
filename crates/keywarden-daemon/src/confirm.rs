//! Подтверждение действия пользователем: окно `keywarden-qt --confirm` поверх всего.
//! Используется для подключения расширения, выдачи пароля новому сайту и подписи SSH-ключом.

use serde::Serialize;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Deny,
    Once,
    Always,
}

#[derive(Debug, Clone, Serialize)]
pub struct Prompt {
    pub title: String,
    pub text: String,
    /// зачем программе секрет, с её собственных слов: окно показывает это отдельно
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// показывать ли кнопку «Разрешить всегда»
    pub allow_always: bool,
    /// «всегда» означает N минут (SSH): так и подписать кнопку
    #[serde(skip_serializing_if = "Option::is_none")]
    pub always_minutes: Option<u32>,
    /// сколько ещё вопросов ждёт за этим: окно показывает число и «Отказать всем»
    #[serde(skip_serializing_if = "is_zero")]
    pub queued: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Чем кончился показ окна: ответ, отказ всей очереди или молчание до тайм-аута.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Answer(Decision),
    DenyAll,
    TimedOut,
}

const TIMEOUT: Duration = Duration::from_secs(60);

/// Блокирующий вызов: ждёт ответа пользователя (не дольше минуты, потом отказ).
/// Служба спрашивает через `gate::ask`: там очередь и слияние одинаковых вопросов.
#[cfg(test)]
pub fn ask(command: Option<&[String]>, prompt: &Prompt) -> Decision {
    match ask_outcome(command, prompt) {
        Outcome::Answer(decision) => decision,
        Outcome::DenyAll | Outcome::TimedOut => Decision::Deny,
    }
}

/// Показать окно и дождаться ответа. Код выхода окна: 11 всегда, 10 только сейчас,
/// 12 отказать всей очереди, остальное отказ.
pub fn ask_outcome(command: Option<&[String]>, prompt: &Prompt) -> Outcome {
    let json = serde_json::to_string(prompt).expect("сериализуется");
    let mut cmd = match command {
        Some([prog, args @ ..]) => {
            let mut c = Command::new(prog);
            c.args(args);
            c
        }
        _ => {
            let mut c = Command::new(ui_binary());
            c.arg("--confirm");
            c
        }
    };
    cmd.arg(&json);
    let Ok(child) = cmd
        .spawn()
        .map_err(|e| tracing::warn!("окно подтверждения не запустилось: {e}"))
    else {
        return Outcome::Answer(Decision::Deny);
    };
    match wait(child, TIMEOUT) {
        None => Outcome::TimedOut,
        Some(status) => match status.code() {
            Some(11) => Outcome::Answer(Decision::Always),
            Some(10) => Outcome::Answer(Decision::Once),
            Some(12) => Outcome::DenyAll,
            _ => Outcome::Answer(Decision::Deny),
        },
    }
}

/// Дождаться выхода процесса; по тайм-ауту он убивается и возвращается None.
pub(crate) fn wait(
    mut child: std::process::Child,
    timeout: Duration,
) -> Option<std::process::ExitStatus> {
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Запустить окно и не ждать его: статус завершения забирает отдельный поток.
/// Без этого каждое закрытое окно остаётся у демона процессом-зомби до его выхода.
pub fn spawn_detached(cmd: &mut Command) -> std::io::Result<u32> {
    let mut child = cmd.spawn()?;
    let pid = child.id();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

/// Программа со всеми окнами Keywarden: главное, лаунчер, подтверждение, разблокировка, кошелёк.
pub const UI: &str = "keywarden-qt";

pub fn ui_binary() -> PathBuf {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    pick_ui(dir.as_deref())
}

/// Программа окон рядом со службой, иначе из PATH.
fn pick_ui(dir: Option<&std::path::Path>) -> PathBuf {
    dir.map(|d| d.join(format!("{UI}{}", std::env::consts::EXE_SUFFIX)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(UI))
}

/// Путь для команды `sh` в тестах: обратные черты Windows оболочка приняла бы за экранирование.
#[cfg(test)]
pub(crate) fn shell_path(path: &std::path::Path) -> String {
    path.display().to_string().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt() -> Prompt {
        Prompt {
            title: "t".into(),
            text: "x".into(),
            reason: None,
            allow_always: true,
            always_minutes: None,
            queued: 0,
        }
    }

    #[test]
    fn windows_are_taken_from_beside_the_service_or_from_path() {
        let dir = tempfile::tempdir().unwrap();
        let exe = |name: &str| {
            dir.path()
                .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
        };
        assert_eq!(pick_ui(Some(dir.path())), PathBuf::from(UI));
        std::fs::write(exe(UI), "").unwrap();
        assert_eq!(pick_ui(Some(dir.path())), exe(UI));
        assert_eq!(pick_ui(None), PathBuf::from(UI));
    }

    #[test]
    fn exit_codes() {
        let sh = |code: &str| {
            vec![
                "sh".to_string(),
                "-c".into(),
                format!("exit {code}"),
                "sh".into(),
            ]
        };
        assert_eq!(ask(Some(&sh("11")), &prompt()), Decision::Always);
        assert_eq!(ask(Some(&sh("10")), &prompt()), Decision::Once);
        assert_eq!(ask(Some(&sh("1")), &prompt()), Decision::Deny);
        assert_eq!(
            ask(Some(&["/нет/такой/программы".to_string()]), &prompt()),
            Decision::Deny
        );
        assert_eq!(ask_outcome(Some(&sh("12")), &prompt()), Outcome::DenyAll);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod reap_tests {
    use super::*;

    /// Состояние процесса из /proc: `None`, когда процесса уже нет.
    fn state(pid: u32) -> Option<String> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // после имени в скобках идёт состояние
        let rest = stat.rsplit_once(") ")?.1;
        rest.split(' ').next().map(str::to_string)
    }

    // смотрим именно на свой процесс: соседние тесты в это же время запускают и ждут свои
    #[test]
    fn detached_window_leaves_no_zombie() {
        let pid = spawn_detached(Command::new("sh").args(["-c", "exit 0"])).unwrap();
        for _ in 0..50 {
            if state(pid).is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("процесс {pid} не забран: состояние {:?}", state(pid));
    }
}
