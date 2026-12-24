//! Разрешения тратить токены (`approve`): каким контрактам адрес позволил забирать свои
//! токены и сколько. Разрешение остаётся и после обмена, а у многих оно «без предела»:
//! если контракт взломают или он поддельный, токены уйдут без новой подписи. Ещё старое
//! разрешение мешает выдать новое у USDT в Ethereum: его сначала надо обнулить.
//!
//! Где ищем: каждый известный и добавленный токен сети против известных роутеров обмена и
//! контрактов, которые человек вписал сам. Открытого сервера, который отдал бы все события
//! Approval адреса без ключа, у сетей нет, поэтому разрешения неизвестным контрактам
//! находятся только по их адресу.

use crate::chains::{self, Net};
use crate::dex::address_word;
use keywarden_core::evm;
use keywarden_core::tr;
use serde_json::json;

/// Число из слова ответа контракта (64 шестнадцатеричные цифры). `None`: больше 128 бит,
/// так выглядит разрешение «без предела».
pub fn word_amount(hex: &str) -> Result<Option<u128>, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let hex = hex.trim_start_matches("0x");
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let (high, low) = hex.split_at(32);
    if high.bytes().any(|b| b != b'0') {
        return Ok(None);
    }
    u128::from_str_radix(low, 16).map(Some).map_err(|_| bad())
}

/// Данные вызова `allowance(владелец, контракт)` без «0x».
pub fn allowance_data(owner: &[u8; 20], spender: &[u8; 20]) -> String {
    format!("dd62ed3e{}{}", address_word(owner), address_word(spender))
}

/// Сколько `spender` может потратить токена `token` с адреса `owner` (Ethereum, BNB).
/// `Some(0)`: разрешения нет.
pub fn evm_allowance(
    net: &dyn Net,
    server: &str,
    owner: &str,
    token: &[u8; 20],
    spender: &[u8; 20],
) -> Result<Option<u128>, String> {
    let me = evm::parse_address(owner)?;
    let call = json!([{
        "to": evm::address_text(token),
        "data": format!("0x{}", allowance_data(&me, spender)),
    }, "latest"]);
    let reply = chains::rpc(net, owner, server, "eth_call", call)?;
    word_amount(reply.as_str().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlimited_allowance_does_not_fit_and_small_one_does() {
        let max = "f".repeat(64);
        assert_eq!(word_amount(&max), Ok(None));
        let five = format!("0x{:064x}", 5_000_000u128);
        assert_eq!(word_amount(&five), Ok(Some(5_000_000)));
        assert_eq!(word_amount(&"0".repeat(64)), Ok(Some(0)));
        assert!(word_amount("0x12").is_err());
        assert!(word_amount(&"z".repeat(64)).is_err());
    }

    #[test]
    fn allowance_call_carries_owner_then_spender() {
        let data = allowance_data(&[0x11; 20], &[0x22; 20]);
        assert_eq!(&data[..8], "dd62ed3e");
        assert_eq!(&data[8 + 24..8 + 64], "11".repeat(20));
        assert_eq!(&data[72 + 24..], "22".repeat(20));
    }
}
