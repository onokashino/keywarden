//! Свой сертификат сервера WebDAV (NAS с самоподписанным сертификатом): доверие по отпечатку.
//! Человек сверяет отпечаток SHA-256 с тем, что показывает сервер, и дальше принимается
//! ровно этот сертификат. Сменился (продлили, подменили): связь обрывается, пока человек
//! не подтвердит новый.

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

/// Отпечаток сертификата: sha256 его DER, шестнадцатеричный, без разделителей.
pub fn fingerprint(cert: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(cert))
}

/// Отпечаток для глаз: пары через двоеточие, как его показывают браузеры и `openssl x509`.
pub fn pretty(fingerprint: &str) -> String {
    fingerprint
        .to_ascii_uppercase()
        .as_bytes()
        .chunks(2)
        .map(|pair| String::from_utf8_lossy(pair).into_owned())
        .collect::<Vec<_>>()
        .join(":")
}

/// Отпечаток из того, что вписал или подтвердил человек: с двоеточиями или без.
pub fn parse(text: &str) -> Option<String> {
    let hex: String = text
        .chars()
        .filter(|c| !matches!(c, ':' | ' '))
        .collect::<String>()
        .to_ascii_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Принимает сервер, если его сертификат ровно с этим отпечатком; иначе только запоминает,
/// что показали (`seen`), и рвёт связь до отправки логина.
#[derive(Debug)]
struct Pinned {
    want: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let got = fingerprint(end_entity.as_ref());
        *self.seen.lock().unwrap_or_else(|p| p.into_inner()) = Some(got.clone());
        if self.want.as_deref() == Some(got.as_str()) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                keywarden_core::tr!("сертификат сервера не тот, которому вы доверяли").into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn config(want: Option<String>, seen: Arc<Mutex<Option<String>>>) -> Arc<rustls::ClientConfig> {
    let provider = provider();
    let verifier = Arc::new(Pinned {
        want,
        seen,
        provider: provider.clone(),
    });
    Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("версии TLS по умолчанию есть у ring")
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth(),
    )
}

/// Настройки TLS, которые принимают только сертификат с этим отпечатком.
pub fn pinned(fingerprint: &str) -> Arc<rustls::ClientConfig> {
    config(Some(fingerprint.into()), Arc::default())
}

/// Какой сертификат показывает сервер: связь без логина рвётся сразу после рукопожатия.
pub fn probe(url: &str) -> Result<String, String> {
    let seen: Arc<Mutex<Option<String>>> = Arc::default();
    let agent = ureq::AgentBuilder::new()
        .tls_config(config(None, seen.clone()))
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(20))
        .redirects(0)
        .build();
    let _ = agent.head(url).call();
    let got = seen.lock().unwrap_or_else(|p| p.into_inner()).take();
    got.ok_or_else(|| keywarden_core::tr!("сервер не показал сертификат").into())
}

/// Ошибка ureq про сертификат, которому система не доверяет: тогда спрашиваем человека.
pub fn is_untrusted(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    e.contains("certificate") || e.contains("unknownissuer") || e.contains("сертификат")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_are_read_however_they_are_written() {
        let fp = fingerprint(b"cert");
        assert_eq!(fp.len(), 64);
        assert_eq!(parse(&pretty(&fp)).as_deref(), Some(fp.as_str()));
        assert_eq!(
            parse(&fp.to_ascii_uppercase()).as_deref(),
            Some(fp.as_str())
        );
        assert_eq!(parse("AB:CD"), None);
        assert_eq!(&pretty("abcdef")[..], "AB:CD:EF");
    }

    #[test]
    fn only_the_trusted_certificate_passes() {
        let cert = CertificateDer::from(b"server certificate".to_vec());
        let name = ServerName::try_from("nas.local").unwrap();
        let seen: Arc<Mutex<Option<String>>> = Arc::default();
        let trusting = Pinned {
            want: Some(fingerprint(cert.as_ref())),
            seen: seen.clone(),
            provider: provider(),
        };
        assert!(
            trusting
                .verify_server_cert(&cert, &[], &name, &[], UnixTime::now())
                .is_ok()
        );
        let other = CertificateDer::from(b"another certificate".to_vec());
        assert!(
            trusting
                .verify_server_cert(&other, &[], &name, &[], UnixTime::now())
                .is_err()
        );
        // показанный сертификат запомнен даже при отказе: его отпечаток видит человек
        assert_eq!(
            seen.lock().unwrap().as_deref(),
            Some(fingerprint(other.as_ref()).as_str())
        );
    }
}
