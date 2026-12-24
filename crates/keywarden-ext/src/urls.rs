//! Сопоставление адресов страницы и записи.
//!
//! Совпадение по зарегистрированному домену (eTLD+1 по Public Suffix List) с учётом поддоменов:
//! запись `github.com` подходит для `gist.github.com`, но запись `co.uk` не подходит ни к чему,
//! а `evil-github.com` и `github.com.evil.io` не подходят к `github.com`. Исключение только
//! одно: домены одного владельца из списка [`Equivalents`] (`google.com` и `youtube.com`).

use url::Url;

/// Имя поля записи с правилом совпадения адреса (обычное поле: видно и в других клиентах KeePass).
pub const MATCH_FIELD: &str = "URL Match";

/// Как адрес записи сравнивается с адресом страницы.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Match {
    /// весь зарегистрированный домен с поддоменами записи
    #[default]
    Domain,
    /// только тот же хост (и порт, если задан)
    Host,
    /// адрес страницы начинается с адреса записи
    Starts,
    /// адрес страницы равен адресу записи (без #якоря)
    Exact,
    /// запись не предлагается и не заполняется в браузере
    Never,
}

impl Match {
    /// Значение поля [`MATCH_FIELD`]; пустое и незнакомое: по домену.
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "host" => Self::Host,
            "starts" => Self::Starts,
            "exact" => Self::Exact,
            "never" => Self::Never,
            _ => Self::Domain,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Domain => "domain",
            Self::Host => "host",
            Self::Starts => "starts",
            Self::Exact => "exact",
            Self::Never => "never",
        }
    }
}

/// Встроенные группы доменов одного владельца с общим входом. Только очевидные случаи:
/// лишний домен в группе отдал бы пароль чужому сайту.
pub const BUILTIN_EQUIVALENTS: &[&[&str]] = &[
    &["google.com", "youtube.com", "gmail.com"],
    &[
        "microsoft.com",
        "live.com",
        "outlook.com",
        "hotmail.com",
        "office.com",
        "skype.com",
        "xbox.com",
    ],
    &["apple.com", "icloud.com"],
    &[
        "amazon.com",
        "amazon.ca",
        "amazon.co.uk",
        "amazon.de",
        "amazon.fr",
        "amazon.it",
        "amazon.es",
        "amazon.nl",
        "amazon.pl",
        "amazon.se",
        "amazon.com.tr",
        "amazon.co.jp",
        "amazon.in",
        "amazon.com.au",
        "amazon.com.br",
        "amazon.com.mx",
        "amazon.sg",
        "amazon.ae",
    ],
    &["yandex.ru", "ya.ru", "yandex.com", "yandex.by", "yandex.kz"],
    &["steampowered.com", "steamcommunity.com"],
];

/// Группы равнозначных доменов: запись на весь сайт одного из них подходит и к остальным.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Equivalents {
    groups: Vec<Vec<String>>,
}

impl Equivalents {
    /// `builtin`: добавить [`BUILTIN_EQUIVALENTS`]; `own`: группы пользователя (чистятся [`clean_group`]).
    pub fn new(builtin: bool, own: &[Vec<String>]) -> Self {
        let mut groups: Vec<Vec<String>> = own.iter().map(|g| clean_group(g)).collect();
        if builtin {
            groups.extend(
                BUILTIN_EQUIVALENTS
                    .iter()
                    .map(|g| g.iter().map(|d| d.to_string()).collect()),
            );
        }
        groups.retain(|g| g.len() > 1);
        Self { groups }
    }

    /// Два разных зарегистрированных домена в одной группе.
    pub fn same(&self, a: &str, b: &str) -> bool {
        a != b
            && self
                .groups
                .iter()
                .any(|g| g.iter().any(|d| d == a) && g.iter().any(|d| d == b))
    }
}

