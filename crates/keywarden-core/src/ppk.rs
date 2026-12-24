//! Ключи PuTTY (.ppk) версий 2 и 3: разбор, расшифровка AES-256-CBC и проверка Private-MAC.
//! Блоки ключа отдаются в формате SSH как есть, ключ из них собирает вызывающий.

use crate::tr;
use hmac::{Hmac, KeyInit, Mac};
use sha1::{Digest, Sha1};
use std::str::Lines;
use zeroize::Zeroizing;

/// Ключ из файла PuTTY: блоки открытой и закрытой части в формате SSH.
pub struct Ppk {
    pub algorithm: String,
    pub comment: String,
    pub public: Vec<u8>,
    /// Уже расшифрована; в конце может быть выравнивание до блока AES.
    pub private: Zeroizing<Vec<u8>>,
}

/// Файл похож на ключ PuTTY.
pub fn is_ppk(data: &[u8]) -> bool {
    data.starts_with(b"PuTTY-User-Key-File-")
}

fn bad() -> String {
    tr!("файл ключа PuTTY повреждён").into()
}

/// Следующая строка вида «Имя: значение»: PuTTY пишет и читает поля строго по порядку.
fn field<'a>(lines: &mut Lines<'a>, name: &str) -> Result<&'a str, String> {
    lines
        .next()
        .and_then(|l| l.strip_prefix(name)?.strip_prefix(": "))
        .ok_or_else(bad)
}

/// Число строк из поля `name` и сами строки base64 за ним.
fn blob(lines: &mut Lines<'_>, name: &str) -> Result<Vec<u8>, String> {
    let count: usize = field(lines, name)?.parse().map_err(|_| bad())?;
    let mut text = String::new();
    for _ in 0..count {
        text.push_str(lines.next().ok_or_else(bad)?.trim());
    }
    data_encoding::BASE64
        .decode(text.as_bytes())
        .map_err(|_| bad())
}

fn number(lines: &mut Lines<'_>, name: &str) -> Result<u32, String> {
    field(lines, name)?.parse().map_err(|_| bad())
}

fn put(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&(s.len() as u32).to_be_bytes());
    out.extend_from_slice(s);
}

fn mac_ok<M: Mac + KeyInit>(key: &[u8], data: &[u8], want: &[u8]) -> bool {
    let mut m = <M as KeyInit>::new_from_slice(key).expect("любой ключ");
    m.update(data);
    m.verify_slice(want).is_ok()
}

