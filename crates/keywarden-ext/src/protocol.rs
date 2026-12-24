//! Протокол расширение ↔ keywarden-host ↔ keywardend.
//!
//! Внешний слой (открытым текстом, через host): ассоциация и зашифрованные конверты.
//! Внутренний слой шифруется crypto_box (X25519 + XSalsa20-Poly1305), как в KeePassXC-Browser:
//! у расширения и демона по паре ключей, демон знает открытые ключи доверенных расширений.

use crypto_box::aead::{Aead, AeadCore, OsRng};
use crypto_box::{PublicKey, SalsaBox, SecretKey};
use data_encoding::BASE64;
use serde::{Deserialize, Serialize};

pub const NONCE_LEN: usize = 24;

/// Сообщение расширения демону (через host без изменений).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Outer {
    /// Первое подключение: демон спросит пользователя и запомнит открытый ключ клиента.
    Associate {
        client_id: String,
        client_public: String,
        name: String,
    },
    Encrypted {
        client_id: String,
        nonce: String,
        message: String,
    },
    /// база заблокирована: показать лаунчер с полем пароля (без шифрования, секретов тут нет)
    OpenUnlock,
    /// цвета темы приложения, чтобы расширение выглядело так же (без шифрования: это не секрет,
    /// и нужно до подключения и при заблокированной базе)
    Theme,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OuterReply {
    Ok,
    Associated {
        server_public: String,
    },
    Encrypted {
        nonce: String,
        message: String,
    },
    /// `colors` пуст: у приложения встроенная тема
    Theme {
        mode: String,
        colors: std::collections::BTreeMap<String, String>,
    },
    Error {
        code: String,
        message: String,
    },
}

/// Запрос внутри шифрованного конверта.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BrowserRequest {
    Status,
    /// подходящие учётки для страницы (без паролей)
    GetLogins {
        url: String,
    },
    /// логин и пароль для заполнения; первый раз для сайта спрашивает пользователя
    Fill {
        id: String,
        url: String,
        /// заполнение при загрузке страницы: если сайт ещё не разрешён, отказ без вопроса
        #[serde(default)]
        quiet: bool,
        /// подписи остальных полей формы: вернуть значения своих полей записи с такими именами
        #[serde(default)]
        extra: Vec<String>,
    },
    /// карты (`card`) или личные данные (`identity`) для меню под полем: название и подпись, без значений
    DataList {
        kind: String,
    },
    /// значения карты или личных данных для страницы; первый раз для сайта спрашивает пользователя
    DataFill {
        id: String,
        url: String,
    },
    Totp {
        id: String,
        url: String,
    },
    /// есть ли уже такая учётка (для предложения сохранить/обновить)
    CheckSave {
        url: String,
        username: String,
        password: String,
    },
    Save {
        url: String,
        username: String,
        password: String,
        #[serde(default)]
        title: Option<String>,
        /// обновить эту запись вместо создания новой
        #[serde(default)]
        update_id: Option<String>,
    },
    /// надёжность пароля из предложения сохранить: оценка, сколько записей с ним уже есть и,
    /// если пользователь включил проверку утечек, сколько раз он в них встречался
    Strength {
        password: String,
        /// слова, которые делают пароль угадываемым: логин, сайт
        #[serde(default)]
        hints: Vec<String>,
    },
    /// карта (`card`) или личные данные (`identity`) с отправленной формы: есть ли уже такая
    /// запись. Ключи `fields` как токены autocomplete (`cc-number`, `given-name`…)
    CheckData {
        url: String,
        kind: String,
        fields: std::collections::BTreeMap<String, String>,
    },
    SaveData {
        url: String,
        kind: String,
        fields: std::collections::BTreeMap<String, String>,
        /// дописать в эту запись вместо создания новой
        #[serde(default)]
        update_id: Option<String>,
    },
    /// QR-код 2FA со снимка вкладки (`image`: PNG или JPEG в base64) в запись входа этого сайта.
    /// Без `id` берётся единственная такая запись, иначе ответ `OtpChoose`
    OtpFromImage {
        url: String,
        image: String,
        #[serde(default)]
        id: Option<String>,
    },
    /// `options`: keywarden_core::generator::Generate в JSON ({"mode":"password",...}); нет: по умолчанию
    Generate {
        #[serde(default)]
        options: Option<serde_json::Value>,
        /// требования поля нового пароля на странице: пароль подстраивается под них
        #[serde(default)]
        rules: Option<FieldRules>,
    },
    /// navigator.credentials.create: publicKey-опции с буферами в base64url
    PasskeyCreate {
        url: String,
        options: serde_json::Value,
    },
    /// подходящие ключи доступа для navigator.credentials.get
    PasskeyList {
        url: String,
        options: serde_json::Value,
    },
    PasskeyGet {
        url: String,
        options: serde_json::Value,
        id: String,
    },
    /// поиск по всей базе для popup расширения (без паролей)
    Search {
        query: String,
        /// keywarden_core::search::Filter в JSON: {group, kind, tag}
        #[serde(default)]
        filter: Option<serde_json::Value>,
    },
    /// папки и теги для фильтров popup
    Facets,
    /// заблокировать хранилище (кнопка замка в popup)
    Lock,
    /// убрать запись в корзину (меню записи в popup); кошельки удаляются только в приложении
    Delete {
        id: String,
    },
    /// карточка записи для popup: без пароля, с текущим кодом 2FA
    Item {
        id: String,
    },
    /// скопировать username, password или totp в системный буфер (копирует демон, браузер значение не видит)
    Copy {
        id: String,
        field: String,
    },
    /// положить в буфер обмена текст из окна расширения (пароль из генератора): как и другие
    /// копии Keywarden, он сам сотрётся из буфера
    CopyText {
        text: String,
    },
    /// показать защищённое поле в окне расширения: каждый раз с подтверждением в окне Keywarden
    Reveal {
        id: String,
        field: String,
    },
    /// шаблоны записей, которые можно завести из расширения: типы и их поля
    Templates,
    /// создать (`id` нет, нужен `kind`) или поправить запись из окна расширения.
    /// Меняется только названное: пропущенные поля остаются как были
    Edit {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        notes: Option<String>,
        /// id папки
        #[serde(default)]
        group: Option<String>,
        #[serde(default)]
        tags: Option<Vec<String>>,
        /// поля записи: (имя как в базе, значение)
        #[serde(default)]
        set: Vec<(String, String)>,
    },
}

