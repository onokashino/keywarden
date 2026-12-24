//! Подпись произвольного сообщения ключом адреса и её проверка: так владелец адреса
//! доказывает, что адрес его, не делая перевода.
//!
//! Подписывается не сам текст, а текст с приставкой сети («Bitcoin Signed Message»,
//! «Ethereum Signed Message» и так далее): такая подпись не может оказаться подписью
//! транзакции. У Solana приставки нет, поэтому там принимается только обычный текст:
//! сообщение транзакции начинается с управляющих байтов и текстом быть не может.

use crate::wallet_derive::{Coin, Script, pubkey_address_on};
use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};

/// Самое длинное сообщение: его целиком показывают человеку перед подписью.
pub const MAX: usize = 2000;

fn bad() -> String {
    crate::tr!("подпись не разобрана").into()
}

/// Годится ли текст для подписи: не пустой, не длиннее `MAX`, без управляющих знаков
/// (кроме перевода строки). Скрытые знаки человек в окне подтверждения не увидел бы.
pub fn check_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err(crate::tr!("сообщение пустое").into());
    }
    if text.len() > MAX {
        return Err(crate::tr!("сообщение длиннее {n} знаков", n = MAX));
    }
    if text
        .chars()
        .any(|c| (c.is_control() && c != '\n') || invisible(c))
    {
        return Err(crate::tr!("в сообщении есть скрытые знаки").into());
    }
    Ok(())
}

/// Знаки форматирования Unicode (категория Cf): смена направления письма переставляет текст
/// в окне, а знаки нулевой ширины не видны вовсе, хотя подписываются.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
        | '\u{E0001}' | '\u{E0020}'..='\u{E007F}')
}

/// Число в записи Bitcoin: длина перед строкой.
fn varint(n: usize) -> Vec<u8> {
    match n {
        0..=0xfc => vec![n as u8],
        0xfd..=0xffff => [&[0xfd][..], &(n as u16).to_le_bytes()].concat(),
        _ => [&[0xfe][..], &(n as u32).to_le_bytes()].concat(),
    }
}

/// То, что на самом деле подписывается: хеш текста с приставкой сети.
fn digest(coin: Coin, text: &str) -> [u8; 32] {
    use sha2::Digest as _;
    use sha3::Digest as _;
    let keccak = |prefix: &str| -> [u8; 32] {
        let mut h = sha3::Keccak256::new();
        h.update(prefix.as_bytes());
        h.update(text.len().to_string().as_bytes());
        h.update(text.as_bytes());
        h.finalize().into()
    };
    match coin {
        Coin::Eth | Coin::Bnb => keccak("\x19Ethereum Signed Message:\n"),
        Coin::Tron => keccak("\x19TRON Signed Message:\n"),
        _ => {
            let magic = match coin {
                Coin::Ltc => "Litecoin Signed Message:\n",
                Coin::Doge => "Dogecoin Signed Message:\n",
                _ => "Bitcoin Signed Message:\n",
            };
            let mut data = varint(magic.len());
            data.extend_from_slice(magic.as_bytes());
            data.extend(varint(text.len()));
            data.extend_from_slice(text.as_bytes());
            sha2::Sha256::digest(sha2::Sha256::digest(&data)).into()
        }
    }
}

/// Первый байт подписи Bitcoin говорит, какого вида адрес её проверяет (BIP-137).
fn header(script: Script) -> u8 {
    match script {
        Script::Legacy => 31,
        Script::Nested => 35,
        Script::Segwit => 39,
    }
}

