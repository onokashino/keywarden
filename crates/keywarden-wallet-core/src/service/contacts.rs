//! Адресаты: кому уже отправляли. Лежат в записи кошелька в хранилище (а не открытым файлом
//! рядом): список тех, кому человек платит, говорит о нём не меньше, чем баланс.

use super::*;
use keywarden_core::{evm, sol, tron};

/// С чего начинается название поля записи, в котором лежит адресат.
const PREFIX: &str = "contact:";

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Contact {
    /// сеть: id монеты, в тестовой сети с буквой t впереди (адреса там другие)
    net: String,
    name: String,
    address: String,
}

/// Поле записи -> адресат. Чужие поля не трогаются.
pub(super) fn parse(field: &str, value: &str) -> Option<Contact> {
    let (net, name) = field.strip_prefix(PREFIX)?.split_once(':')?;
    Some(Contact {
        net: net.into(),
        name: name.into(),
        address: value.into(),
    })
}

fn field(net: &str, name: &str) -> String {
    format!("{PREFIX}{net}:{name}")
}

fn valid(coin: Coin, test: bool, address: &str) -> bool {
    match coin {
        Coin::Btc | Coin::Ltc | Coin::Doge => crate::send::recipient(address, coin, test).is_ok(),
        Coin::Eth | Coin::Bnb => evm::parse_address(address).is_ok(),
        Coin::Sol => sol::parse_address(address).is_ok(),
        Coin::Tron => tron::parse_address(address).is_ok(),
    }
}

/// Сколько первых знаков адреса задаёт его вид в сети, а не ключ: «0x», часть bech32 до
/// разделителя с версией, у остальных первая буква.
fn format_prefix(address: &str) -> usize {
    if address.starts_with("0x") || address.starts_with("0X") {
        return 2;
    }
    match address.find('1') {
        Some(at @ 2..=4) if address[..at].bytes().all(|b| b.is_ascii_lowercase()) => at + 2,
        _ => 1,
    }
}

/// Известный адрес, похожий на `typed` началом и концом, но другой. Так подменяют
/// получателя: присылают пустой перевод с адреса, подобранного под настоящий, и человек
/// копирует его из истории. Начало и конец обычно и показывают кошельки.
pub(super) fn lookalike<'a>(
    typed: &str,
    known: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let hex = typed.starts_with("0x") || typed.starts_with("0X");
    let fold = |b: &u8| b.to_ascii_lowercase();
    let skip = format_prefix(typed);
    if typed.len() < 20 {
        return None;
    }
    known.into_iter().find(|k| {
        let same = if hex {
            k.eq_ignore_ascii_case(typed)
        } else {
            *k == typed
        };
        if same || k.len() < 20 || format_prefix(k) != skip {
            return false;
        }
        let (a, b) = (typed.as_bytes(), k.as_bytes());
        let head = a[skip..]
            .iter()
            .zip(&b[skip..])
            .take_while(|(x, y)| fold(x) == fold(y))
            .count();
        let tail = a
            .iter()
            .rev()
            .zip(b.iter().rev())
            .take_while(|(x, y)| fold(x) == fold(y))
            .count();
        (tail >= 4 && head >= 2) || (tail >= 3 && head >= 4)
    })
}

/// Адреса, с которыми человек уже имел дело в этой сети: адресаты, свои адреса и те, с
/// кем были операции. Вторая часть: имя адресата или метка своего адреса.
fn known_addresses(state: &State, coin: Coin) -> Vec<(String, String)> {
    let net = label_net(coin, state.config.testnet);
    let mut known: Vec<(String, String)> = state
        .contacts
        .iter()
        .filter(|c| c.net == net)
        .map(|c| (c.address.clone(), c.name.clone()))
        .collect();
    if let Some(scan) = state.scans.get(&coin) {
        for a in &scan.found.addresses {
            let label = state
                .labels
                .get(&(net.clone(), a.address.clone()))
                .cloned()
                .unwrap_or_else(|| tr!("ваш адрес").to_string());
            known.push((a.address.clone(), label));
        }
    }
    for m in state.moves.get(&coin).into_iter().flatten() {
        if !m.peer.is_empty() {
            known.push((m.peer.clone(), String::new()));
        }
    }
    known
}

