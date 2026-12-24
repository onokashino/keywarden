//! Закрытые ключи SSH не в формате OpenSSH: PuTTY (.ppk), PEM PKCS#1 и SEC1, PKCS#8.
//! В базу ключ ложится незашифрованным OpenSSH: база и так зашифрована, а KeePassXC его прочтёт.

use keywarden_core::ppk;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs8::{ObjectIdentifier, PrivateKeyInfo};
use ssh_key::private::{EcdsaKeypair, Ed25519Keypair, Ed25519PrivateKey, KeypairData, RsaKeypair};
use ssh_key::{LineEnding, PrivateKey};
use std::fmt::Display;
use zeroize::Zeroizing;

const ED25519: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.112");

/// Ключ PuTTY или PEM, переведённый в OpenSSH. `None`: файл не из них, его читает OpenSSH.
pub fn convert(data: &[u8], passphrase: &str) -> Result<Option<Zeroizing<String>>, String> {
    let (keypair, comment) = if ppk::is_ppk(data) {
        let key = ppk::parse(data, passphrase)?;
        (from_ppk(&key)?, key.comment)
    } else {
        match from_pem(&String::from_utf8_lossy(data)) {
            None => return Ok(None),
            Some(keypair) => (keypair?, String::new()),
        }
    };
    PrivateKey::new(keypair, comment)
        .and_then(|k| k.to_openssh(LineEnding::LF))
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Имя вложения без расширения чужого формата: внутри теперь ключ OpenSSH.
/// Ключи SSH в записях, которые пришли не в формате OpenSSH (1Password и Proton Pass
/// отдают PKCS#8): перевести в OpenSSH, иначе агент их не отдаст. Ключи с паролем и
/// непонятные остаются как есть. Ответ: названия записей, чьи ключи переведены.
pub fn fix_imported_keys(db: &mut keepass::Database) -> Vec<String> {
    use keywarden_core::{keeagent, model};
    let mut todo = vec![];
    for e in db.iter_all_entries() {
        let Some(name) = e
            .attachment_by_name(model::KEEAGENT_SETTINGS)
            .and_then(|a| keeagent::parse(a.data.get()))
            .and_then(|s| s.attachment)
        else {
            continue;
        };
        let Some(data) = e.attachment_by_name(&name).map(|a| a.data.get().clone()) else {
            continue;
        };
        if let Ok(Some(openssh)) = convert(&data, "") {
            let title = e
                .get(keepass::db::fields::TITLE)
                .unwrap_or_default()
                .to_string();
            todo.push((e.id(), name, openssh, title));
        }
    }
    let mut fixed = vec![];
    for (id, name, openssh, title) in todo {
        fixed.push(title);
        if let Some(mut e) = db.entry_mut(id) {
            e.remove_attachment_by_name(&name);
            e.add_attachment(
                name,
                keepass::db::Value::protected(openssh.as_bytes().to_vec()),
            );
        }
    }
    fixed
}

pub fn file_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && ["ppk", "pem", "key"]
                    .iter()
                    .any(|x| ext.eq_ignore_ascii_case(x)) =>
        {
            stem.into()
        }
        _ => name.into(),
    }
}

fn corrupt(e: impl Display) -> String {
    tr!("ключ не прочитан: {e}", e = e)
}

fn unsupported(kind: impl Display) -> String {
    tr!(
        "тип ключа {kind} не поддерживается: подойдут ssh-ed25519, ssh-rsa и ecdsa-sha2-nistp256",
        kind = kind
    )
}

fn p256_only() -> String {
    tr!("ключ EC не прочитан: поддерживается только кривая P-256").into()
}

/// Строка SSH: длина u32 и байты.
fn take<'a>(buf: &mut &'a [u8]) -> Result<&'a [u8], String> {
    let bad = || corrupt("PuTTY");
    let (len, rest) = buf.split_at_checked(4).ok_or_else(bad)?;
    let len = u32::from_be_bytes(len.try_into().map_err(|_| bad())?) as usize;
    let (value, rest) = rest.split_at_checked(len).ok_or_else(bad)?;
    *buf = rest;
    Ok(value)
}

