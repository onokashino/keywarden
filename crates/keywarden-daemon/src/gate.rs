//! Окна, которые служба открывает сама: не больше одного окна разблокировки и одного
//! подтверждения разом. Программы просят секреты, когда им вздумается, в том числе пока
//! человека нет за компьютером; без этих правил окна копятся сотнями. Правила: docs/prompts.md.

use crate::confirm::{self, Decision, Outcome, Prompt};
use crate::state::Daemon;
use keywarden_core::ipc::Event;
use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, oneshot};

/// Окно закрыли без разблокировки: столько времени новые запросы получают отказ без окна.
const DISMISS_PAUSE: Duration = Duration::from_secs(60);
/// Окно разблокировки, к которому никто не подошёл, закрывается само.
const WINDOW_LIFE: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Unlock {
    /// кто ждёт разблокировки: (номер запроса, причина для окна)
    waiting: Vec<(u64, String)>,
    window: bool,
    dismissed: Option<Instant>,
}

#[derive(Default)]
struct Queue {
    /// кто ещё ждёт ответа на вопрос с таким ключом, кроме того, кто его задаёт
    followers: HashMap<String, Vec<oneshot::Sender<Decision>>>,
    /// сколько вопросов ждёт своей очереди на показ
    waiting: usize,
    /// растёт, когда очередь сброшена: кто встал в неё раньше, получает отказ без окна
    flushed: u64,
}

/// Состояние окон одной службы; живёт в `Daemon`.
#[derive(Default)]
pub struct Gate {
    unlock: Mutex<Unlock>,
    /// окно разблокировки закрылось
    closed: Notify,
    queue: Mutex<Queue>,
    /// окно подтверждения на экране одно; ждущие получают его по очереди
    screen: tokio::sync::Mutex<()>,
    next: AtomicU64,
}

impl Gate {
    fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Причины тех, кто сейчас ждёт разблокировки, без повторов: их показывает окно.
    pub fn unlock_waiters(&self) -> Vec<String> {
        let state = self.unlock.lock().unwrap_or_else(|e| e.into_inner());
        let mut reasons: Vec<String> = vec![];
        for (_, reason) in &state.waiting {
            if !reasons.contains(reason) {
                reasons.push(reason.clone());
            }
        }
        reasons
    }

    /// Спросить человека. Окна показываются по одному, в порядке поступления.
    /// `merge`: одинаковые вопросы, пока они ждут, это один вопрос с одним ответом на всех.
    /// Для подписей `merge` выключен: каждая подпись спрашивается отдельно.
    pub async fn ask(
        &self,
        command: Option<Vec<String>>,
        mut prompt: Prompt,
        merge: bool,
    ) -> Decision {
        let key = if merge {
            format!(
                "{}\n{}\n{:?}\n{}",
                prompt.title, prompt.text, prompt.reason, prompt.allow_always
            )
        } else {
            format!("#{}", self.next_id())
        };
        let joined = {
            let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            match queue.followers.get_mut(&key) {
                // такой вопрос уже ждёт или показан: присоединяемся к его ответу
                Some(followers) => {
                    let (answer, reply) = oneshot::channel();
                    followers.push(answer);
                    Ok(reply)
                }
                None => {
                    queue.followers.insert(key.clone(), vec![]);
                    queue.waiting += 1;
                    Err(queue.flushed)
                }
            }
        };
        let enqueued_at = match joined {
            Ok(reply) => return reply.await.unwrap_or(Decision::Deny),
            Err(flushed) => flushed,
        };
        let turn = self.screen.lock().await;
        let skip = {
            let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            queue.waiting -= 1;
            prompt.queued = queue.waiting;
            queue.flushed != enqueued_at
        };
        let outcome = if skip {
            Outcome::Answer(Decision::Deny)
        } else {
            tokio::task::spawn_blocking(move || confirm::ask_outcome(command.as_deref(), &prompt))
                .await
                .unwrap_or(Outcome::Answer(Decision::Deny))
        };
        let decision = {
            let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            let decision = match outcome {
                Outcome::Answer(decision) => decision,
                // «отказать всем» и молчание (человека нет): очередь не показываем
                Outcome::DenyAll | Outcome::TimedOut => {
                    queue.flushed += 1;
                    Decision::Deny
                }
            };
            for follower in queue.followers.remove(&key).unwrap_or_default() {
                let _ = follower.send(decision);
            }
            decision
        };
        drop(turn);
        decision
    }
}