/// Группа доменов из настроек: только зарегистрированные домены ("example.co.uk", а не
/// "login.example.co.uk", "co.uk" или IP), без повторов. Схему, путь и "www." отбрасываем.
pub fn clean_group(domains: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for d in domains {
        let d = d.trim().to_lowercase();
        let host = parse(&d)
            .and_then(|u| match u.host() {
                Some(url::Host::Domain(h)) => Some(h.to_string()),
                _ => None,
            })
            .unwrap_or_default();
        let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
        if psl::domain_str(&host) == Some(host.as_str()) && !out.contains(&host) {
            out.push(host);
        }
    }
    out
}

/// То же, что [`url_matches`], с правилом записи. Равнозначные домены действуют только
/// для правила «по домену»: остальные правила просят точный адрес.
pub fn url_matches_with(page_url: &str, entry_url: &str, rule: Match, eq: &Equivalents) -> bool {
    match rule {
        Match::Domain => url_matches(page_url, entry_url) || equivalent(page_url, entry_url, eq),
        Match::Never => false,
        Match::Host => {
            let (Some(page), Some(entry)) = (parse(page_url), parse(entry_url)) else {
                return false;
            };
            page.host_str() == entry.host_str() && url_matches(page_url, entry_url)
        }
        Match::Starts | Match::Exact => {
            let (Some(mut page), Some(mut entry)) = (parse(page_url), parse(entry_url)) else {
                return false;
            };
            // схема, хост и порт должны совпасть точно: сравниваем origin, а не строки
            if page.origin() != entry.origin() || !matches!(page.scheme(), "http" | "https") {
                return false;
            }
            page.set_fragment(None);
            entry.set_fragment(None);
            if rule == Match::Exact {
                page.as_str() == entry.as_str()
            } else {
                page.as_str().starts_with(entry.as_str())
            }
        }
    }
}

pub fn url_matches(page_url: &str, entry_url: &str) -> bool {
    let (Some(page), Some(entry)) = (parse(page_url), parse(entry_url)) else {
        return false;
    };
    if !scheme_ok(&page, &entry) {
        return false;
    }
    let (Some(p), Some(e)) = (page.host_str(), entry.host_str()) else {
        return false;
    };
    if p == e {
        return port_ok(&page, &entry);
    }
    // "www." в записи значит сам сайт: вход часто живёт на соседнем поддомене (login.example.com)
    let e = e.strip_prefix("www.").unwrap_or(e);
    // запись на публичный суффикс ("co.uk", "github.io") ни к чему не подходит: у него нет eTLD+1
    let Some(entry_reg) = registrable(e) else {
        return false;
    };
    // страница должна быть тем же хостом или его поддоменом
    (p == e || p.strip_suffix(e).is_some_and(|rest| rest.ends_with('.')))
        && registrable(p) == Some(entry_reg)
        && port_ok(&page, &entry)
}

/// Запись на весь сайт ("google.com", "www.google.com") подходит и к домену из той же группы
/// ("youtube.com" с поддоменами). Запись на поддомен ("mail.google.com") не расширяется: она
/// и к соседним поддоменам своего сайта не подходит.
fn equivalent(page_url: &str, entry_url: &str, eq: &Equivalents) -> bool {
    if eq.groups.is_empty() {
        return false;
    }
    let (Some(page), Some(entry)) = (parse(page_url), parse(entry_url)) else {
        return false;
    };
    let (Some(url::Host::Domain(p)), Some(url::Host::Domain(e))) = (page.host(), entry.host())
    else {
        return false;
    };
    let e = e.strip_prefix("www.").unwrap_or(e);
    let (Some(page_reg), Some(entry_reg)) = (psl::domain_str(p), psl::domain_str(e)) else {
        return false;
    };
    scheme_ok(&page, &entry)
        && entry_reg == e
        && eq.same(entry_reg, page_reg)
        && port_ok(&page, &entry)
}

fn scheme_ok(page: &Url, entry: &Url) -> bool {
    // https-запись не отдаём странице по http: пароль ушёл бы открытым текстом
    matches!(page.scheme(), "http" | "https")
        && !(entry.scheme() == "https" && page.scheme() != "https")
}

fn port_ok(page: &Url, entry: &Url) -> bool {
    // порт в записи задан явно → должен совпасть; иначе любой
    entry.port().is_none() || entry.port_or_known_default() == page.port_or_known_default()
}