fn from_ppk(key: &ppk::Ppk) -> Result<KeypairData, String> {
    let mut public = &key.public[..];
    let mut private = &key.private[..];
    // закрытая часть самодостаточна, кроме RSA: n и e лежат только в открытой
    match key.algorithm.as_str() {
        "ssh-ed25519" => {
            let seed: &[u8; 32] = take(&mut private)?
                .try_into()
                .map_err(|_| corrupt("ed25519"))?;
            Ok(Ed25519Keypair::from(Ed25519PrivateKey::from_bytes(seed)).into())
        }
        "ssh-rsa" => {
            take(&mut public)?;
            let big = rsa::BigUint::from_bytes_be;
            let e = big(take(&mut public)?);
            let n = big(take(&mut public)?);
            let d = big(take(&mut private)?);
            let p = big(take(&mut private)?);
            let q = big(take(&mut private)?);
            rsa_keypair(&rsa::RsaPrivateKey::from_components(n, e, d, vec![p, q]).map_err(corrupt)?)
        }
        "ecdsa-sha2-nistp256" => {
            // mpint: впереди может стоять нулевой байт знака
            let scalar = take(&mut private)?;
            let start = scalar.iter().position(|b| *b != 0).unwrap_or(scalar.len());
            let secret = p256::SecretKey::from_slice(&scalar[start..]).map_err(|_| p256_only())?;
            Ok(p256_keypair(secret))
        }
        other => Err(unsupported(other)),
    }
}

const PEM_LABELS: [&str; 4] = [
    "RSA PRIVATE KEY",
    "EC PRIVATE KEY",
    "PRIVATE KEY",
    "ENCRYPTED PRIVATE KEY",
];

/// Блок PEM с закрытым ключом; рядом могут быть другие (openssl ecparam пишет EC PARAMETERS).
fn from_pem(text: &str) -> Option<Result<KeypairData, String>> {
    let (label, body) = PEM_LABELS.iter().find_map(|label| {
        let begin = format!("-----BEGIN {label}-----");
        let start = text.find(&begin)? + begin.len();
        let len = text[start..].find(&format!("-----END {label}-----"))?;
        Some((*label, &text[start..start + len]))
    })?;
    if label == "ENCRYPTED PRIVATE KEY" || body.contains("Proc-Type: 4,ENCRYPTED") {
        return Some(Err(tr!(
            "зашифрованный ключ PEM не поддерживается: переведите его в OpenSSH командой ssh-keygen -p -f <файл>"
        )
        .into()));
    }
    let base64: String = body.split_whitespace().collect();
    let der = match data_encoding::BASE64.decode(base64.as_bytes()) {
        Ok(der) => Zeroizing::new(der),
        Err(e) => return Some(Err(corrupt(e))),
    };
    Some(match label {
        "RSA PRIVATE KEY" => rsa::RsaPrivateKey::from_pkcs1_der(&der)
            .map_err(corrupt)
            .and_then(|k| rsa_keypair(&k)),
        "EC PRIVATE KEY" => p256::SecretKey::from_sec1_der(&der)
            .map(p256_keypair)
            .map_err(|_| p256_only()),
        _ => from_pkcs8(&der),
    })
}

fn from_pkcs8(der: &[u8]) -> Result<KeypairData, String> {
    let info = PrivateKeyInfo::try_from(der).map_err(corrupt)?;
    let oid = info.algorithm.oid;
    if oid == rsa::pkcs1::ALGORITHM_OID {
        rsa_keypair(&rsa::RsaPrivateKey::try_from(info).map_err(corrupt)?)
    } else if oid == p256::elliptic_curve::ALGORITHM_OID {
        p256::SecretKey::try_from(info)
            .map(p256_keypair)
            .map_err(|_| p256_only())
    } else if oid == ED25519 {
        // RFC 8410: закрытый ключ это OCTET STRING с 32 байтами внутри
        let seed: &[u8; 32] = info
            .private_key
            .strip_prefix(&[0x04, 0x20])
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| corrupt("ed25519"))?;
        Ok(Ed25519Keypair::from(Ed25519PrivateKey::from_bytes(seed)).into())
    } else {
        Err(unsupported(oid))
    }
}

