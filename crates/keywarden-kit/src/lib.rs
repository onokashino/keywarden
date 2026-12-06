//! Общее для окон Keywarden (менеджер паролей, кошелёк): тема, значки, связь с keywardend
//! и готовые элементы интерфейса.

pub mod assets;
pub mod brands;
pub mod client;
pub mod glyphs;
pub mod smooth_scroll;
pub mod theme;
pub mod ui;

/// Замер сборки кадра в отладочной сборке: предупреждает, когда она дольше порога.
/// Порог в миллисекундах задаёт `KEYWARDEN_SLOW_FRAME_MS`, по умолчанию 30.
pub struct FrameTimer(std::time::Instant, &'static str);

impl FrameTimer {
    pub fn new(what: &'static str) -> Self {
        Self(std::time::Instant::now(), what)
    }
}

impl Drop for FrameTimer {
    fn drop(&mut self) {
        static LIMIT: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
        let limit = *LIMIT.get_or_init(|| {
            std::env::var("KEYWARDEN_SLOW_FRAME_MS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30)
        });
        let took = self.0.elapsed();
        if took.as_millis() >= limit {
            tracing::warn!("сборка кадра ({}) заняла {took:?}", self.1);
        }
    }
}