/// Адресаты сети для окна. `typed`: адрес из поля «Кому»; по нему видно, чей он и можно
/// ли его запомнить.
fn contacts_json(contacts: &[Contact], coin: Coin, test: bool, typed: &str) -> Value {
    let net = label_net(coin, test);
    let mine: Vec<&Contact> = contacts.iter().filter(|c| c.net == net).collect();
    let known = mine.iter().find(|c| c.address == typed).map(|c| &c.name);
    json!({
        "contacts": mine
            .iter()
            .map(|c| json!({"name": c.name, "address": c.address}))
            .collect::<Vec<_>>(),
        "known_contact": known,
        "can_save_contact": known.is_none() && valid(coin, test, typed),
        "lookalike": null,
    })
}

impl Service {
    fn contacts_context(&self) -> Result<(String, bool), String> {
        let state = self.state();
        let wallet = state
            .wallet
            .clone()
            .ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
        Ok((wallet, state.config.testnet))
    }

    pub(super) fn contacts(&self, coin: Coin, typed: &str) -> Value {
        let state = self.state();
        let mut body = contacts_json(&state.contacts, coin, state.config.testnet, typed);
        let known = known_addresses(&state, coin);
        if let Some(like) = lookalike(typed, known.iter().map(|(a, _)| a.as_str())) {
            let name = known.iter().find(|(a, _)| a == like).map(|(_, n)| n);
            body["lookalike"] = json!({"address": like, "name": name});
        }
        body
    }

    /// Поступления с адреса, похожего на другой знакомый: скорее всего, это подброшенный
    /// перевод для подмены адреса. Свои переводы и адресаты не помечаются: подбросить
    /// можно только входящий.
    pub(super) fn mark_lookalikes(&self, coin: Coin, moves: &mut Value) {
        let state = self.state();
        let known = known_addresses(&state, coin);
        let net = label_net(coin, state.config.testnet);
        for m in moves.as_array_mut().into_iter().flatten() {
            let peer = m["peer"].as_str().unwrap_or_default();
            let contact = state
                .contacts
                .iter()
                .any(|c| c.net == net && c.address == peer);
            if m["incoming"] == true
                && !contact
                && lookalike(peer, known.iter().map(|(a, _)| a.as_str())).is_some()
            {
                m["lookalike"] = json!(true);
            }
        }
    }

    /// Адресаты всех сетей: по ним ищет поиск окна.
    pub(super) fn all_contacts(&self) -> Value {
        let list: Vec<Value> = self
            .state()
            .contacts
            .iter()
            .map(|c| json!({"name": c.name, "address": c.address, "net": c.net}))
            .collect();
        json!({"contacts": list})
    }

    pub(super) fn save_contact(
        &self,
        coin: Coin,
        name: &str,
        address: &str,
    ) -> Result<Value, String> {
        let (wallet, test) = self.contacts_context()?;
        // двоеточие отделяет в названии поля сеть от имени
        let name = name.trim().replace(':', " ");
        if name.is_empty() {
            return Err(tr!("Укажите имя адресата").to_string());
        }
        if !valid(coin, test, address) {
            return Err(tr!("это не адрес этой сети").to_string());
        }
        let contact = Contact {
            net: label_net(coin, test),
            name,
            address: address.into(),
        };
        let patch = EntryPatch {
            set: vec![FieldSet {
                name: field(&contact.net, &contact.name),
                value: contact.address.clone().into(),
                protected: Some(false),
            }],
            ..Default::default()
        };
        (self.0.daemon)(&Request::Update { id: wallet, patch })?;
        {
            let mut state = self.state();
            state
                .contacts
                .retain(|c| (c.net.as_str(), c.name.as_str()) != (&contact.net, &contact.name));
            state.contacts.push(contact);
        }
        Ok(self.contacts(coin, address))
    }

