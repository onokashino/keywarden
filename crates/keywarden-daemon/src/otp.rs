//! 2FA: предпросмотр в мастере, установка в запись, ссылка для QR (перенос на телефон),
//! распознавание QR-кода с картинки или из буфера обмена (скриншот области в niri кладёт
//! картинку в буфер), экспорт в бэкап 2FAS.

use crate::state::{Daemon, Reply, blocking, model_err};
use keepass::db::fields;
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::model::{self, EntryPatch, FieldSet, LEGACY_TOTP_SEED, LEGACY_TOTP_SETTINGS};
use keywarden_core::secret::Secret;
use keywarden_core::totp::{self, Totp};
use keywarden_core::{twofas, vault};
use std::path::PathBuf;

fn invalid(m: impl Into<String>) -> Response {
    Response::error(ErrorCode::Invalid, m)
}

/// Первый QR-код на картинке.
pub(crate) fn scan_qr(bytes: &[u8]) -> Result<String, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| tr!("картинка не прочитана: {e}", e = e))?
        .to_luma8();
    scan_luma(img)
}

fn scan_luma(img: image::GrayImage) -> Result<String, String> {
    let mut prepared = rqrr::PreparedImage::prepare(img);
    for grid in prepared.detect_grids() {
        if let Ok((_, content)) = grid.decode() {
            return Ok(content);
        }
    }
    Err(tr!("QR-код на картинке не найден").into())
}

/// Буфер обмена: картинка (скриншот) или текст (скопированный секрет либо ссылка).
fn from_clipboard() -> Result<String, String> {
    use crate::clipboard::Pasted;
    let text = match crate::clipboard::paste(true)? {
        Pasted::Encoded(bytes) => return scan_qr(&bytes),
        Pasted::Rgba {
            width,
            height,
            bytes,
        } => {
            let img = image::RgbaImage::from_raw(width, height, bytes)
                .ok_or(tr!("картинка в буфере повреждена"))?;
            return scan_luma(image::DynamicImage::ImageRgba8(img).to_luma8());
        }
        Pasted::Text(t) => t.trim().to_string(),
    };
    if text.is_empty() {
        return Err(tr!("в буфере обмена нет ни картинки, ни текста").into());
    }
    Ok(text)
}

/// Правка «убрать 2FA»: и новое поле, и старые поля KeePassXC.
fn without_otp() -> EntryPatch {
    EntryPatch {
        remove: vec![
            fields::OTP.into(),
            LEGACY_TOTP_SEED.into(),
            LEGACY_TOTP_SETTINGS.into(),
        ],
        ..Default::default()
    }
}

/// Папка записи (её id): новая запись создаётся рядом.
fn e_group(db: &keepass::Database, id: &str) -> Option<String> {
    let entry = model::parse_entry_id(id).ok()?;
    model::groups(db)
        .into_iter()
        .find(|g| {
            model::parse_group_id(&g.id)
                .ok()
                .and_then(|gid| db.group(gid))
                .is_some_and(|g| g.entries().any(|e| e.id() == entry))
        })
        .map(|g| g.id)
}

impl Daemon {
    pub(crate) fn otp_preview(
        &self,
        input: Secret,
        issuer: String,
        account: String,
    ) -> Reply<Response> {
        let (uri, code) = twofas::preview(input.expose(), &issuer, &account).map_err(invalid)?;
        Ok(Response::OtpPreview {
            uri: Secret::new(uri),
            code,
        })
    }

