//! Журнал кошелька: что он делает прямо сейчас. Запросы к серверам сетей, обращения к
//! Keywarden, сообщения самой программы.
//!
//! В журнал не попадает ничего секретного. Пароли и PIN сюда не пишутся, а адреса, номера
//! транзакций и подписанные данные сокращаются до начала и конца: по журналу, отданному
//! другому человеку, кошелёк не собрать по адресам. Живёт только в памяти.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub at: String,
    pub level: Level,
    pub text: String,
}

/// Сколько последних строк хранится.
const KEEP: usize = 3000;

static LINES: Mutex<VecDeque<Line>> = Mutex::new(VecDeque::new());
/// Растёт с каждой строкой: окно по нему понимает, что пора перерисоваться.
static VERSION: AtomicU64 = AtomicU64::new(0);

/// Сократить всё, что похоже на адрес, номер транзакции, ключ или подписанные данные:
/// длинные слитные куски из букв и цифр. Обычные слова и числа остаются как есть.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        let n = token.chars().count();
        let mixed = token.chars().any(|c| c.is_ascii_digit())
            && token.chars().any(|c| c.is_ascii_alphabetic());
        if n >= 24 && mixed {
            let head: String = token.chars().take(6).collect();
            let tail: String = token.chars().skip(n - 4).collect();
            out.push_str(&format!("{head}…{tail}"));
        } else {
            out.push_str(token);
        }
        token.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            token.push(c);
        } else {
            flush(&mut token, &mut out);
            out.push(c);
        }
    }
    flush(&mut token, &mut out);
    out
}

/// Записать строку. Текст сокращается здесь, в одном месте: забыть об этом нельзя.
pub fn note(level: Level, text: impl AsRef<str>) {
    let line = Line {
        at: chrono::Local::now().format("%H:%M:%S%.3f").to_string(),
        level,
        text: redact(text.as_ref()),
    };
    let mut lines = LINES.lock().unwrap_or_else(|p| p.into_inner());
    if lines.len() >= KEEP {
        lines.pop_front();
    }
    lines.push_back(line);
    VERSION.fetch_add(1, Ordering::Relaxed);
}

/// Запрос к серверу сети: что спросили, чем кончилось и сколько шло.
pub fn request(what: &str, url: &str, started: std::time::Instant, outcome: Result<(), &str>) {
    // из адреса сервера в журнал идёт только узел и путь: параметры могут нести лишнее
    let short = url.split('?').next().unwrap_or(url);
    let ms = started.elapsed().as_millis();
    match outcome {
        Ok(()) => note(Level::Info, format!("{what} {short} · {ms} ms")),
        Err(e) => note(Level::Error, format!("{what} {short} · {ms} ms · {e}")),
    }
}

pub fn snapshot() -> Vec<Line> {
    LINES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .cloned()
        .collect()
}

/// Сообщения самой программы (tracing) тоже идут в журнал.
pub struct Layer;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Layer {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Text(String);
        impl tracing::field::Visit for Text {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }
        let meta = event.metadata();
        // чужие библиотеки шумят на уровне отладки: от них берём только предупреждения
        let own = meta.target().starts_with("keywarden");
        let level = match *meta.level() {
            tracing::Level::ERROR => Level::Error,
            tracing::Level::WARN => Level::Warn,
            tracing::Level::INFO | tracing::Level::DEBUG if own => Level::Info,
            _ => return,
        };
        let mut text = Text(String::new());
        event.record(&mut text);
        if !text.0.is_empty() {
            note(level, text.0);
        }
    }
}

/// Номер последней записи: по нему окно понимает, что журнал вырос.
pub fn version() -> u64 {
    VERSION.load(Ordering::Relaxed)
}

/// Очистить журнал.
pub fn clear() {
    LINES.lock().unwrap_or_else(|p| p.into_inner()).clear();
    VERSION.fetch_add(1, Ordering::Relaxed);
}