/// Атрибуты поля пароля на странице, как их задал сайт.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FieldRules {
    /// `passwordrules` в формате Apple: "required: upper; allowed: [-_]; maxlength: 16"
    pub passwordrules: String,
    pub minlength: Option<usize>,
    pub maxlength: Option<usize>,
    pub pattern: String,
}

/// Поле записи в карточке расширения, кроме логина, пароля, адреса и кода 2FA.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ItemField {
    /// имя поля в базе: по нему поле копируют и правят
    pub name: String,
    pub label: String,
    /// у защищённого поля значения нет: его показывают точками
    pub value: Option<String>,
    pub protected: bool,
}

/// Шаблон записи для окна расширения.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Template {
    pub kind: String,
    pub label: String,
    pub fields: Vec<TemplateField>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TemplateField {
    pub name: String,
    pub label: String,
    pub protected: bool,
    pub hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ItemView {
    pub id: String,
    pub title: String,
    pub username: String,
    pub url: String,
    pub group: String,
    pub has_password: bool,
    /// код 2FA сейчас: код, сколько секунд осталось, период
    pub totp: Option<(String, u64, u64)>,
    /// login, card, crypto_wallet…
    #[serde(default)]
    pub kind: String,
    /// публичные адреса кошелька: (подпись, адрес); секреты кошелька расширению не отдаются
    #[serde(default)]
    pub addresses: Vec<(String, String)>,
    /// текст заметок записи (у кошелька пусто: там бывают секреты)
    #[serde(default)]
    pub notes: String,
    /// остальные поля записи (карта, анкета, свои поля); у кошелька и ключа доступа пусто
    #[serde(default)]
    pub fields: Vec<ItemField>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// id папки записи: для выбора папки при правке
    #[serde(default)]
    pub group_id: String,
    /// запись можно править из расширения (логин, карта, анкета, заметка)
    #[serde(default)]
    pub editable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Login {
    pub id: String,
    pub title: String,
    pub username: String,
    pub group: String,
    pub has_otp: bool,
    #[serde(default)]
    pub url: String,
    /// login, card, identity, note, ssh_key, passkey
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub depth: usize,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum BrowserReply {
    Status {
        locked: bool,
    },
    Logins {
        logins: Vec<Login>,
    },
    Credentials {
        username: String,
        password: String,
        /// свои поля записи, подошедшие по имени к полям формы: (подпись из запроса, значение)
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        extra: Vec<(String, String)>,
    },
    Totp {
        code: String,
        remaining: u64,
    },
    /// поля карты или личных данных: ключи как токены autocomplete (`cc-number`, `given-name`…)
    Data {
        fields: std::collections::BTreeMap<String, String>,
    },
    /// `new`: учётки нет, `changed`: есть с другим паролем (id), `same`: ничего не делать
    SaveCheck {
        state: String,
        id: Option<String>,
    },
    Saved {
        id: String,
    },
    /// `score` от 0 до 4 (zxcvbn), `reused`: сколько записей уже с этим паролем,
    /// `breached`: сколько раз пароль в утечках (нет: проверка утечек выключена или не удалась)
    Strength {
        score: u8,
        reused: usize,
        #[serde(default)]
        breached: Option<u64>,
    },
    /// 2FA добавлена в запись `id`; `label`: издатель и аккаунт из QR-кода, без секрета
    OtpAdded {
        id: String,
        title: String,
        label: String,
    },
    /// входов для сайта несколько: выбрать, куда положить код
    OtpChoose {
        label: String,
        candidates: Vec<Login>,
    },
    Generated {
        password: String,
        #[serde(default)]
        entropy: f64,
    },
    /// PublicKeyCredential с буферами в base64url
    Passkey {
        credential: serde_json::Value,
    },
    Passkeys {
        candidates: Vec<Login>,
    },
    Item {
        item: Box<ItemView>,
    },
    Copied,
    Revealed {
        value: String,
    },
    Templates {
        kinds: Vec<Template>,
    },
    /// действие выполнено (например, блокировка)
    Done,
    Facets {
        folders: Vec<Folder>,
        tags: Vec<(String, usize)>,
    },
    Error {
        code: String,
        message: String,
    },
}

pub struct Keypair {
    pub secret: SecretKey,
}

impl Keypair {
    pub fn generate() -> Self {
        Self {
            secret: SecretKey::generate(&mut OsRng),
        }
    }
    pub fn from_secret_b64(s: &str) -> Result<Self, String> {
        Ok(Self {
            secret: SecretKey::from(key32(s)?),
        })
    }
    pub fn public_b64(&self) -> String {
        BASE64.encode(self.secret.public_key().as_bytes())
    }
    pub fn secret_b64(&self) -> String {
        BASE64.encode(&self.secret.to_bytes())
    }
}

fn key32(s: &str) -> Result<[u8; 32], String> {
    let v = BASE64
        .decode(s.as_bytes())
        .map_err(|_| "ключ не в base64".to_string())?;
    v.try_into()
        .map_err(|_| "ключ должен быть 32 байта".to_string())
}

fn salsa(peer_public: &str, own_secret: &str) -> Result<SalsaBox, String> {
    Ok(SalsaBox::new(
        &PublicKey::from(key32(peer_public)?),
        &SecretKey::from(key32(own_secret)?),
    ))
}

/// → (nonce, ciphertext) в base64
pub fn seal(
    plaintext: &[u8],
    peer_public: &str,
    own_secret: &str,
) -> Result<(String, String), String> {
    let b = salsa(peer_public, own_secret)?;
    let nonce = SalsaBox::generate_nonce(&mut OsRng);
    let ct = b
        .encrypt(&nonce, plaintext)
        .map_err(|_| "шифрование не удалось".to_string())?;
    Ok((BASE64.encode(&nonce), BASE64.encode(&ct)))
}

pub fn open(
    nonce: &str,
    message: &str,
    peer_public: &str,
    own_secret: &str,
) -> Result<Vec<u8>, String> {
    let b = salsa(peer_public, own_secret)?;
    let n = BASE64
        .decode(nonce.as_bytes())
        .map_err(|_| "nonce не в base64".to_string())?;
    if n.len() != NONCE_LEN {
        return Err("неверная длина nonce".into());
    }
    let ct = BASE64
        .decode(message.as_bytes())
        .map_err(|_| "сообщение не в base64".to_string())?;
    b.decrypt(n.as_slice().into(), ct.as_slice())
        .map_err(|_| "сообщение не расшифровалось (чужой ключ или подделка)".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_tamper() {
        let (client, server) = (Keypair::generate(), Keypair::generate());
        let (n, m) = seal(
            br#"{"action":"status"}"#,
            &server.public_b64(),
            &client.secret_b64(),
        )
        .unwrap();
        let pt = open(&n, &m, &client.public_b64(), &server.secret_b64()).unwrap();
        assert_eq!(pt, br#"{"action":"status"}"#);

        let mut bad = BASE64.decode(m.as_bytes()).unwrap();
        bad[0] ^= 1;
        assert!(
            open(
                &n,
                &BASE64.encode(&bad),
                &client.public_b64(),
                &server.secret_b64()
            )
            .is_err()
        );
        let stranger = Keypair::generate();
        assert!(
            open(&n, &m, &stranger.public_b64(), &server.secret_b64()).is_err(),
            "чужой клиент не проходит"
        );
    }

    #[test]
    fn wire_format() {
        let r: BrowserRequest =
            serde_json::from_str(r#"{"action":"get_logins","url":"https://x.y"}"#).unwrap();
        assert!(matches!(r, BrowserRequest::GetLogins { .. }));
    }
}