    pub(crate) async fn set_otp(&self, id: String, value: Secret) -> Reply<Response> {
        // ссылку с названием из мастера оставляем как есть, голый секрет превращаем в ссылку
        let (title, user) = self.read(|db| {
            let d = model::detail(db, &id, false).map_err(model_err)?;
            Ok((d.summary.title, d.summary.username))
        })?;
        let (issuer, account) = if value.expose().trim().starts_with("otpauth://") {
            (String::new(), String::new())
        } else {
            (title, user)
        };
        let uri = totp::normalize(value.expose(), &issuer, &account)
            .map_err(|e| invalid(e.to_string()))?;
        let patch = EntryPatch {
            set: vec![FieldSet {
                name: fields::OTP.into(),
                value: Secret::new(uri.to_string()),
                protected: Some(true),
            }],
            remove: vec![LEGACY_TOTP_SEED.into(), LEGACY_TOTP_SETTINGS.into()],
            ..Default::default()
        };
        self.mutate(move |db| model::update_entry(db, &id, &patch))
            .await?;
        Ok(Response::Ok)
    }

    /// Перенести 2FA из одной записи в другую (обе правки одной операцией).
    pub(crate) async fn otp_move(
        &self,
        from: String,
        to: String,
        delete_source: bool,
    ) -> Reply<Response> {
        if from == to {
            return Err(invalid(tr!("это одна и та же запись")));
        }
        self.mutate_r(move |db| {
            let (uri, source_is_bare) = {
                let entry = |id: &str| {
                    db.entry(model::parse_entry_id(id).map_err(model_err)?)
                        .ok_or_else(|| model_err(model::ModelError::EntryNotFound))
                };
                let (src, dst) = (entry(&from)?, entry(&to)?);
                // чужой код молча не затираем
                if Totp::from_entry(&dst).is_ok() {
                    return Err(invalid(tr!(
                        "у записи уже есть 2FA: сначала отделите или уберите её"
                    )));
                }
                let t = Totp::from_entry(&src)
                    .map_err(|e| Response::error(ErrorCode::NotFound, e.to_string()))?;
                let uri = t.to_uri(
                    dst.get(fields::TITLE).unwrap_or_default(),
                    dst.get(fields::USERNAME).unwrap_or_default(),
                );
                let bare = src.get(fields::PASSWORD).unwrap_or_default().is_empty();
                (uri.to_string(), bare)
            };
            let set = EntryPatch {
                set: vec![FieldSet {
                    name: fields::OTP.into(),
                    value: Secret::new(uri),
                    protected: Some(true),
                }],
                remove: vec![LEGACY_TOTP_SEED.into(), LEGACY_TOTP_SETTINGS.into()],
                ..Default::default()
            };
            model::update_entry(db, &to, &set).map_err(model_err)?;
            // запись с паролем остаётся: из неё убирается только код
            if delete_source && source_is_bare {
                model::delete_entry(db, &from).map_err(model_err)?;
            } else {
                model::update_entry(db, &from, &without_otp()).map_err(model_err)?;
            }
            Ok(())
        })
        .await?;
        Ok(Response::Ok)
    }

    /// Отделить 2FA в новую запись «Название (2FA)» в той же папке.
    pub(crate) async fn otp_detach(&self, id: String) -> Reply<Response> {
        let new = self
            .mutate_r(move |db| {
                let (uri, summary) = {
                    let e = db
                        .entry(model::parse_entry_id(&id).map_err(model_err)?)
                        .ok_or_else(|| model_err(model::ModelError::EntryNotFound))?;
                    let t = Totp::from_entry(&e)
                        .map_err(|e| Response::error(ErrorCode::NotFound, e.to_string()))?;
                    let s = model::summary(&e);
                    (t.to_uri(&s.title, &s.username).to_string(), s)
                };
                let group = e_group(db, &id);
                let patch = EntryPatch {
                    group,
                    set: vec![
                        FieldSet::new(fields::TITLE, format!("{} (2FA)", summary.title)),
                        FieldSet::new(fields::USERNAME, summary.username),
                        FieldSet::new(fields::URL, summary.url),
                        FieldSet {
                            name: fields::OTP.into(),
                            value: Secret::new(uri),
                            protected: Some(true),
                        },
                    ],
                    ..Default::default()
                };
                let new = model::create_entry(db, &patch).map_err(model_err)?;
                model::update_entry(db, &id, &without_otp()).map_err(model_err)?;
                Ok(new)
            })
            .await?;
        Ok(Response::Created { id: new })
    }

