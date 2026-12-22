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
        contacts_json(&state.contacts, coin, state.config.testnet, typed)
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