/// Попросить человека разблокировать базу и подождать не дольше `patience`.
/// Окно одно на всех просящих; `reason` попадает в список ожидающих.
pub async fn unlock(daemon: &Arc<Daemon>, reason: String, patience: Duration) -> bool {
    unlock_with(daemon, reason, patience, |reason| {
        let mut window = Command::new(confirm::ui_binary());
        window.arg("--unlock").arg(reason);
        window
    })
    .await
}

async fn unlock_with(
    daemon: &Arc<Daemon>,
    reason: String,
    patience: Duration,
    window: impl FnOnce(&str) -> Command,
) -> bool {
    let gate = &daemon.gate;
    // подписка раньше проверки: разблокировку между ними нельзя пропустить
    let mut events = daemon.events.subscribe();
    let closed = gate.closed.notified();
    tokio::pin!(closed);
    let id = gate.next_id();
    {
        let mut state = gate.unlock.lock().unwrap_or_else(|e| e.into_inner());
        if daemon.is_unlocked() {
            return true;
        }
        if state
            .dismissed
            .is_some_and(|at| at.elapsed() < DISMISS_PAUSE)
        {
            return false;
        }
        state.waiting.push((id, reason.clone()));
        if !state.window {
            state.window = true;
            open_window(daemon.clone(), window(&reason));
        }
        // ждём закрытия именно этого окна, а не предыдущего
        closed.as_mut().enable();
    }
    let done = async {
        loop {
            tokio::select! {
                event = events.recv() => match event {
                    Ok(Event::Unlocked) | Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    _ => {}
                },
                _ = &mut closed => break,
            }
        }
    };
    let _ = tokio::time::timeout(patience, done).await;
    gate.unlock
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .waiting
        .retain(|(waiter, _)| *waiter != id);
    daemon.is_unlocked()
}