    pub(crate) fn otp_uri(&self, id: String) -> Reply<Response> {
        let uri = self.read(|db| {
            let e = db
                .entry(model::parse_entry_id(&id).map_err(model_err)?)
                .ok_or_else(|| model_err(model::ModelError::EntryNotFound))?;
            let t = Totp::from_entry(&e)
                .map_err(|e| Response::error(ErrorCode::NotFound, e.to_string()))?;
            Ok(t.to_uri(
                e.get(fields::TITLE).unwrap_or_default(),
                e.get(fields::USERNAME).unwrap_or_default(),
            ))
        })?;
        Ok(Response::OtpUri {
            uri: Secret::new(uri.to_string()),
        })
    }

    pub(crate) fn otp_qr(&self, id: String) -> Reply<Response> {
        let Response::OtpUri { uri } = self.otp_uri(id)? else {
            unreachable!("otp_uri отвечает только ссылкой");
        };
        let (size, cells) = keywarden_core::totp::qr_matrix(uri.expose()).ok_or_else(|| {
            Response::error(ErrorCode::Internal, tr!("ссылка не помещается в QR-код"))
        })?;
        let cells: String = cells
            .iter()
            .map(|dark| if *dark { '1' } else { '0' })
            .collect();
        Ok(Response::OtpQr {
            size,
            cells: Secret::new(cells),
        })
    }

    pub(crate) async fn otp_scan(&self, path: Option<String>) -> Reply<Response> {
        let text = blocking(move || -> Result<String, String> {
            match path {
                Some(p) => {
                    let bytes = std::fs::read(crate::config::expand(&PathBuf::from(p)))
                        .map_err(|e| e.to_string())?;
                    scan_qr(&bytes)
                }
                None => from_clipboard(),
            }
        })
        .await?;
        if text.starts_with("otpauth-migration://") {
            return Err(invalid(tr!(
                "это экспорт Google Authenticator (несколько кодов сразу), он пока не поддерживается: добавляйте коды по одному"
            )));
        }
        Ok(Response::OtpScanned {
            text: Secret::new(text),
        })
    }

    pub(crate) async fn export_twofas(&self, path: String) -> Reply<Response> {
        let json = self.read(|db| Ok(twofas::export(db)))?;
        let p = crate::config::expand(&PathBuf::from(path));
        blocking(move || vault::write_private(&p, json.as_bytes()).map_err(vault::VaultError::Io))
            .await?;
        Ok(Response::Ok)
    }
}

