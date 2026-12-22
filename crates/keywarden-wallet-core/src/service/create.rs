//! Новый кошелёк: своя фраза, импорт фразы или ключа, наблюдение за чужими адресами.
//!
//! Фраза создаётся здесь и уходит в Keywarden одной записью. Окну она нужна ровно один раз:
//! показать человеку, чтобы он её записал. После сохранения или отмены служба её забывает.

use super::*;
use keywarden_core::secret::Secret;
use keywarden_core::wallet;

/// Начало и конец длинной строки: в сообщении об ошибке ключ целиком не нужен.
fn short(text: &str) -> String {
    let count = text.chars().count();
    if count <= 20 {
        return text.to_string();
    }
    let head: String = text.chars().take(8).collect();
    let tail: String = text.chars().skip(count - 6).collect();
    format!("{head}…{tail}")
}

/// Разложить введённое по полям записи: открытые ключи счёта отдельно, адреса отдельно.
/// Ошибка: пусто или строка, в которой не узнать ни ключ, ни адрес.
fn watch_fields(text: &str) -> Result<(String, String), String> {
    let (mut xpubs, mut addresses) = (vec![], vec![]);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let value = line.split_whitespace().last().unwrap_or_default();
        if parse_xpub(value).is_ok() {
            xpubs.push(line);
        } else if !wallet::address_networks(value).is_empty() {
            addresses.push(line);
        } else {
            return Err(tr!(
                "Не похоже ни на ключ счёта, ни на адрес: {line}",
                line = short(line)
            )
            .to_string());
        }
    }
    if xpubs.is_empty() && addresses.is_empty() {
        return Err(tr!("Укажите хотя бы один ключ счёта или адрес").to_string());
    }
    Ok((xpubs.join("\n"), addresses.join("\n")))
}

/// Что служба узнала во введённой фразе или ключе: окно показывает это под полем.
pub(super) fn check_json(text: &str) -> Value {
    let text = text.trim();
    let check = wallet::check_seed(text);
    let key = wallet::private_key_format(text);
    json!({
        "ok": (check.valid && check.complete) || key.is_some(),
        "label": if check.valid { check.label.clone() } else { String::new() },
        "key": key,
        "message": check.message,
    })
}

impl Service {
    /// Создать фразу BIP39 и отдать её окну, чтобы человек записал. Служба помнит её до
    /// сохранения кошелька или отмены.
    pub(super) fn generate(&self, words: u64) -> Result<Value, String> {
        let count = if words == 24 { 24 } else { 12 };
        let phrase = wallet::generate_bip39(count)?;
        let shown = phrase.expose().to_string();
        self.state().generated = Some(phrase);
        Ok(json!({"phrase": shown}))
    }

    /// Отмена создания: фраза, которую не сохранили, не остаётся в памяти службы.
    pub(super) fn forget_generated(&self) -> Result<Value, String> {
        self.state().generated = None;
        Ok(json!({}))
    }

    /// Сохранить кошелёк записью Keywarden. `mode`: new (фраза создана службой), import
    /// (фраза или приватный ключ одного адреса), watch (ключи счёта и адреса без права подписи).
    pub(super) fn create_wallet(&self, request: &Value) -> Result<Value, String> {
        let title = text(request, "title")?.trim().to_string();
        if title.is_empty() {
            return Err(tr!("Дайте кошельку название").to_string());
        }
        let field = |key: &str| request[key].as_str().unwrap_or_default().to_string();
        let mut set = vec![FieldSet::new("Title", title)];
        let with_passphrase = |set: &mut Vec<FieldSet>| {
            let passphrase = field("passphrase");
            if !passphrase.is_empty() {
                set.push(FieldSet::new(wallet::PASSPHRASE, Secret::new(passphrase)));
            }
        };
        match text(request, "mode")?.as_str() {
            "new" => {
                let phrase = self
                    .state()
                    .generated
                    .clone()
                    .ok_or_else(|| tr!("сначала создайте фразу").to_string())?;
                set.push(FieldSet::new(wallet::SEED, phrase));
                with_passphrase(&mut set);
            }
            "import" => {
                let entered = field("text").trim().to_string();
                let check = wallet::check_seed(&entered);
                if check.valid && check.complete {
                    set.push(FieldSet::new(wallet::SEED, Secret::new(entered)));
                    with_passphrase(&mut set);
                } else if wallet::private_key_format(&entered).is_some() {
                    // не фраза, а приватный ключ одного адреса
                    set.push(FieldSet::new(wallet::PRIVATE_KEY, Secret::new(entered)));
                } else {
                    return Err(if check.message.is_empty() {
                        tr!("Фраза не распознана").to_string()
                    } else {
                        check.message
                    });
                }
            }
            "watch" => {
                let (xpubs, addresses) = watch_fields(&field("text"))?;
                if !xpubs.is_empty() {
                    set.push(FieldSet::new(wallet::XPUB, xpubs));
                }
                if !addresses.is_empty() {
                    set.push(FieldSet::new(wallet::ADDRESSES, addresses));
                }
            }
            other => return Err(tr!("неизвестный запрос {name}", name = other).to_string()),
        }
        let add = Request::Add {
            patch: EntryPatch {
                kind: Some(EntryKind::CryptoWallet),
                set,
                ..Default::default()
            },
        };
        match (self.0.daemon)(&add)? {
            Response::Created { id } => {
                self.state().generated = None;
                Ok(json!({"id": id}))
            }
            _ => Err(tr!("неожиданный ответ Keywarden").to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_lines_are_sorted_into_keys_and_addresses() {
        let zpub = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs";
        let entered = format!(
            "{zpub}\n\n  bnb: 0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045\nTNPdqto8HiuMzoG7Vv9wyyYhWzCojLeHAF"
        );
        let (xpubs, addresses) = watch_fields(&entered).unwrap();
        assert_eq!(xpubs, zpub);
        assert_eq!(addresses.lines().count(), 2);
        assert!(addresses.starts_with("bnb: 0x"));
        assert!(watch_fields("").is_err());
        assert!(watch_fields("legal winner thank year").is_err());
    }

    #[test]
    fn entered_text_is_told_apart() {
        // общеизвестная проверочная фраза BIP39: настоящих денег на ней нет
        let phrase = "legal winner thank year wave sausage worth useful legal winner thank yellow";
        let v = check_json(phrase);
        assert_eq!(
            (v["ok"].clone(), v["key"].clone()),
            (true.into(), Value::Null)
        );
        assert!(!v["label"].as_str().unwrap().is_empty());
        // одиннадцать слов: фраза не полная
        let cut = phrase.rsplit_once(' ').unwrap().0;
        assert_eq!(check_json(cut)["ok"], false);
        assert_eq!(check_json("просто текст")["ok"], false);
        assert_eq!(short("короткое"), "короткое");
        assert_eq!(short("0123456789abcdefghijklmnop").chars().count(), 15);
    }
}