/// Подписать текст ключом адреса. Ответ: адрес, которому принадлежит ключ, и подпись в
/// записи, принятой в сети (base64 у Bitcoin и родственных, hex у Ethereum, BNB и TRON,
/// base58 у Solana).
pub fn sign(
    coin: Coin,
    script: Script,
    test: bool,
    secret: &[u8; 32],
    text: &str,
) -> Result<(String, String), String> {
    check_text(text)?;
    if coin == Coin::Sol {
        use ed25519_dalek::Signer as _;
        let key = ed25519_dalek::SigningKey::from_bytes(secret);
        let address = crate::sol::address_text(key.verifying_key().as_bytes());
        let signature = bs58::encode(key.sign(text.as_bytes()).to_bytes()).into_string();
        return Ok((address, signature));
    }
    let wrong = || crate::tr!("неверный приватный ключ").to_string();
    let key = SigningKey::from_slice(secret).map_err(|_| wrong())?;
    let (mut sig, mut recovery) = key
        .sign_prehash_recoverable(&digest(coin, text))
        .map_err(|e| e.to_string())?;
    if let Some(low) = sig.normalize_s() {
        sig = low;
        recovery = RecoveryId::from_byte(recovery.to_byte() ^ 1).ok_or_else(wrong)?;
    }
    let public = k256::PublicKey::from(key.verifying_key());
    let script = if coin.has_scripts() {
        script
    } else {
        Script::Legacy
    };
    let address = pubkey_address_on(coin, script, &public, test)?;
    let signature = match coin {
        Coin::Eth | Coin::Bnb | Coin::Tron => {
            let mut bytes = sig.to_bytes().to_vec();
            bytes.push(27 + recovery.to_byte());
            format!("0x{}", data_encoding::HEXLOWER.encode(&bytes))
        }
        _ => {
            let mut bytes = vec![header(script) + recovery.to_byte()];
            bytes.extend_from_slice(&sig.to_bytes());
            data_encoding::BASE64.encode(&bytes)
        }
    };
    Ok((address, signature))
}

