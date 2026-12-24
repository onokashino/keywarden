//! Генератор паролей и парольных фраз (словарь EFF large, 7776 слов, CC-BY 3.0).

use crate::secret::Secret;
use serde::{Deserialize, Serialize};

const WORDLIST: &str = include_str!("../data/eff_large_wordlist.txt");
const AMBIGUOUS: &str = "Il1O0o|`'\"";
const SYMBOLS: &str = "!@#$%^&*()-_=+[]{};:,.<>/?~";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PasswordOptions {
    pub length: usize,
    pub lower: bool,
    pub upper: bool,
    pub digits: bool,
    pub symbols: bool,
    pub exclude_ambiguous: bool,
    /// свои спецсимволы вместо стандартных: сайт принимает только такие (правила `passwordrules`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol_set: Option<String>,
    /// не больше стольких одинаковых символов подряд
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_consecutive: Option<usize>,
}

impl Default for PasswordOptions {
    fn default() -> Self {
        Self {
            length: 20,
            lower: true,
            upper: true,
            digits: true,
            symbols: true,
            exclude_ambiguous: true,
            symbol_set: None,
            max_consecutive: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PassphraseOptions {
    pub words: usize,
    pub separator: String,
    pub capitalize: bool,
    /// добавить цифру к случайному слову (для сайтов, которые требуют цифру)
    pub number: bool,
}

impl Default for PassphraseOptions {
    fn default() -> Self {
        Self {
            words: 6,
            separator: "-".into(),
            capitalize: false,
            number: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Generate {
    Password(PasswordOptions),
    Passphrase(PassphraseOptions),
}

impl Default for Generate {
    fn default() -> Self {
        Self::Password(PasswordOptions::default())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Generated {
    pub value: Secret,
    pub entropy_bits: f64,
}

pub fn generate(g: &Generate) -> Generated {
    match g {
        Generate::Password(o) => password(o),
        Generate::Passphrase(o) => passphrase(o),
    }
}

pub fn password(o: &PasswordOptions) -> Generated {
    let keep = |set: &str| -> Vec<char> {
        let clear: Vec<char> = set
            .chars()
            .filter(|c| !o.exclude_ambiguous || !AMBIGUOUS.contains(*c))
            .collect();
        // набор сайта может состоять из одних похожих символов: тогда берём его как есть
        if clear.is_empty() {
            set.chars().collect()
        } else {
            clear
        }
    };
    let mut classes: Vec<Vec<char>> = Vec::new();
    if o.lower {
        classes.push(keep("abcdefghijklmnopqrstuvwxyz"));
    }
    if o.upper {
        classes.push(keep("ABCDEFGHIJKLMNOPQRSTUVWXYZ"));
    }
    if o.digits {
        classes.push(keep("0123456789"));
    }
    if o.symbols {
        let set = o.symbol_set.as_deref().filter(|s| !s.is_empty());
        classes.push(keep(set.unwrap_or(SYMBOLS)));
    }
    if classes.is_empty() {
        classes.push(keep("abcdefghijklmnopqrstuvwxyz"));
    }
    let all: Vec<char> = classes.concat();
    let len = o.length.clamp(classes.len().max(4), 256);

    // по символу из каждого выбранного класса, остальное из общего набора, потом перемешать
    let draw = || {
        let mut chars: Vec<char> = classes.iter().map(|c| c[pick(c.len())]).collect();
        chars.extend((chars.len()..len).map(|_| all[pick(all.len())]));
        shuffle(&mut chars);
        chars
    };
    let mut chars = draw();
    // ponytail: повтор подряд лечим новой попыткой; при ограничении от 2 и наборе от 10 символов
    // почти всегда хватает первой, после сотни сдаёмся и отдаём как есть
    if let Some(n) = o.max_consecutive.filter(|n| *n > 0) {
        let fits = |c: &[char]| c.windows(n + 1).all(|w| w.iter().any(|x| *x != w[0]));
        for _ in 0..100 {
            if fits(&chars) {
                break;
            }
            chars = draw();
        }
    }
    Generated {
        value: Secret::new(chars.into_iter().collect::<String>()),
        entropy_bits: len as f64 * (all.len() as f64).log2(),
    }
}

pub fn passphrase(o: &PassphraseOptions) -> Generated {
    let words: Vec<&str> = WORDLIST
        .lines()
        .filter_map(|l| l.split('\t').nth(1))
        .collect();
    let n = o.words.clamp(3, 20);
    let mut chosen: Vec<String> = (0..n)
        .map(|_| {
            let w = words[pick(words.len())];
            if o.capitalize {
                let mut c = w.chars();
                c.next()
                    .map(|f| f.to_uppercase().chain(c).collect())
                    .unwrap_or_default()
            } else {
                w.to_string()
            }
        })
        .collect();
    let mut bits = n as f64 * (words.len() as f64).log2();
    if o.number {
        let i = pick(n);
        chosen[i].push_str(&pick(10).to_string());
        bits += 10f64.log2() + (n as f64).log2();
    }
    Generated {
        value: Secret::new(chosen.join(&o.separator)),
        entropy_bits: bits,
    }
}

/// Равномерное число в 0..n из ОС-генератора (без смещения по модулю).
fn pick(n: usize) -> usize {
    rand::random_range(0..n)
}

fn shuffle<T>(v: &mut [T]) {
    for i in (1..v.len()).rev() {
        v.swap(i, pick(i + 1));
    }
}

/// Требования поля к паролю, собранные из атрибутов: что разрешено и какой длины.
#[derive(Debug, Default, PartialEq)]
struct Limits {
    chars: std::collections::BTreeSet<char>,
    min: Option<usize>,
    max: Option<usize>,
    consecutive: Option<usize>,
}

impl Limits {
    fn at_least(&mut self, n: usize) {
        self.min = Some(self.min.map_or(n, |m| m.max(n)));
    }
    fn at_most(&mut self, n: usize) {
        self.max = Some(self.max.map_or(n, |m| m.min(n)));
    }
}

const SPECIAL: &str = "-~!@#$%^&*_+=`|(){}[:;\"'<>,.?]";

/// Части через `sep` вне квадратных скобок: в своём наборе символов `[;,]` разделителей нет.
/// Закрывающая скобка сразу после открывающей считается символом набора, как у Apple.
fn split_outside(s: &str, sep: char) -> Vec<String> {
    let (mut out, mut cur, mut inside, mut first) = (vec![], String::new(), false, false);
    for c in s.chars() {
        if inside {
            inside = !(c == ']' && !first);
            first = false;
        } else if c == '[' {
            (inside, first) = (true, true);
        } else if c == sep {
            out.push(std::mem::take(&mut cur));
            continue;
        }
        cur.push(c);
    }
    out.push(cur);
    out
}

/// Атрибут `passwordrules` (https://developer.apple.com/password-rules/):
/// `required: upper; required: digit; allowed: [-_]; max-consecutive: 2; minlength: 8`.
/// Незнакомые правила и классы пропускаются.
fn parse_rules(rules: &str, out: &mut Limits) {
    for rule in split_outside(rules, ';') {
        let Some((name, value)) = rule.split_once(':') else {
            continue;
        };
        let number = || value.trim().parse::<usize>().ok().filter(|n| *n > 0);
        match name.trim().to_ascii_lowercase().as_str() {
            "required" | "allowed" => {
                for class in split_outside(value, ',') {
                    let class = class.trim();
                    let set: String = match class.to_ascii_lowercase().as_str() {
                        "upper" => ('A'..='Z').collect(),
                        "lower" => ('a'..='z').collect(),
                        "digit" => ('0'..='9').collect(),
                        "special" => SPECIAL.into(),
                        // сами генерируем только ASCII: юникод сайта ему не мешает
                        "ascii-printable" | "unicode" => ('!'..='~').collect(),
                        _ => match class.strip_prefix('[').and_then(|c| c.strip_suffix(']')) {
                            Some(custom) => custom.into(),
                            None => continue,
                        },
                    };
                    out.chars.extend(set.chars().filter(char::is_ascii_graphic));
                }
            }
            "minlength" => number().into_iter().for_each(|n| out.at_least(n)),
            "maxlength" => number().into_iter().for_each(|n| out.at_most(n)),
            "max-consecutive" => {
                if let Some(n) = number() {
                    out.consecutive = Some(out.consecutive.map_or(n, |m| m.min(n)));
                }
            }
            _ => {}
        }
    }
}

/// Простой атрибут `pattern`: один класс символов и сколько их (`[A-Za-z0-9]{8,16}`, `\d{6}`,
/// `[a-z0-9_]+`). → (символы, от, до). Остальные выражения не разбираем: `None`.
fn parse_pattern(pattern: &str) -> Option<(Vec<char>, usize, Option<usize>)> {
    let p = pattern.trim();
    let p = p.strip_prefix('^').unwrap_or(p);
    let p = p.strip_suffix('$').unwrap_or(p);
    let escape = |c: char| -> Option<Vec<char>> {
        Some(match c {
            'd' => ('0'..='9').collect(),
            'w' => ('a'..='z')
                .chain('A'..='Z')
                .chain('0'..='9')
                .chain(['_'])
                .collect(),
            c if c.is_ascii_punctuation() => vec![c],
            _ => return None,
        })
    };
    let (chars, rest): (Vec<char>, &str) = if let Some(body) = p.strip_prefix('[') {
        let end = body
            .char_indices()
            .skip(1)
            .find(|(i, c)| *c == ']' && !body[..*i].ends_with('\\'))?
            .0;
        let (class, rest) = (&body[..end], &body[end + 1..]);
        if class.starts_with('^') {
            return None;
        }
        let items: Vec<char> = class.chars().collect();
        let mut chars = vec![];
        let mut i = 0;
        while i < items.len() {
            match items[i] {
                '\\' => {
                    chars.extend(escape(*items.get(i + 1)?)?);
                    i += 2;
                }
                a if items.get(i + 1) == Some(&'-') && i + 2 < items.len() => {
                    let b = items[i + 2];
                    if !(a.is_ascii() && b.is_ascii() && a <= b) {
                        return None;
                    }
                    chars.extend(a..=b);
                    i += 3;
                }
                c => {
                    chars.push(c);
                    i += 1;
                }
            }
        }
        (chars, rest)
    } else {
        let body = p.strip_prefix('\\')?;
        let c = body.chars().next()?;
        (escape(c)?, &body[c.len_utf8()..])
    };
    let (min, max) = match rest {
        "+" => (1, None),
        "*" => (0, None),
        q => {
            let q = q.strip_prefix('{')?.strip_suffix('}')?;
            match q.split_once(',') {
                None => {
                    let n = q.trim().parse().ok()?;
                    (n, Some(n))
                }
                Some((a, b)) => (
                    a.trim().parse().ok()?,
                    match b.trim() {
                        "" => None,
                        b => Some(b.parse().ok()?),
                    },
                ),
            }
        }
    };
    let chars: Vec<char> = chars.into_iter().filter(char::is_ascii_graphic).collect();
    (!chars.is_empty()).then_some((chars, min, max))
}

/// Настройки генератора с учётом требований поля: `passwordrules` (формат Apple), `minlength`,
/// `maxlength` и простого `pattern`. Из `base` берутся длина и «без похожих символов», классы
/// символов задаёт сайт. `None`: ничего применимого в атрибутах нет.
pub fn with_rules(
    base: &PasswordOptions,
    rules: &str,
    minlength: Option<usize>,
    maxlength: Option<usize>,
    pattern: &str,
) -> Option<PasswordOptions> {
    let mut l = Limits::default();
    parse_rules(rules, &mut l);
    if let Some((chars, min, max)) = parse_pattern(pattern) {
        // и правила, и шаблон должны выполняться: общее из наборов, если оно есть
        let both: Vec<char> = chars
            .iter()
            .copied()
            .filter(|c| l.chars.contains(c))
            .collect();
        if l.chars.is_empty() || !both.is_empty() {
            l.chars = (if l.chars.is_empty() { chars } else { both })
                .into_iter()
                .collect();
        }
        l.at_least(min);
        max.into_iter().for_each(|m| l.at_most(m));
    }
    minlength
        .filter(|n| *n > 0)
        .into_iter()
        .for_each(|n| l.at_least(n));
    maxlength
        .filter(|n| *n > 0)
        .into_iter()
        .for_each(|n| l.at_most(n));
    if l == Limits::default() {
        return None;
    }
    let mut o = base.clone();
    let has = |f: fn(&char) -> bool| l.chars.iter().any(f);
    if has(char::is_ascii_alphanumeric) || has(char::is_ascii_punctuation) {
        // ponytail: часть букв или цифр из своего набора ([abc]) включает весь класс; таких
        // правил у сайтов почти нет, иначе нужны свои наборы и для букв
        o.lower = has(char::is_ascii_lowercase);
        o.upper = has(char::is_ascii_uppercase);
        o.digits = has(char::is_ascii_digit);
        let specials: String = l
            .chars
            .iter()
            .filter(|c| c.is_ascii_punctuation())
            .collect();
        o.symbols = !specials.is_empty();
        o.symbol_set =
            (o.symbols && !SYMBOLS.chars().all(|c| specials.contains(c))).then_some(specials);
    }
    // длиннее предела сайт не примет вовсе, поэтому верхняя граница важнее нижней
    o.length = o.length.max(l.min.unwrap_or(0)).min(l.max.unwrap_or(256));
    o.max_consecutive = l.consecutive;
    Some(o)
}

/// Скопированный из генератора пароль. Буфер обмена очищается сам, и без этой записи
/// пароль, который ещё не успели сохранить, пропал бы насовсем.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Remembered {
    pub value: crate::secret::Secret,
    /// когда скопирован, «2026-11-29 22:10»
    pub at: String,
}

/// История генератора лежит в самой базе (зашифрованные служебные данные).
const HISTORY_KEY: &str = "KEYWARDEN_GENERATOR_HISTORY";
/// Сколько последних паролей помним.
pub const HISTORY_KEEP: usize = 20;

pub fn history(db: &keepass::Database) -> Vec<Remembered> {
    match db
        .meta
        .custom_data
        .get(HISTORY_KEY)
        .and_then(|c| c.value.as_ref())
    {
        Some(keepass::db::CustomDataValue::String(s)) if !s.is_empty() => {
            serde_json::from_str(s).unwrap_or_default()
        }
        _ => vec![],
    }
}

fn set_history(db: &mut keepass::Database, items: &[Remembered]) {
    // пустое значение, а не удаление ключа: при слиянии копий удалённый ключ вернулся бы
    let value = if items.is_empty() {
        String::new()
    } else {
        serde_json::to_string(items).expect("сериализация строк")
    };
    db.meta.custom_data.insert(
        HISTORY_KEY.into(),
        keepass::db::CustomDataItem {
            value: Some(keepass::db::CustomDataValue::String(value)),
            last_modification_time: Some(keepass::db::Times::now()),
        },
    );
}

/// Запомнить скопированный пароль: новые сверху, повтор поднимается наверх.
pub fn remember(db: &mut keepass::Database, value: &crate::secret::Secret, at: &str) {
    let mut items = history(db);
    items.retain(|i| i.value.expose() != value.expose());
    items.insert(
        0,
        Remembered {
            value: value.clone(),
            at: at.into(),
        },
    );
    items.truncate(HISTORY_KEEP);
    set_history(db, &items);
}

pub fn clear_history(db: &mut keepass::Database) {
    set_history(db, &[]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_has_every_class() {
        for _ in 0..200 {
            let p = password(&PasswordOptions {
                length: 8,
                ..Default::default()
            });
            let s = p.value.expose();
            assert_eq!(s.chars().count(), 8);
            assert!(s.chars().any(|c| c.is_ascii_lowercase()));
            assert!(s.chars().any(|c| c.is_ascii_uppercase()));
            assert!(s.chars().any(|c| c.is_ascii_digit()));
            assert!(s.chars().any(|c| SYMBOLS.contains(c)));
            assert!(!s.chars().any(|c| AMBIGUOUS.contains(c)));
        }
        let digits = password(&PasswordOptions {
            length: 6,
            lower: false,
            upper: false,
            symbols: false,
            ..Default::default()
        });
        assert!(digits.value.expose().chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn site_rules_shape_the_password() {
        let base = PasswordOptions::default();
        // правила Apple: обязательные классы, свои спецсимволы, длина и повторы подряд
        let o = with_rules(
            &base,
            "required: upper; required: lower; required: digit; required: [-_.]; max-consecutive: 2; maxlength: 16",
            None,
            None,
            "",
        )
        .unwrap();
        assert!(o.upper && o.lower && o.digits && o.symbols);
        assert_eq!(o.symbol_set.as_deref(), Some("-._"));
        assert_eq!((o.length, o.max_consecutive), (16, Some(2)));
        for _ in 0..200 {
            let p = password(&o).value.expose().to_string();
            assert_eq!(p.chars().count(), 16, "{p}");
            assert!(
                p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)),
                "{p}"
            );
            assert!(p.chars().any(|c| "-_.".contains(c)), "{p}");
            let c: Vec<char> = p.chars().collect();
            assert!(c.windows(3).all(|w| !(w[0] == w[1] && w[1] == w[2])), "{p}");
        }
        // только разрешённые классы: цифры и строчные, без спецсимволов
        let o = with_rules(
            &base,
            "allowed: lower, digit; minlength: 24",
            None,
            None,
            "",
        )
        .unwrap();
        assert!(o.lower && o.digits && !o.upper && !o.symbols);
        assert_eq!(o.length, 24);
        // весь ASCII: стандартный набор спецсимволов, длина из атрибутов поля
        let o = with_rules(&base, "allowed: ascii-printable", Some(8), Some(12), "").unwrap();
        assert!(o.symbols && o.symbol_set.is_none());
        assert_eq!(o.length, 12);
        // ; и , внутри своего набора не разделяют правила
        let o = with_rules(&base, "required: [;,]; required: digit", None, None, "").unwrap();
        assert_eq!(o.symbol_set.as_deref(), Some(",;"));
        assert!(!o.upper && !o.lower && o.digits);
        // простой pattern: класс и количество
        let o = with_rules(&base, "", None, None, "[0-9]{6}").unwrap();
        assert!(o.digits && !o.lower && !o.upper && !o.symbols);
        assert_eq!(o.length, 6);
        let p = password(&o).value.expose().to_string();
        assert!(p.len() == 6 && p.chars().all(|c| c.is_ascii_digit()), "{p}");
        let o = with_rules(&base, "", None, None, r"^[A-Za-z0-9_\-]{8,14}$").unwrap();
        assert!(o.lower && o.upper && o.digits && o.symbols);
        assert_eq!((o.length, o.symbol_set.as_deref()), (14, Some("-_")));
        assert_eq!(
            with_rules(&base, "", None, None, r"\d+").unwrap().length,
            20
        );
        // нечего применять или не разобрать: None, генератор берёт свои настройки
        assert_eq!(with_rules(&base, "", None, None, ""), None);
        assert_eq!(
            with_rules(&base, "nonsense; foo: bar", None, None, "(a|b)+"),
            None
        );
        assert_eq!(
            with_rules(&base, "required: weird", None, None, "[^abc]{4}"),
            None
        );
        // нижняя граница больше верхней: побеждает верхняя (длиннее сайт не примет)
        assert_eq!(
            with_rules(&base, "minlength: 30; maxlength: 10", None, None, "")
                .unwrap()
                .length,
            10
        );
        // набор только из похожих символов не ломает генератор
        let o = with_rules(&base, "required: [|]", None, None, "").unwrap();
        assert!(password(&o).value.expose().contains('|'));
    }

    #[test]
    fn passphrase_shape() {
        assert_eq!(WORDLIST.lines().count(), 7776);
        let p = passphrase(&PassphraseOptions {
            words: 5,
            separator: " ".into(),
            capitalize: true,
            number: true,
        });
        let words: Vec<_> = p.value.expose().split(' ').collect();
        assert_eq!(words.len(), 5);
        assert!(
            words
                .iter()
                .all(|w| w.chars().next().unwrap().is_uppercase())
        );
        assert!(p.value.expose().chars().any(|c| c.is_ascii_digit()));
        assert!(p.entropy_bits > 64.0);
    }

    #[test]
    fn copied_passwords_stay_in_the_vault() {
        let mut db = keepass::Database::new();
        assert!(history(&db).is_empty());
        remember(&mut db, &"first".into(), "2026-11-29 22:10");
        remember(&mut db, &"second".into(), "2026-11-29 22:11");
        // повтор не дублируется, а поднимается наверх с новым временем
        remember(&mut db, &"first".into(), "2026-11-29 22:12");
        let h = history(&db);
        assert_eq!(h.len(), 2);
        assert_eq!(
            (h[0].value.expose(), h[0].at.as_str()),
            ("first", "2026-11-29 22:12")
        );
        for i in 0..HISTORY_KEEP + 5 {
            remember(&mut db, &format!("p{i}").into(), "t");
        }
        assert_eq!(history(&db).len(), HISTORY_KEEP);
        clear_history(&mut db);
        assert!(history(&db).is_empty());
    }
}