/// Окно живёт в своём потоке: его закрытие (или тайм-аут) отпускает всех ожидающих.
fn open_window(daemon: Arc<Daemon>, mut window: Command) {
    std::thread::spawn(move || {
        match window.spawn() {
            Ok(child) => {
                confirm::wait(child, WINDOW_LIFE);
            }
            Err(e) => tracing::warn!("окно разблокировки не запустилось: {e}"),
        }
        let mut state = daemon.gate.unlock.lock().unwrap_or_else(|e| e.into_inner());
        state.window = false;
        // закрыли, не открыв базу: «не сейчас», новые окна пока не показываем
        state.dismissed = (!daemon.is_unlocked()).then(Instant::now);
        drop(state);
        daemon.gate.closed.notify_waiters();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Команда подтверждения: дописать строку в журнал, подождать, выйти с кодом.
    fn command(log: &std::path::Path, sleep: &str, code: u8) -> Option<Vec<String>> {
        Some(vec![
            "sh".into(),
            "-c".into(),
            format!(
                "echo \"$1\" >> {}; sleep {sleep}; exit {code}",
                crate::confirm::shell_path(log)
            ),
            "confirm".into(),
        ])
    }

    fn prompt(text: &str) -> Prompt {
        Prompt {
            title: "t".into(),
            text: text.into(),
            reason: None,
            allow_always: true,
            always_minutes: None,
            queued: 0,
        }
    }

    fn shown(log: &std::path::Path) -> Vec<String> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn confirmations_queue_merge_and_flush() {
        let dir = tempfile::tempdir().unwrap();
        let gate = Gate::default();
        let ask = |command, prompt, merge| gate.ask(command, prompt, merge);

        // одинаковые вопросы: одно окно, ответ всем
        let log = dir.path().join("same");
        let ask_same = || ask(command(&log, "0.3", 10), prompt("same"), true);
        let (a, b, c) = tokio::join!(ask_same(), ask_same(), ask_same());
        assert_eq!((a, b, c), (Decision::Once, Decision::Once, Decision::Once));
        assert_eq!(shown(&log).len(), 1);

        // подписи не сливаются: три вопроса, три окна, по одному
        let log = dir.path().join("sign");
        let sign = || ask(command(&log, "0.2", 10), prompt("sign"), false);
        let started = Instant::now();
        tokio::join!(sign(), sign(), sign());
        assert_eq!(shown(&log).len(), 3);
        assert!(
            started.elapsed() >= Duration::from_millis(600),
            "окна шли по одному"
        );

        // окно знает длину очереди; «отказать всем» (код 12) снимает её без показа
        let log = dir.path().join("flush");
        let first = ask(command(&log, "0.3", 12), prompt("first"), true);
        let later = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            tokio::join!(
                ask(command(&log, "0", 10), prompt("second"), true),
                ask(command(&log, "0", 10), prompt("third"), true)
            )
        };
        let (first, (second, third)) = tokio::join!(first, later);
        assert_eq!(
            (first, second, third),
            (Decision::Deny, Decision::Deny, Decision::Deny)
        );
        assert_eq!(shown(&log).len(), 1, "очередь не показывалась");

        // следующий вопрос после сброса очереди задаётся как обычно
        let log = dir.path().join("after");
        assert_eq!(
            ask(command(&log, "0", 11), prompt("after"), true).await,
            Decision::Always
        );
        // окно, перед которым кто-то ждёт, знает, сколько их
        let log = dir.path().join("count");
        let first = ask(command(&log, "0.3", 10), prompt("a"), true);
        let later = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            tokio::join!(
                ask(command(&log, "0", 10), prompt("b"), true),
                ask(command(&log, "0", 10), prompt("c"), true)
            )
        };
        tokio::join!(first, later);
        let lines = shown(&log);
        assert_eq!(lines.len(), 3);
        // текст вопроса сверяем только там, где `sh` получает его аргументом как есть:
        // в Windows до оболочки он доходит пустым
        if cfg!(unix) {
            assert!(!lines[0].contains("queued"));
            assert!(lines[1].contains("\"queued\":1"), "{}", lines[1]);
            assert!(!lines[2].contains("queued"));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_unlock_window_for_everyone() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = crate::config::Config {
            database: Some(dir.path().join("нет.kdbx")),
            ..Default::default()
        };
        let daemon = Daemon::new(cfg, dir.path().join("config.toml"));
        let log = dir.path().join("windows");
        let window = |reason: &str| {
            let mut c = Command::new("sh");
            c.arg("-c")
                .arg(format!(
                    "echo \"$1\" >> {}; sleep 0.4",
                    crate::confirm::shell_path(&log)
                ))
                .arg("unlock")
                .arg(reason);
            c
        };
        let patience = Duration::from_secs(5);
        let first = unlock_with(&daemon, "keyring".into(), patience, window);
        let second = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(daemon.gate.unlock_waiters(), vec!["keyring".to_string()]);
            unlock_with(&daemon, "ssh".into(), patience, window).await
        };
        let started = Instant::now();
        let (a, b) = tokio::join!(first, second);
        // базу никто не открыл: оба получили отказ, когда окно закрылось, а не через 5 секунд
        assert!(!a && !b);
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(shown(&log), vec!["keyring".to_string()], "окно было одно");
        assert!(daemon.gate.unlock_waiters().is_empty());
        // окно закрыли без разблокировки: следующий запрос получает отказ сразу и без окна
        let started = Instant::now();
        assert!(!unlock_with(&daemon, "again".into(), patience, window).await);
        assert!(started.elapsed() < Duration::from_millis(200));
        assert_eq!(shown(&log).len(), 1);
    }
}
