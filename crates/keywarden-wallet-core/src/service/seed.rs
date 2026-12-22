//! Показ сид-фразы открытого кошелька. Keywarden отдаёт её только после PIN или
//! мастер-пароля; окну она нужна, чтобы человек переписал её на бумагу.

use super::*;
use keywarden_core::ipc::KeySpec;
use keywarden_core::secret::Secret;
use keywarden_core::wallet;

/// Что окну показать: фраза и дополнительное слово, либо просьба подтвердить личность.
fn seed_json(
    fields: &[keywarden_core::model::FieldView],
    seconds: u64,
    pin: bool,
) -> Result<Value, String> {
    let field = |name: &str| fields.iter().find(|f| f.name == name);
    let seed = field(wallet::SEED).ok_or_else(|| tr!("в записи нет сид-фразы").to_string())?;
    Ok(match &seed.value {
        // значение скрыто: нужно подтверждение
        None => json!({"need_auth": true, "pin": pin}),
        Some(phrase) => json!({
            "phrase": phrase.expose(),
            "passphrase": field(wallet::PASSPHRASE)
                .and_then(|f| f.value.as_ref())
                .map(|p| p.expose().to_string())
                .filter(|p| !p.is_empty()),
            // через сколько секунд окно само прячет фразу
            "seconds": seconds,
        }),
    })
}

impl Service {
    /// Показать сид-фразу. Без `secret` служба пробует получить её как есть; если Keywarden
    /// просит подтверждение, окно спрашивает PIN или мастер-пароль и зовёт ещё раз.
    pub(super) fn seed(&self, secret: Option<Secret>, by_pin: bool) -> Result<Value, String> {
        let (wallet, seconds) = {
            let state = self.state();
            (state.wallet.clone(), state.config.seed_seconds)
        };
        let wallet = wallet.ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
        let pin_set = matches!(
            (self.0.daemon)(&Request::Prefs { set: None }),
            Ok(Response::Prefs { prefs }) if prefs.pin_set
        );
        if let Some(secret) = secret {
            let elevate = if by_pin && pin_set {
                Request::Elevate {
                    pin: Some(secret),
                    key: None,
                }
            } else {
                Request::Elevate {
                    pin: None,
                    key: Some(KeySpec {
                        password: Some(secret),
                        ..Default::default()
                    }),
                }
            };
            (self.0.daemon)(&elevate)?;
        }
        let get = Request::Get {
            id: wallet,
            reveal: true,
        };
        match (self.0.daemon)(&get) {
            Ok(Response::Entry { entry }) => seed_json(&entry.fields, seconds, pin_set),
            Ok(_) => Err(tr!("неожиданный ответ Keywarden").to_string()),
            Err(refusal) if refusal.needs_auth => Ok(json!({"need_auth": true, "pin": pin_set})),
            Err(refusal) => Err(refusal.message),
        }
    }

    /// Скопировать фразу: это делает сам Keywarden, он же очистит буфер обмена.
    pub(super) fn copy_seed(&self) -> Result<Value, String> {
        let wallet = self
            .state()
            .wallet
            .clone()
            .ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
        (self.0.daemon)(&Request::Copy {
            id: wallet,
            field: wallet::SEED.into(),
        })?;
        Ok(json!({}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keywarden_core::model::FieldView;

    fn entry(fields: Vec<(&str, Option<&str>)>) -> Vec<FieldView> {
        fields
            .into_iter()
            .map(|(name, value)| {
                serde_json::from_value(json!({"name": name, "value": value, "protected": true}))
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn hidden_seed_asks_for_confirmation_and_shown_one_carries_the_timer() {
        // значение скрыто: Keywarden ждёт PIN или мастер-пароль
        let hidden = seed_json(&entry(vec![(wallet::SEED, None)]), 30, true).unwrap();
        assert_eq!(
            (hidden["need_auth"].clone(), hidden["pin"].clone()),
            (true.into(), true.into())
        );
        let shown = seed_json(
            &entry(vec![
                (wallet::SEED, Some("one two three")),
                (wallet::PASSPHRASE, Some("")),
            ]),
            30,
            false,
        )
        .unwrap();
        assert_eq!(
            (shown["phrase"].clone(), shown["seconds"].clone()),
            ("one two three".into(), 30.into())
        );
        // пустое дополнительное слово это его отсутствие
        assert!(shown["passphrase"].is_null());
        // кошелёк для наблюдения: фразы в записи нет вовсе
        assert!(seed_json(&entry(vec![]), 30, false).is_err());
    }
}
