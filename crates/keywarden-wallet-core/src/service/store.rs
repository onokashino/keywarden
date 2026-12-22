//! Где лежат ключи: в базе Keywarden или в своём хранилище кошелька, и перенос кошельков
//! между ними. Хранилище выбирается при запуске: после смены окно перезапускает службу.

use super::*;
use crate::storage::{self, OWN};
use keywarden_core::secret::Secret;

/// Итог переноса словами.
fn transfer_text(added: usize, skipped: usize) -> String {
    if (added, skipped) == (0, 0) {
        return tr!("В том хранилище кошельков нет").to_string();
    }
    tr!(
        "Перенесено: {added}, уже были здесь: {skipped}",
        added = added,
        skipped = skipped
    )
    .to_string()
}

impl Service {
    fn own(&self) -> bool {
        self.state().config.storage == "own"
    }

    /// Какое хранилище выбрано и есть ли уже база своего хранилища.
    pub(super) fn storage(&self) -> Value {
        let db = storage::own_db();
        let shown = db.to_string_lossy().to_string();
        let shown = match dirs::home_dir() {
            Some(home) => shown.replacen(&*home.to_string_lossy(), "~", 1),
            None => shown,
        };
        json!({
            "own": self.own(),
            "profile": OWN,
            "db": db.to_string_lossy(),
            "db_shown": shown,
            "exists": db.exists(),
        })
    }

    /// Выбрать хранилище. Запросы уже идущей службы остаются в прежнем: окно после ответа
    /// перезапускается.
    pub(super) fn set_storage(&self, own: bool) -> Result<Value, String> {
        if own {
            storage::ensure_profile()?;
        }
        {
            let mut state = self.state();
            state.config.storage = if own { "own" } else { "keywarden" }.into();
            state.config.save();
        }
        // новая служба прочитает выбор с диска: он должен там быть до её запуска
        Config::flush();
        Ok(self.storage())
    }

    /// Забрать кошельки из другого хранилища в текущее. Источник открывается и
    /// подтверждается его мастер-паролем; одинаковые кошельки пропускаются.
    pub(super) fn transfer(&self, password: Secret) -> Result<Value, String> {
        // источник: другое хранилище, приёмник: текущее
        let (from, to) = if self.own() {
            (None, Some(OWN))
        } else {
            (Some(OWN), None)
        };
        let (added, skipped) = storage::copy_wallets(from, to, &password)?;
        Ok(json!({"added": added, "skipped": skipped, "text": transfer_text(added, skipped)}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_outcome_is_told_in_words() {
        assert!(!transfer_text(0, 0).contains('0'));
        let text = transfer_text(2, 1);
        assert!(text.contains('2') && text.contains('1'));
    }
}
