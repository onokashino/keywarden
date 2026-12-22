//! Вид кошелька в списке: цвет и значок. Лежит полями записи кошелька, поэтому переезжает
//! вместе с базой.

use super::*;

/// Цвета кошельков на выбор.
pub(super) const COLORS: [&str; 9] = [
    "#8B6CFF", "#62B6FF", "#3ECFB4", "#7BCF5A", "#F0B34A", "#F2854E", "#F2646A", "#E97BD0",
    "#A3A3B2",
];
/// Значки кошельков на выбор (первый стоит по умолчанию); рисунки лежат у окна.
pub(super) const ICONS: [&str; 12] = [
    "wallet", "safe", "snow", "case", "coins", "home", "eye", "key", "shield", "star", "bolt",
    "gift",
];
/// Поля записи кошелька, в которых лежит его вид.
const COLOR_FIELD: &str = "look:color";
const ICON_FIELD: &str = "look:icon";

/// Вид из полей записи; чего в записи нет или что испорчено, берётся по умолчанию.
/// `fallback`: место кошелька в списке, по нему соседям достаются разные цвета.
fn look_from(color: Option<&str>, icon: Option<&str>, fallback: usize) -> (usize, &'static str) {
    let color = color
        .and_then(|c| c.parse::<usize>().ok())
        .filter(|c| *c < COLORS.len())
        .unwrap_or(fallback % COLORS.len());
    let icon = icon
        .and_then(|i| ICONS.iter().find(|known| **known == i))
        .unwrap_or(&ICONS[0]);
    (color, icon)
}

impl Service {
    /// Вид кошелька для списка. Без ответа Keywarden кошелёк получает вид по умолчанию.
    pub(super) fn look(&self, wallet: &str, at: usize) -> Value {
        let request = Request::Get {
            id: wallet.into(),
            reveal: false,
        };
        let fields = match (self.0.daemon)(&request) {
            Ok(Response::Entry { entry }) => entry.fields,
            _ => vec![],
        };
        let field = |name: &str| {
            fields
                .iter()
                .find(|f| f.name == name)
                .and_then(|f| f.value.as_ref())
                .map(|v| v.expose().to_string())
        };
        let (color, icon) = look_from(
            field(COLOR_FIELD).as_deref(),
            field(ICON_FIELD).as_deref(),
            at,
        );
        json!({"color": COLORS[color], "color_index": color, "icon": icon})
    }

    /// Сменить цвет и значок открытого кошелька.
    pub(super) fn set_look(&self, color: usize, icon: &str) -> Result<Value, String> {
        let wallet = self
            .state()
            .wallet
            .clone()
            .ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
        let color = color.to_string();
        let (color, icon) = look_from(Some(&color), Some(icon), 0);
        let field = |name: &str, value: String| FieldSet {
            name: name.into(),
            value: value.into(),
            protected: Some(false),
        };
        let patch = EntryPatch {
            set: vec![
                field(COLOR_FIELD, color.to_string()),
                field(ICON_FIELD, icon.to_string()),
            ],
            ..Default::default()
        };
        (self.0.daemon)(&Request::Update { id: wallet, patch })?;
        Ok(json!({}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_look_falls_back_to_defaults() {
        assert_eq!(look_from(Some("3"), Some("safe"), 0), (3, "safe"));
        // чего нет или что испорчено: цвет по месту в списке, значок первый
        assert_eq!(look_from(None, None, 11), (2, "wallet"));
        assert_eq!(look_from(Some("99"), Some("нет такого"), 1), (1, "wallet"));
        assert_eq!(look_from(Some("красный"), None, 0), (0, "wallet"));
    }
}