/// Проверить подпись: сделана ли она ключом этого адреса под этим текстом. Ошибка:
/// подпись или адрес не разобраны.
pub fn verify(
    coin: Coin,
    test: bool,
    address: &str,
    text: &str,
    signature: &str,
) -> Result<bool, String> {
    let (address, signature) = (address.trim(), signature.trim());
    if coin == Coin::Sol {
        use ed25519_dalek::Verifier as _;
        let key = ed25519_dalek::VerifyingKey::from_bytes(&crate::sol::parse_address(address)?)
            .map_err(|_| crate::tr!("адрес получателя не распознан").to_string())?;
        let bytes = bs58::decode(signature).into_vec().map_err(|_| bad())?;
        let sig = ed25519_dalek::Signature::from_slice(&bytes).map_err(|_| bad())?;
        return Ok(key.verify(text.as_bytes(), &sig).is_ok());
    }
    let (bytes, v, scripts): (Vec<u8>, u8, Vec<Script>) = match coin {
        Coin::Eth | Coin::Bnb | Coin::Tron => {
            let hex = signature.trim_start_matches("0x");
            let b = data_encoding::HEXLOWER_PERMISSIVE
                .decode(hex.as_bytes())
                .map_err(|_| bad())?;
            let (v, rs) = b.split_last().ok_or_else(bad)?;
            // одни программы пишут 27 и 28, другие 0 и 1
            (
                rs.to_vec(),
                if *v >= 27 { *v - 27 } else { *v },
                vec![Script::Legacy],
            )
        }
        _ => {
            let b = data_encoding::BASE64
                .decode(signature.as_bytes())
                .map_err(|_| bad())?;
            let (head, rs) = b.split_first().ok_or_else(bad)?;
            // 27..34 старый вид: какой адрес имелся в виду, из подписи не видно, пробуем все
            let scripts = match head {
                27..=34 => vec![Script::Legacy, Script::Nested, Script::Segwit],
                35..=38 => vec![Script::Nested],
                39..=42 => vec![Script::Segwit],
                _ => return Err(bad()),
            };
            (rs.to_vec(), (head - 27) % 4, scripts)
        }
    };
    let sig = Signature::from_slice(&bytes).map_err(|_| bad())?;
    let recovery = RecoveryId::from_byte(v).ok_or_else(bad)?;
    let Ok(key) = VerifyingKey::recover_from_prehash(&digest(coin, text), &sig, recovery) else {
        return Ok(false);
    };
    let public = k256::PublicKey::from(key);
    for script in scripts {
        let script = if coin.has_scripts() {
            script
        } else {
            Script::Legacy
        };
        let own = pubkey_address_on(coin, script, &public, test)?;
        // адреса Ethereum и bech32 не различают регистр букв
        let same = match coin {
            Coin::Eth | Coin::Bnb => own.eq_ignore_ascii_case(address),
            _ => own == address || own.eq_ignore_ascii_case(address) && own.contains('1'),
        };
        if same {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];

    #[test]
    fn every_network_signs_and_verifies() {
        for (coin, script) in [
            (Coin::Btc, Script::Segwit),
            (Coin::Btc, Script::Nested),
            (Coin::Btc, Script::Legacy),
            (Coin::Ltc, Script::Segwit),
            (Coin::Doge, Script::Legacy),
            (Coin::Eth, Script::Legacy),
            (Coin::Bnb, Script::Legacy),
            (Coin::Tron, Script::Legacy),
            (Coin::Sol, Script::Legacy),
        ] {
            let text = "Этот адрес мой\n2026-11-30";
            let (address, signature) = sign(coin, script, false, &KEY, text).unwrap();
            assert!(
                verify(coin, false, &address, text, &signature).unwrap(),
                "{coin:?}"
            );
            // другой текст и чужой адрес не проходят
            assert!(!verify(coin, false, &address, "другой текст", &signature).unwrap());
            let (stranger, _) = sign(coin, script, false, &[8; 32], text).unwrap();
            assert!(
                !verify(coin, false, &stranger, text, &signature).unwrap(),
                "{coin:?}"
            );
        }
    }

    #[test]
    fn a_signature_of_one_network_is_not_valid_in_another() {
        // у Ethereum и TRON один и тот же ключ, но приставка разная
        let (_, eth) = sign(Coin::Eth, Script::Legacy, false, &KEY, "hello").unwrap();
        let (tron, _) = sign(Coin::Tron, Script::Legacy, false, &KEY, "hello").unwrap();
        assert!(!verify(Coin::Tron, false, &tron, "hello", &eth).unwrap());
        let (ltc, _) = sign(Coin::Ltc, Script::Segwit, false, &KEY, "hello").unwrap();
        let (_, btc) = sign(Coin::Btc, Script::Segwit, false, &KEY, "hello").unwrap();
        assert!(!verify(Coin::Ltc, false, &ltc, "hello", &btc).unwrap());
    }

    #[test]
    fn ethereum_matches_a_known_signature() {
        // известный пример personal_sign: ключ 0x4c08...0318, текст «hello world»
        let key: [u8; 32] = data_encoding::HEXLOWER
            .decode(b"4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318")
            .unwrap()
            .try_into()
            .unwrap();
        let (address, _) = sign(Coin::Eth, Script::Legacy, false, &key, "hello world").unwrap();
        assert_eq!(address, "0x2c7536E3605D9C16a7a3D7b1898e529396a65c23");
    }

    #[test]
    fn hidden_characters_and_empty_text_are_refused() {
        assert!(check_text("").is_err());
        assert!(check_text("a\u{0}b").is_err());
        assert!(check_text("a\u{1b}[2Jb").is_err());
        assert!(
            check_text("pay \u{202E}01 ot").is_err(),
            "смена направления письма"
        );
        assert!(check_text("a\u{200B}b").is_err(), "пробел нулевой ширины");
        assert!(check_text(&"x".repeat(MAX + 1)).is_err());
        assert!(check_text("две\nстроки").is_ok());
        assert!(sign(Coin::Sol, Script::Legacy, false, &KEY, "\u{1}\u{0}\u{1}").is_err());
        // мусор вместо подписи это ошибка, а не «подпись неверна»
        assert!(verify(Coin::Btc, false, "bc1qxyz", "t", "не подпись").is_err());
    }
}