/// Зарегистрированный домен ("gist.github.com" → "github.com"); для IP и localhost сам хост.
pub fn registrable(host: &str) -> Option<String> {
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') || !host.contains('.') {
        return Some(host.to_string());
    }
    psl::domain_str(host).map(str::to_string)
}

/// Один ли это сайт: совпадает зарегистрированный домен ("www.example.com" и "login.example.com").
pub fn same_site(a: &str, b: &str) -> bool {
    registrable(a).is_some_and(|r| registrable(b).as_deref() == Some(r.as_str()))
}

/// Сайт для разрешений: хост ("accounts.google.com"), с портом, если он не обычный
/// ("localhost:3000"). Запись без порта подходит к любому порту, но разрешение даётся
/// на каждый отдельно: соседняя служба на том же хосте не получит пароль молча.
pub fn site_of(page_url: &str) -> Option<String> {
    let u = parse(page_url)?;
    let host = u.host_str()?;
    Some(match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    })
}

/// В KeePass адрес часто хранят без схемы ("github.com").
fn parse(s: &str) -> Option<Url> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    Url::parse(s).ok().filter(|u| u.has_host()).or_else(|| {
        Url::parse(&format!("https://{s}"))
            .ok()
            .filter(|u| u.has_host())
    })
}

#[cfg(test)]
mod tests {
    use super::url_matches as m;

    #[test]
    fn www_entry_covers_the_whole_site() {
        assert!(m(
            "https://login.example.com/logon",
            "https://www.example.com/signup"
        ));
        assert!(m("https://example.com/", "https://www.example.com"));
        assert!(
            !m("https://www.example.com/", "https://login.example.com"),
            "обратное неверно"
        );
        assert!(!m("https://login.example.org/", "https://www.example.com"));
        assert!(!m("https://evil.co.uk/", "https://www.co.uk"));
        assert!(!m("https://other.github.io/", "https://www.github.io"));
    }

    #[test]
    fn domains() {
        assert!(m("https://github.com/login", "https://github.com"));
        assert!(m("https://gist.github.com/", "github.com"));
        assert!(m("https://a.b.example.co.uk/x", "example.co.uk"));
        assert!(!m("https://github.com.evil.io/", "github.com"));
        assert!(!m("https://evilgithub.com/", "github.com"));
        assert!(
            !m("https://evil.co.uk/", "co.uk"),
            "публичный суффикс не подходит ни к чему"
        );
        assert!(
            !m("https://other.github.io/", "github.io"),
            "github.io тоже публичный суффикс"
        );
        assert!(
            !m("https://github.com/", "https://gist.github.com"),
            "запись на поддомен не отдаётся родителю"
        );
        assert!(
            !m("http://github.com/", "https://github.com"),
            "https-запись не для http-страницы"
        );
        assert!(m("https://github.com/", "http://github.com"));
        assert!(!m("file:///etc/passwd", "github.com"));
        assert!(!m("not a url", "github.com"));
        assert!(!m("https://github.com/", ""));
    }