fn rsa_keypair(key: &rsa::RsaPrivateKey) -> Result<KeypairData, String> {
    RsaKeypair::try_from(key)
        .map(Into::into)
        .map_err(|e| e.to_string())
}

fn p256_keypair(secret: p256::SecretKey) -> KeypairData {
    EcdsaKeypair::NistP256 {
        public: secret.public_key().into(),
        private: secret.into(),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use keywarden_core::ipc::{Request, Response};

    const PASS: &str = "kw-test-pass";

    fn fixture(name: &str) -> String {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../keywarden-core/tests/fixtures/ssh");
        std::fs::read_to_string(dir.join(name)).unwrap()
    }

    #[test]
    fn imported_pkcs8_keys_become_openssh_and_others_stay() {
        use keywarden_core::{keeagent, model};
        let mut db = keepass::Database::new();
        let mut add = |title: &str, data: Vec<u8>| {
            let id = model::create_entry(
                &mut db,
                &model::EntryPatch {
                    kind: Some(model::EntryKind::SshKey),
                    set: vec![model::FieldSet::new("Title", title)],
                    ..Default::default()
                },
            )
            .unwrap();
            let mut e = db.entry_mut(model::parse_entry_id(&id).unwrap()).unwrap();
            e.add_attachment("id_key", keepass::db::Value::protected(data));
            e.add_attachment(
                model::KEEAGENT_SETTINGS,
                keepass::db::Value::unprotected(keeagent::generate("id_key", false)),
            );
            id
        };
        let pkcs8 = add("from 1password", fixture("pkcs8-ed25519.pem").into_bytes());
        let broken = add("garbage", b"not a key".to_vec());
        assert_eq!(fix_imported_keys(&mut db), ["from 1password"]);
        let key = |id: &str| {
            let e = db.entry(model::parse_entry_id(id).unwrap()).unwrap();
            e.attachment_by_name("id_key").unwrap().data.get().clone()
        };
        let converted = PrivateKey::from_openssh(key(&pkcs8)).unwrap();
        assert_eq!(
            public_part(&converted.public_key().to_openssh().unwrap()),
            public_part(&fixture("pkcs8-ed25519.pub"))
        );
        assert_eq!(key(&broken), b"not a key");
        // второй проход ничего не трогает: ключ уже OpenSSH
        assert!(fix_imported_keys(&mut db).is_empty());
    }

    /// Тип и base64 открытого ключа: так ключи сверяет ssh-keygen -l.
    fn public_part(line: &str) -> String {
        line.split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn converts_to_the_same_public_key() {
        for (file, pass) in [
            ("v3-ed25519-enc.ppk", PASS),
            ("v3-ed25519-plain.ppk", ""),
            ("v3-rsa-enc.ppk", PASS),
            ("v3-p256-enc.ppk", PASS),
            ("v2-rsa-enc.ppk", PASS),
            ("v2-ed25519-plain.ppk", ""),
            ("pkcs1-rsa.pem", ""),
            ("sec1-p256.pem", ""),
            ("sec1-p256-params.pem", ""),
            ("pkcs8-ed25519.pem", ""),
            ("pkcs8-rsa.pem", ""),
            ("pkcs8-p256.pem", "лишний"),
        ] {
            let openssh = convert(fixture(file).as_bytes(), pass)
                .unwrap_or_else(|e| panic!("{file}: {e}"))
                .unwrap_or_else(|| panic!("{file}: не распознан"));
            let (stem, _) = file.rsplit_once('.').unwrap();
            let want = fixture(&format!("{stem}.pub"));
            // открытый ключ уходит в заметку записи, в нём и комментарий PuTTY
            let got = crate::ssh_agent::check_key(openssh.as_bytes(), "").unwrap();
            assert_eq!(public_part(&got), public_part(&want), "{file}");
            let comment = want.split_whitespace().nth(2).unwrap_or_default();
            assert_eq!(
                got.split_whitespace().nth(2).unwrap_or_default(),
                comment,
                "{file}"
            );
        }
    }

    #[test]
    fn openssh_and_garbage_are_left_to_openssh() {
        let pem = crate::ssh_agent::generate("t", ssh_key::Algorithm::Ed25519).unwrap();
        assert!(convert(&pem, "").unwrap().is_none());
        assert!(convert(b"not a key", "").unwrap().is_none());
    }

    #[test]
    fn clear_errors() {
        let encrypted = tr!(
            "зашифрованный ключ PEM не поддерживается: переведите его в OpenSSH командой ssh-keygen -p -f <файл>"
        );
        for file in ["pkcs1-rsa-enc.pem", "pkcs8-enc.pem"] {
            assert_eq!(
                convert(fixture(file).as_bytes(), PASS).err().unwrap(),
                encrypted
            );
        }
        assert_eq!(
            convert(fixture("v3-p384-plain.ppk").as_bytes(), "")
                .err()
                .unwrap(),
            unsupported("ecdsa-sha2-nistp384")
        );
        assert_eq!(
            convert(fixture("sec1-p384.pem").as_bytes(), "")
                .err()
                .unwrap(),
            p256_only()
        );
        assert_eq!(
            convert(fixture("v3-rsa-enc.ppk").as_bytes(), "не тот")
                .err()
                .unwrap(),
            tr!("неверный пароль ключа")
        );
    }

    #[test]
    fn foreign_extension_is_dropped() {
        assert_eq!(file_name("work.ppk"), "work");
        assert_eq!(file_name("id_rsa.PEM"), "id_rsa");
        assert_eq!(file_name("server.key"), "server");
        assert_eq!(file_name("id_ed25519"), "id_ed25519");
        assert_eq!(file_name("id.pub.txt"), "id.pub.txt");
        assert_eq!(file_name(".pem"), ".pem");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn imported_putty_key_is_stored_as_openssh_without_passphrase() {
        let dir = tempfile::tempdir().unwrap();
        let d = crate::state::tests::unlocked(dir.path()).await;
        let import = |file: &str, data: &[u8], pass: &str| {
            d.handle(Request::SshImport {
                title: file.into(),
                key: data_encoding::BASE64.encode(data),
                file_name: file.into(),
                passphrase: Some(pass.into()),
                group: None,
                confirm: false,
                host: None,
            })
        };
        let entry = |id: String| {
            let d = d.clone();
            async move {
                match d.handle(Request::Get { id, reveal: true }).await {
                    Response::Entry { entry } => entry,
                    r => panic!("{r:?}"),
                }
            }
        };
        let password = |e: &keywarden_core::model::EntryDetail| {
            e.fields
                .iter()
                .find(|f| f.name == "Password")
                .and_then(|f| f.value.as_ref().map(|v| v.expose().to_string()))
                .unwrap_or_default()
        };
        let ppk = fixture("v3-ed25519-enc.ppk");
        let r = import("v3-ed25519-enc.ppk", ppk.as_bytes(), "не тот").await;
        assert!(matches!(r, Response::Error { .. }), "{r:?}");
        let Response::Created { id } = import("v3-ed25519-enc.ppk", ppk.as_bytes(), PASS).await
        else {
            panic!("запись не создана")
        };
        let e = entry(id.clone()).await;
        assert_eq!(password(&e), "", "{e:?}");
        assert!(e.attachments.iter().any(|a| a.name == "v3-ed25519-enc"));
        assert_eq!(
            public_part(&e.notes),
            public_part(&fixture("v3-ed25519-enc.pub"))
        );
        // ключ OpenSSH кладётся как есть: имя файла и пароль не трогаем
        let openssh = crate::ssh_agent::generate("t", ssh_key::Algorithm::Ed25519).unwrap();
        let Response::Created { id: kept } = import("id.key", &openssh, "kept").await else {
            panic!("запись не создана")
        };
        let kept = entry(kept).await;
        assert_eq!(password(&kept), "kept");
        assert!(kept.attachments.iter().any(|a| a.name == "id.key"));
        let Response::Attachment { data } = d
            .handle(Request::AttachmentGet {
                id,
                name: "v3-ed25519-enc".into(),
            })
            .await
        else {
            panic!("вложения нет")
        };
        let pem = data_encoding::BASE64.decode(data.as_bytes()).unwrap();
        let key = PrivateKey::from_openssh(&pem).unwrap();
        assert!(!key.is_encrypted());
        assert_eq!(key.comment(), "ppk3-ed25519");
    }
}
