//! Свои значки одной линией: сети кошелька и значки на выбор для самих кошельков.
//! Нейтральные, в цвет текста: фирменных цветов сетей в интерфейсе нет.

/// Значки кошельков, из которых выбирает человек (первый стоит по умолчанию).
pub const WALLET: [&str; 12] = [
    "wallet", "safe", "snow", "case", "coins", "home", "eye", "key", "shield", "star", "bolt",
    "gift",
];

fn path(name: &str) -> Option<&'static str> {
    Some(match name {
        // сети
        "btc" => "M9 6v12M9 6h4.5a3 3 0 0 1 0 6H9m0 0h5a3 3 0 0 1 0 6H9M11 4v2m3-2v2m-3 12v2m3-2v2",
        "eth" => "M12 3l6 9-6 3.5L6 12zM6.5 14.8L12 21l5.5-6.2L12 18z",
        "ltc" => "M10.5 4v13h8M7 13.5l8-3.5",
        "doge" => "M8.5 5v14H12a7 7 0 0 0 0-14zM5.5 12h6.5",
        "bnb" => {
            "M12 4l3 3-3 3-3-3zM12 14l3 3-3 3-3-3zM4.5 12l2.5-2.5L9.5 12 7 14.5zM14.5 12l2.5-2.5 2.5 2.5-2.5 2.5z"
        }
        "sol" => "M8.5 7H19l-2 2M5 12h10.5l2 2M8.5 17H19l-2-2",
        "tron" => "M4 6l15.5 3L11 20.5zM4 6l7 6.2 8.5-3.2M11 12.2v8.3",
        // кошельки
        "wallet" => {
            "M4 8h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2zM4 8V7a2 2 0 0 1 2-2h10M16 14h1"
        }
        "safe" => "M5 5h14v13H5zM8 18v2m8-2v2M14.5 11.5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z",
        "snow" => {
            "M12 3v18M4.2 7.5l15.6 9M19.8 7.5l-15.6 9M9.5 4.5L12 7l2.5-2.5M9.5 19.5L12 17l2.5 2.5"
        }
        "case" => "M4 8h16v11H4zM9 8V5.5h6V8M4 13h16",
        "coins" => "M14 9a5 5 0 1 1-10 0 5 5 0 0 1 10 0zM13.6 12.4a5 5 0 1 1-2.2 6.4",
        "home" => "M4 11l8-7 8 7v9h-5v-6H9v6H4z",
        "eye" => {
            "M2.5 12s3.5-6.5 9.5-6.5S21.5 12 21.5 12s-3.5 6.5-9.5 6.5S2.5 12 2.5 12zM14.5 12a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z"
        }
        "key" => "M13 9a4 4 0 1 1-8 0 4 4 0 0 1 8 0zM11.8 11.8L19 19M15.5 15.5l2-2",
        "shield" => "M12 3l7 3v5.5c0 4.5-3 7.8-7 9.5-4-1.7-7-5-7-9.5V6z",
        "star" => "M12 4l2.4 5 5.6.8-4 3.9.9 5.5-4.9-2.6-4.9 2.6.9-5.5-4-3.9 5.6-.8z",
        "bolt" => "M13 3L5 13.5h6L10 21l8-10.5h-6z",
        "gift" => {
            "M4 10h16v10H4zM3 7h18v3H3zM12 7v13M12 7c-1-3-5-3-5-1s3 1 5 1zm0 0c1-3 5-3 5-1s-3 1-5 1z"
        }
        _ => return None,
    })
}

/// SVG значка для источника ассетов: `line/<имя>.svg`.
pub fn svg_source(name: &str) -> Option<String> {
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="{}"/></svg>"#,
        path(name)?
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_offered_icon_exists() {
        for name in super::WALLET {
            assert!(super::svg_source(name).is_some(), "{name}");
        }
        assert!(super::svg_source("btc").is_some());
        assert!(super::svg_source("нет такого").is_none());
    }
}