/// PNG с QR-кодом, нарисованным нашим же qr_matrix: для тестов распознавания.
#[cfg(test)]
pub(crate) fn test_qr_png(text: &str) -> Vec<u8> {
    let (w, cells) = totp::qr_matrix(text).unwrap();
    let scale = 8u32;
    let border = 4u32;
    let side = (w as u32 + border * 2) * scale;
    let img = image::GrayImage::from_fn(side, side, |x, y| {
        let (cx, cy) = (x / scale, y / scale);
        let dark = cx >= border
            && cy >= border
            && cx < border + w as u32
            && cy < border + w as u32
            && cells[((cy - border) as usize) * w + (cx - border) as usize];
        image::Luma([if dark { 0 } else { 255 }])
    });
    let mut png = vec![];
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    png
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_generated_qr() {
        // QR, нарисованный нашим же qr_matrix, распознаётся обратно
        let text = "otpauth://totp/GitHub:octo?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";
        assert_eq!(scan_qr(&test_qr_png(text)).unwrap(), text);
        assert!(scan_qr(b"not an image").is_err());
    }

    #[tokio::test]
    async fn two_factor_moves_between_entries_and_detaches() {
        use keywarden_core::ipc::Request;
        use keywarden_core::model::{EntryPatch, FieldSet};
        let dir = tempfile::tempdir().unwrap();
        let d = crate::state::tests::unlocked(dir.path()).await;
        let add = |set: Vec<FieldSet>| {
            let d = d.clone();
            async move {
                match d
                    .handle(Request::Add {
                        patch: EntryPatch {
                            set,
                            ..Default::default()
                        },
                    })
                    .await
                {
                    Response::Created { id } => id,
                    r => panic!("{r:?}"),
                }
            }
        };
        let account = add(vec![
            FieldSet::new("Title", "Hetzner"),
            FieldSet::new("UserName", "me@example.com"),
            FieldSet::new("Password", "pw"),
        ])
        .await;
        let set_code = |id: String, secret: &'static str| {
            let d = d.clone();
            async move {
                let r = d
                    .handle(Request::SetOtp {
                        id,
                        value: secret.into(),
                    })
                    .await;
                assert!(matches!(r, Response::Ok), "{r:?}");
            }
        };
        let code_only = add(vec![FieldSet::new("Title", "Hetzner")]).await;
        set_code(code_only.clone(), "JBSWY3DPEHPK3PXP").await;
        let has_code = |id: &str| d.handle(Request::Totp { id: id.to_string() });
        assert!(matches!(has_code(&account).await, Response::Error { .. }));

        // QR-код для окна: квадрат из 0 и 1 у записи с кодом, ошибка у записи без него
        match d
            .handle(Request::OtpQr {
                id: code_only.clone(),
            })
            .await
        {
            Response::OtpQr { size, cells } => {
                assert!(size >= 21);
                assert_eq!(cells.expose().len(), size * size);
                assert!(cells.expose().bytes().all(|c| c == b'0' || c == b'1'));
            }
            r => panic!("{r:?}"),
        }
        let none = d
            .handle(Request::OtpQr {
                id: account.clone(),
            })
            .await;
        assert!(matches!(none, Response::Error { .. }), "{none:?}");

        // код переезжает в запись с паролем; запись, где был только он, уходит
        let r = d
            .handle(Request::OtpMove {
                from: code_only.clone(),
                to: account.clone(),
                delete_source: true,
            })
            .await;
        assert!(matches!(r, Response::Ok), "{r:?}");
        assert!(matches!(has_code(&account).await, Response::Totp { .. }));
        // в корзину, а не насовсем: оттуда её можно вернуть
        let Response::Entry { entry } = d
            .handle(Request::Get {
                id: code_only.clone(),
                reveal: false,
            })
            .await
        else {
            panic!()
        };
        assert_eq!(entry.summary.group, "Recycle Bin");

        // у записи с кодом чужой код не затирается
        let other = add(vec![FieldSet::new("Title", "Другой")]).await;
        set_code(other.clone(), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").await;
        let r = d
            .handle(Request::OtpMove {
                from: other.clone(),
                to: account.clone(),
                delete_source: true,
            })
            .await;
        assert!(matches!(r, Response::Error { .. }), "{r:?}");
        assert!(matches!(has_code(&other).await, Response::Totp { .. }));

        // отделение: код уходит в новую запись, пароль остаётся на месте
        let Response::Created { id: split } = d
            .handle(Request::OtpDetach {
                id: account.clone(),
            })
            .await
        else {
            panic!()
        };
        assert!(matches!(has_code(&split).await, Response::Totp { .. }));
        assert!(matches!(has_code(&account).await, Response::Error { .. }));
        let Response::Entry { entry } = d
            .handle(Request::Get {
                id: split,
                reveal: false,
            })
            .await
        else {
            panic!()
        };
        assert_eq!(entry.summary.title, "Hetzner (2FA)");
        assert_eq!(entry.summary.username, "me@example.com");
        // запись с паролем после переноса кода из неё не удаляется
        let r = d
            .handle(Request::OtpMove {
                from: other,
                to: account.clone(),
                delete_source: true,
            })
            .await;
        assert!(matches!(r, Response::Ok), "{r:?}");
        assert!(matches!(
            d.handle(Request::Get {
                id: account,
                reveal: false
            })
            .await,
            Response::Entry { .. }
        ));
    }
}