    /// Убрать адресата из списка. `typed`: что сейчас в поле «Кому».
    pub(super) fn forget_contact(
        &self,
        coin: Coin,
        name: &str,
        typed: &str,
    ) -> Result<Value, String> {
        let (wallet, test) = self.contacts_context()?;
        let net = label_net(coin, test);
        let patch = EntryPatch {
            remove: vec![field(&net, name)],
            ..Default::default()
        };
        (self.0.daemon)(&Request::Update { id: wallet, patch })?;
        self.state()
            .contacts
            .retain(|c| (c.net.as_str(), c.name.as_str()) != (net.as_str(), name));
        Ok(self.contacts(coin, typed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ETH: &str = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";

    #[test]
    fn lookalike_addresses_are_caught_and_real_ones_pass() {
        let real = "0x5290f3dab2592e5d1ae64a46e4a29df6a64b9ee7";
        let fake = "0x5290aa11bb22cc33dd44ee55ff6600778899ee7";
        let other = "0x1111f3dab2592e5d1ae64a46e4a29df6a64b0000";
        assert_eq!(lookalike(fake, [real, other]), Some(real));
        // тот же адрес в другом регистре: это он и есть
        assert_eq!(
            lookalike(&real.to_uppercase().replace("0X", "0x"), [real]),
            None
        );
        assert_eq!(lookalike(other, [real]), None);
        // TRON: первая буква у всех T, совпасть должны следующие и конец
        let t1 = "TXYZabc1234567890abcdefghijkLmnoP9";
        let t2 = "TXYZqqq0000000000000000000000mnoP9";
        assert_eq!(lookalike(t2, [t1]), Some(t1));
        assert_eq!(lookalike("TAbc", [t1]), None);
        // bech32: «bc1q» общий у всех, похожесть считается после него
        let b1 = "bc1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh";
        let b2 = "bc1qab2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh";
        let b3 = "bc1qxyzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzx0wlh";
        assert_eq!(lookalike(b2, [b1]), None);
        assert_eq!(lookalike(b3, [b1]), Some(b1));
    }

    #[test]
    fn contact_survives_the_trip_through_an_entry_field() {
        let c = parse(&field("tbtc", "Биржа, вывод"), "tb1qxyz").unwrap();
        assert_eq!(
            (c.net.as_str(), c.name.as_str(), c.address.as_str()),
            ("tbtc", "Биржа, вывод", "tb1qxyz")
        );
        // чужие поля записи адресатами не становятся
        assert_eq!(parse("Notes", "x"), None);
        assert_eq!(parse("contact:btc", "x"), None);
    }

    #[test]
    fn window_gets_contacts_of_its_network_only() {
        let list = [
            parse("contact:eth:Биржа", ETH).unwrap(),
            parse("contact:teth:Кран", ETH).unwrap(),
            parse("contact:btc:Друг", "bc1qxyz").unwrap(),
        ];
        let known = contacts_json(&list, Coin::Eth, false, ETH);
        assert_eq!(known["contacts"].as_array().unwrap().len(), 1);
        assert_eq!(known["known_contact"], "Биржа");
        // уже сохранённый адрес второй раз не предлагается
        assert_eq!(known["can_save_contact"], false);
        // в тестовой сети свой список
        assert_eq!(
            contacts_json(&list, Coin::Eth, true, "")["contacts"][0]["name"],
            "Кран"
        );
        let fresh = contacts_json(&[], Coin::Eth, false, ETH);
        assert_eq!(fresh["can_save_contact"], true);
        // недописанный адрес и адрес другой сети запомнить нельзя
        assert_eq!(
            contacts_json(&[], Coin::Eth, false, "0xd8dA")["can_save_contact"],
            false
        );
        assert_eq!(
            contacts_json(&[], Coin::Tron, false, ETH)["can_save_contact"],
            false
        );
    }
}
