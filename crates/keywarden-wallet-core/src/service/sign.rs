//! Подпись сообщения ключом своего адреса и проверка чужой подписи. Подписывает
//! Keywarden: адрес и текст он целиком показывает в своём окне.

use super::*;
use keywarden_core::ipc::KeySpec;
use keywarden_core::secret::Secret;

/// Путь ключа адреса из последнего сообщения о сети. У ключа и наблюдения пути нет.
fn path_of(last: &Value, address: &str) -> Option<String> {
    last["addresses"]
        .as_array()?
        .iter()
        .find(|a| a["address"] == address)?["path"]
        .as_str()
        .map(String::from)
}

impl Service {
    /// Подписать текст ключом своего адреса: так владелец доказывает, что адрес его.
    pub(super) fn sign_message(
        &self,
        coin: Coin,
        address: &str,
        message: &str,
    ) -> Result<Value, String> {
        keywarden_core::message::check_text(message)?;
        let (wallet, config, path) = {
            let state = self.state();
            let wallet = state
                .wallet
                .clone()
                .ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
            let path = state
                .last
                .get(&coin)
                .and_then(|last| path_of(last, address))
                .ok_or_else(|| tr!("у этого адреса нет ключа для подписи").to_string())?;
            (wallet, state.config.clone(), path)
        };
        let request = Request::MessageSign {
            script: chains::script_id(chains::script(
                coin,
                &config.coin(&wallet, coin.id()).script,
            ))
            .into(),
            id: wallet,
            coin: coin.id().into(),
            test: config.testnet,
            path,
            message: message.into(),
        };
        match (self.0.daemon)(&request) {
            Ok(Response::MessageSigned { address, signature }) => {
                Ok(json!({"address": address, "signature": signature}))
            }
            Ok(_) => Err(tr!("неожиданный ответ Keywarden").to_string()),
            // сначала PIN или мастер-пароль
            Err(refusal) if refusal.needs_auth => {
                Ok(json!({"need_auth": true, "pin": self.pin_set()}))
            }
            Err(refusal) => Err(refusal.message),
        }
    }

    /// Подтвердить, что это владелец: PIN, если он задан, иначе мастер-пароль.
    pub(super) fn elevate(&self, secret: Secret) -> Result<Value, String> {
        let request = if self.pin_set() {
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
        (self.0.daemon)(&request)?;
        Ok(json!({}))
    }

    /// Проверить подпись: на этом устройстве, ключи и сеть для этого не нужны.
    pub(super) fn verify_message(
        &self,
        coin: Coin,
        address: &str,
        message: &str,
        signature: &str,
    ) -> Result<Value, String> {
        if address.trim().is_empty() || message.is_empty() || signature.trim().is_empty() {
            return Err(tr!("Укажите адрес, текст и подпись").to_string());
        }
        let test = self.state().config.testnet;
        let valid = keywarden_core::message::verify(coin, test, address, message, signature)?;
        Ok(json!({"valid": valid}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_comes_from_the_scanned_address_only() {
        let last = json!({"addresses": [
            {"address": "bc1qone", "path": "m/84'/0'/0'/0/0"},
            {"address": "bc1qwatch", "path": null},
        ]});
        assert_eq!(
            path_of(&last, "bc1qone").as_deref(),
            Some("m/84'/0'/0'/0/0")
        );
        // у наблюдения пути нет, чужого адреса в списке нет: подписывать нечем
        assert_eq!(path_of(&last, "bc1qwatch"), None);
        assert_eq!(path_of(&last, "bc1qother"), None);
        assert_eq!(path_of(&json!({}), "bc1qone"), None);
    }
}
