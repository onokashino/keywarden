//! Секреты для скриптов: ссылки `kw://запись/поле` (`kw read`) и подстановка их в
//! переменные окружения команды (`kw run`), как `op read` и `op run` у 1Password.

use std::io::{BufRead, Write};

/// С этого начинается ссылка на секрет в переменной окружения или в `kw read`.
pub const SCHEME: &str = "kw://";

/// Ссылка → (запись, поле). Поле идёт после последней косой черты; без неё это пароль.
/// Запись с «/» в названии указывают по id.
pub fn split(reference: &str) -> (&str, &str) {
    let Some(rest) = reference.strip_prefix(SCHEME) else {
        return (reference, "password");
    };
    match rest.rsplit_once('/') {
        Some((entry, field)) if !entry.is_empty() && !field.is_empty() => (entry, field),
        _ => (rest.trim_end_matches('/'), "password"),
    }
}

/// Строки файла окружения: `ИМЯ=значение`, `export ИМЯ=значение`, кавычки вокруг значения
/// снимаются, пустые строки и `#` пропускаются.
pub fn env_file(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = vec![];
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((name, value)) = line.split_once('=') else {
            return Err(keywarden_core::tr!("строка {n}: нет знака =", n = n + 1));
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(keywarden_core::tr!(
                "строка {n}: неверное имя переменной",
                n = n + 1
            ));
        }
        let value = value.trim();
        let value = [('"', '"'), ('\'', '\'')]
            .iter()
            .find_map(|(open, close)| value.strip_prefix(*open)?.strip_suffix(*close))
            .unwrap_or(value);
        out.push((name.to_string(), value.to_string()));
    }
    Ok(out)
}

/// Короче этого секрет в выводе не прячется: иначе пропадали бы обычные слова и цифры.
const MASK_MIN: usize = 3;

/// Что ставится вместо секрета в выводе команды: одно и то же на любом языке, по нему
/// скрипт узнаёт спрятанное.
pub const MASK: &str = "<concealed by kw>";

/// Заменить в строке все секреты. Длинные первыми: короткий может быть частью длинного.
pub fn mask(line: &str, secrets: &[String]) -> String {
    let mut sorted: Vec<&String> = secrets
        .iter()
        .filter(|s| s.chars().count() >= MASK_MIN)
        .collect();
    sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut out = line.to_string();
    for s in sorted {
        if out.contains(s.as_str()) {
            out = out.replace(s.as_str(), MASK);
        }
    }
    out
}

/// Переписать поток построчно, пряча секреты. Строки, не похожие на текст, идут как есть.
pub fn copy_masked(from: impl std::io::Read, mut to: impl Write, secrets: &[String]) {
    let mut reader = std::io::BufReader::new(from);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        let written = match std::str::from_utf8(&line) {
            Ok(text) => to.write_all(mask(text, secrets).as_bytes()),
            Err(_) => to.write_all(&line),
        };
        if written.and_then(|_| to.flush()).is_err() {
            return;
        }
        line.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_name_the_entry_and_the_field() {
        assert_eq!(split("kw://GitHub/username"), ("GitHub", "username"));
        assert_eq!(split("kw://GitHub"), ("GitHub", "password"));
        assert_eq!(split("kw://GitHub/"), ("GitHub", "password"));
        // поле после последней черты: в названии записи черта остаётся
        assert_eq!(
            split("kw://work/github.com/token"),
            ("work/github.com", "token")
        );
        // без схемы: просто запрос записи
        assert_eq!(split("GitHub"), ("GitHub", "password"));
    }

    #[test]
    fn env_file_lines_are_read_like_a_shell_would() {
        let text = "# база\nexport DB_PASS=\"kw://db/password\"\nTOKEN='a=b'\n\nPLAIN=x\n";
        assert_eq!(
            env_file(text).unwrap(),
            vec![
                ("DB_PASS".into(), "kw://db/password".into()),
                ("TOKEN".into(), "a=b".into()),
                ("PLAIN".into(), "x".into()),
            ]
        );
        assert!(env_file("BROKEN").is_err());
        assert!(env_file("BAD NAME=1").is_err());
    }

    #[test]
    fn secrets_are_masked_longest_first_and_short_ones_stay() {
        let secrets = vec![
            "hunter".to_string(),
            "hunter2".to_string(),
            "ab".to_string(),
        ];
        assert_eq!(mask("pw=hunter2 ab", &secrets), format!("pw={MASK} ab"));
        let mut out = vec![];
        copy_masked(&b"one hunter\ntwo\n"[..], &mut out, &secrets);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("one {MASK}\ntwo\n")
        );
    }
}