    #[test]
    fn equivalent_domains() {
        use super::{Equivalents, Match, clean_group, url_matches_with};
        let eq = Equivalents::new(true, &[vec!["shop.example".into(), "example.net".into()]]);
        let w = |page: &str, entry: &str| url_matches_with(page, entry, Match::Domain, &eq);
        assert!(w("https://www.youtube.com/", "https://google.com"));
        assert!(w("https://accounts.youtube.com/", "https://www.google.com"));
        assert!(w("https://outlook.com/", "live.com"));
        assert!(w("https://www.amazon.de/ap/signin", "https://amazon.com"));
        assert!(w("https://ya.ru/", "yandex.ru"));
        assert!(
            w("https://example.net/", "https://shop.example"),
            "своя группа"
        );
        assert!(
            !w("https://youtube.com/", "https://mail.google.com"),
            "запись на поддомен не расширяется на другие домены"
        );
        assert!(!w("https://youtube.com.evil.io/", "google.com"));
        assert!(!w("https://evilyoutube.com/", "google.com"));
        assert!(!w("https://youtube.evil.com/", "google.com"));
        assert!(
            !w("http://youtube.com/", "https://google.com"),
            "https-запись не для http"
        );
        assert!(
            !w("https://youtube.com/", "https://google.com:8443"),
            "порт записи"
        );
        assert!(!w("https://github.com/", "google.com"), "домен вне групп");
        assert!(
            !w("https://icloud.com/", "google.com"),
            "домены из разных групп"
        );
        // равнозначность только для правила «по домену»
        for rule in [Match::Host, Match::Starts, Match::Exact, Match::Never] {
            assert!(!url_matches_with(
                "https://youtube.com/",
                "https://google.com",
                rule,
                &eq
            ));
        }
        let off = Equivalents::new(false, &[]);
        assert!(!url_matches_with(
            "https://youtube.com/",
            "google.com",
            Match::Domain,
            &off
        ));
        assert!(url_matches_with(
            "https://www.google.com/",
            "google.com",
            Match::Domain,
            &off
        ));

        // из настроек берутся только зарегистрированные домены
        let g = clean_group(&[
            " HTTPS://www.Example.org/login ".into(),
            "example.org".into(),
            "login.example.com".into(),
            "co.uk".into(),
            "github.io".into(),
            "192.168.1.1".into(),
            "localhost".into(),
            "example.co.uk".into(),
            "".into(),
        ]);
        assert_eq!(g, vec!["example.org", "example.co.uk"]);
        assert!(
            !Equivalents::new(false, &[vec!["example.org".into(), "co.uk".into()]])
                .same("example.org", "co.uk"),
            "группа из одного домена после чистки не действует"
        );
    }

    #[test]
    fn rules() {
        use super::{Equivalents, Match};
        let w = |page: &str, entry: &str, rule| {
            super::url_matches_with(page, entry, rule, &Equivalents::default())
        };
        assert_eq!(Match::parse(" Host "), Match::Host);
        assert_eq!(Match::parse("что-то"), Match::Domain);
        for r in [
            Match::Domain,
            Match::Host,
            Match::Starts,
            Match::Exact,
            Match::Never,
        ] {
            assert_eq!(Match::parse(r.name()), r);
        }
        assert!(w("https://gist.github.com/", "github.com", Match::Domain));
        assert!(!w("https://gist.github.com/", "github.com", Match::Host));
        assert!(w("https://github.com/login", "github.com", Match::Host));
        assert!(!w("http://github.com/", "https://github.com", Match::Host));
        assert!(w(
            "https://host.io/team/a?x=1",
            "https://host.io/team/",
            Match::Starts
        ));
        assert!(!w(
            "https://host.io/other",
            "https://host.io/team/",
            Match::Starts
        ));
        assert!(!w(
            "https://host.io.evil.com/team/",
            "https://host.io/team/",
            Match::Starts
        ));
        assert!(!w(
            "http://host.io/team/",
            "https://host.io/team/",
            Match::Starts
        ));
        assert!(w(
            "https://host.io/login#top",
            "https://host.io/login",
            Match::Exact
        ));
        assert!(!w(
            "https://host.io/login?next=1",
            "https://host.io/login",
            Match::Exact
        ));
        assert!(!w("https://github.com/", "github.com", Match::Never));
    }

    #[test]
    fn ports_and_local() {
        assert!(m("http://localhost:8080/", "http://localhost:8080"));
        assert!(!m("http://localhost:9090/", "http://localhost:8080"));
        assert!(m("https://192.168.1.1/", "https://192.168.1.1"));
        assert!(!m("https://192.168.1.2/", "https://192.168.1.1"));
        // разрешение сайта привязано к порту, если он не обычный для схемы
        assert_eq!(
            super::site_of("http://localhost:3000/x").as_deref(),
            Some("localhost:3000")
        );
        assert_eq!(
            super::site_of("https://example.com:443/").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            super::site_of("https://accounts.example.com/").as_deref(),
            Some("accounts.example.com")
        );
    }
}