/// Разбирает файл PuTTY и, если он зашифрован, расшифровывает закрытую часть паролем.
pub fn parse(data: &[u8], passphrase: &str) -> Result<Ppk, String> {
    let text = std::str::from_utf8(data).map_err(|_| bad())?;
    let mut lines = text.lines();
    let (version, algorithm) = lines
        .next()
        .and_then(|l| l.strip_prefix("PuTTY-User-Key-File-")?.split_once(": "))
        .ok_or_else(bad)?;
    if version != "2" && version != "3" {
        return Err(tr!(
            "ключи PuTTY версии {version} не поддерживаются",
            version = version
        ));
    }
    let encryption = field(&mut lines, "Encryption")?;
    let encrypted = match encryption {
        "none" => false,
        "aes256-cbc" => true,
        _ => return Err(bad()),
    };
    if encrypted && passphrase.is_empty() {
        return Err(tr!("ключ зашифрован: нужен его пароль").into());
    }
    // у незашифрованного ключа MAC считается с пустым паролем, что бы ни ввели
    let passphrase = if encrypted { passphrase } else { "" };
    let comment = field(&mut lines, "Comment")?;
    let public = blob(&mut lines, "Public-Lines")?;

    // ключ AES (32), IV (16) и ключ MAC подряд
    let keys: Zeroizing<Vec<u8>> = if version == "3" {
        if encrypted {
            let variant = match field(&mut lines, "Key-Derivation")? {
                "Argon2id" => argon2::Variant::Argon2id,
                "Argon2i" => argon2::Variant::Argon2i,
                "Argon2d" => argon2::Variant::Argon2d,
                _ => return Err(bad()),
            };
            let memory = number(&mut lines, "Argon2-Memory")?;
            let passes = number(&mut lines, "Argon2-Passes")?;
            let lanes = number(&mut lines, "Argon2-Parallelism")?;
            let salt = data_encoding::HEXLOWER_PERMISSIVE
                .decode(field(&mut lines, "Argon2-Salt")?.as_bytes())
                .map_err(|_| bad())?;
            // чужой файл не должен занять гигабайты памяти и минуты работы службы
            if memory > 1 << 20 || passes > 1000 || lanes > 64 {
                return Err(bad());
            }
            let config = argon2::Config {
                variant,
                version: argon2::Version::Version13,
                mem_cost: memory,
                time_cost: passes,
                lanes,
                thread_mode: argon2::ThreadMode::Sequential,
                hash_length: 32 + 16 + 32,
                ad: &[],
                secret: &[],
            };
            Zeroizing::new(
                argon2::hash_raw(passphrase.as_bytes(), &salt, &config).map_err(|_| bad())?,
            )
        } else {
            Zeroizing::new(vec![0; 48])
        }
    } else {
        let sha1 = |parts: &[&[u8]]| {
            let mut h = Sha1::new();
            for p in parts {
                h.update(p);
            }
            h.finalize()
        };
        let pw = passphrase.as_bytes();
        let mut keys = Zeroizing::new(Vec::with_capacity(68));
        keys.extend_from_slice(&sha1(&[&0u32.to_be_bytes(), pw]));
        keys.extend_from_slice(&sha1(&[&1u32.to_be_bytes(), pw])[..12]);
        // IV во второй версии всегда нулевой
        keys.extend_from_slice(&[0; 16]);
        keys.extend_from_slice(&sha1(&[b"putty-private-key-file-mac-key", pw]));
        keys
    };
    let (cipher_key, rest) = keys.split_at(32);
    let (iv, mac_key) = rest.split_at(16);

    let private = blob(&mut lines, "Private-Lines")?;
    let want = data_encoding::HEXLOWER_PERMISSIVE
        .decode(field(&mut lines, "Private-MAC")?.as_bytes())
        .map_err(|_| bad())?;
    let private = Zeroizing::new(if encrypted {
        use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::NoPadding};
        cbc::Decryptor::<aes::Aes256>::new_from_slices(cipher_key, iv)
            .map_err(|_| bad())?
            .decrypt_padded_vec_mut::<NoPadding>(&private)
            .map_err(|_| bad())?
    } else {
        private
    });

    let mut signed = Zeroizing::new(Vec::new());
    put(&mut signed, algorithm.as_bytes());
    put(&mut signed, encryption.as_bytes());
    put(&mut signed, comment.as_bytes());
    put(&mut signed, &public);
    put(&mut signed, &private);
    let ok = if version == "3" {
        mac_ok::<Hmac<sha2::Sha256>>(mac_key, &signed, &want)
    } else {
        mac_ok::<Hmac<Sha1>>(mac_key, &signed, &want)
    };
    if !ok {
        return Err(if encrypted {
            tr!("неверный пароль ключа").into()
        } else {
            bad()
        });
    }
    Ok(Ppk {
        algorithm: algorithm.into(),
        comment: comment.into(),
        public,
        private,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASS: &str = "kw-test-pass";

    fn fixture(name: &str) -> String {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ssh");
        std::fs::read_to_string(dir.join(name)).unwrap()
    }

    /// Открытый ключ из `.pub`, выгруженного puttygen: (блок, комментарий).
    fn expected(name: &str) -> (Vec<u8>, String) {
        let line = fixture(name);
        let mut parts = line.split_whitespace();
        let _ = parts.next();
        let blob = data_encoding::BASE64
            .decode(parts.next().unwrap().as_bytes())
            .unwrap();
        (blob, parts.next().unwrap_or_default().to_string())
    }

    #[test]
    fn reads_every_version_and_kdf() {
        for (file, algorithm, pass) in [
            ("v3-ed25519-enc", "ssh-ed25519", PASS),
            ("v3-ed25519-plain", "ssh-ed25519", ""),
            ("v3-rsa-enc", "ssh-rsa", PASS),
            ("v3-p256-enc", "ecdsa-sha2-nistp256", PASS),
            ("v3-p384-plain", "ecdsa-sha2-nistp384", ""),
            ("v2-rsa-enc", "ssh-rsa", PASS),
            ("v2-ed25519-plain", "ssh-ed25519", ""),
        ] {
            let key = parse(fixture(&format!("{file}.ppk")).as_bytes(), pass)
                .unwrap_or_else(|e| panic!("{file}: {e}"));
            let (public, comment) = expected(&format!("{file}.pub"));
            assert_eq!(key.algorithm, algorithm, "{file}");
            assert_eq!(key.public, public, "{file}");
            assert_eq!(key.comment, comment, "{file}");
        }
    }

    #[test]
    fn passphrase_of_plain_key_is_ignored() {
        assert!(parse(fixture("v2-ed25519-plain.ppk").as_bytes(), "лишний").is_ok());
        assert!(parse(fixture("v3-ed25519-plain.ppk").as_bytes(), "лишний").is_ok());
    }

    #[test]
    fn wrong_or_missing_passphrase() {
        for file in ["v3-ed25519-enc.ppk", "v2-rsa-enc.ppk"] {
            let text = fixture(file);
            let wrong = parse(text.as_bytes(), "не тот").err().unwrap();
            assert_eq!(wrong, tr!("неверный пароль ключа"), "{file}");
            let missing = parse(text.as_bytes(), "").err().unwrap();
            assert_eq!(missing, tr!("ключ зашифрован: нужен его пароль"), "{file}");
        }
    }

    #[test]
    fn tampered_file_is_rejected() {
        let text = fixture("v3-ed25519-plain.ppk");
        // другой комментарий входит в MAC
        let comment = text.replace("Comment: ppk3-ed25519-plain", "Comment: подмена");
        assert_eq!(parse(comment.as_bytes(), "").err().unwrap(), bad());
        let text = fixture("v2-ed25519-plain.ppk");
        let mac = text.lines().last().unwrap();
        let last = if mac.ends_with('0') { "1" } else { "0" };
        let tampered = text.replace(mac, &format!("{}{last}", &mac[..mac.len() - 1]));
        assert_eq!(parse(tampered.as_bytes(), "").err().unwrap(), bad());
        // в зашифрованном файле подмену не отличить от неверного пароля
        let text = fixture("v3-ed25519-enc.ppk");
        let tampered = text.replace("Argon2-Passes: 2", "Argon2-Passes: 3");
        assert_eq!(
            parse(tampered.as_bytes(), PASS).err().unwrap(),
            tr!("неверный пароль ключа")
        );
    }

    #[test]
    fn unsupported_version_and_garbage() {
        let v1 = fixture("v2-ed25519-plain.ppk").replace("File-2", "File-1");
        assert_eq!(
            parse(v1.as_bytes(), "").err().unwrap(),
            tr!(
                "ключи PuTTY версии {version} не поддерживаются",
                version = "1"
            )
        );
        assert!(parse(b"PuTTY-User-Key-File-3: ssh-ed25519\n", "").is_err());
        assert!(!is_ppk(b"-----BEGIN OPENSSH PRIVATE KEY-----"));
        // в Windows файлы PuTTY часто с CRLF; git в Windows сам мог отдать файл с CRLF
        let crlf = fixture("v3-ed25519-plain.ppk")
            .replace("\r\n", "\n")
            .replace('\n', "\r\n");
        assert!(parse(crlf.as_bytes(), "").is_ok());
    }
}
