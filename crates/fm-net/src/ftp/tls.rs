//! FTPS 的憑證驗證、TLS 握手與票券計數。
//!
//! 憑證：沒釘住時用 Windows 憑證庫驗（`rustls-platform-verifier`）；驗不過就記下內容，讓上層問使用者。
//! 釘住之後只認那一張的 SHA-256。兩種情況簽章都照樣驗。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{ClientSessionMemoryCache, ClientSessionStore, Resumption};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, ProtocolVersion, SignatureScheme,
};
use sha2::{Digest, Sha256};
use suppaftp::tokio::{AsyncRustlsStream, AsyncTlsConnector};
use suppaftp::{FtpError, FtpResult};
use tokio::net::TcpStream;

/// 沒通過驗證的憑證。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejected {
    pub fingerprint: String,
    pub subject: String,
    pub issuer: String,
    pub not_before: i64,
    pub not_after: i64,
    pub reason: String,
    /// 已經撤銷：不給確認，直接停。
    pub revoked: bool,
}

/// `SHA256:AB:CD:…`，跟多數 NAS 管理頁面顯示的格式一樣。
pub fn fingerprint(der: &[u8]) -> String {
    let hex: Vec<String> = Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect();
    format!("SHA256:{}", hex.join(":"))
}

fn describe(der: &[u8], reason: String) -> Rejected {
    let mut out = Rejected {
        fingerprint: fingerprint(der),
        subject: fm_core::t!(net::cert_unreadable).into(),
        issuer: fm_core::t!(net::cert_unreadable).into(),
        not_before: 0,
        not_after: 0,
        reason,
        revoked: false,
    };
    if let Ok((_, cert)) = x509_parser::parse_x509_certificate(der) {
        // 名稱來自對方，控制字元不照印
        let clean = |s: String| s.chars().filter(|c| !c.is_control()).take(300).collect();
        out.subject = clean(cert.subject().to_string());
        out.issuer = clean(cert.issuer().to_string());
        out.not_before = cert.validity().not_before.timestamp();
        out.not_after = cert.validity().not_after.timestamp();
    }
    out
}

fn reason(error: &rustls::Error) -> String {
    match error {
        rustls::Error::InvalidCertificate(e) => match e {
            CertificateError::UnknownIssuer => fm_core::t!(net::why_unknown_issuer).into(),
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                fm_core::t!(net::why_expired).into()
            }
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                fm_core::t!(net::why_not_yet).into()
            }
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                fm_core::t!(net::why_name).into()
            }
            CertificateError::Revoked => fm_core::t!(net::why_revoked).into(),
            other => fm_core::t!(net::why_other_debug(&other)),
        },
        other => fm_core::t!(net::why_other(&other)),
    }
}

/// Windows 只回第一個原因；到期日、名稱、自簽另外自己看，全部列出來。
fn reasons(
    error: &rustls::Error,
    der: &CertificateDer<'_>,
    server_name: &ServerName<'_>,
    now: UnixTime,
) -> String {
    let mut all = vec![reason(error)];
    let mut add = |why: &str| {
        if !all.iter().any(|w| w.contains(why)) {
            all.push(why.into());
        }
    };
    if let Ok((_, cert)) = x509_parser::parse_x509_certificate(der) {
        let now = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
        if now > cert.validity().not_after.timestamp() {
            add(fm_core::t!(net::why_expired));
        }
        if now < cert.validity().not_before.timestamp() {
            add(fm_core::t!(net::why_not_yet));
        }
        if cert.issuer().as_raw() == cert.subject().as_raw() {
            add(fm_core::t!(net::why_self_signed));
        }
    }
    if rustls::server::ParsedCertificate::try_from(der)
        .and_then(|c| rustls::client::verify_server_name(&c, server_name))
        .is_err_and(|e| matches!(e, rustls::Error::InvalidCertificate(_)))
    {
        add(fm_core::t!(net::why_name));
    }
    all.join(fm_core::t!(net::why_gap))
}

pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

#[derive(Debug)]
pub enum Trust {
    /// 只認這個指紋。
    Pinned(String),
    /// Windows 憑證庫。
    System(Arc<dyn ServerCertVerifier>),
}

pub fn system_trust() -> Result<Trust, String> {
    rustls_platform_verifier::Verifier::new(provider())
        .map(|v| Trust::System(Arc::new(v)))
        .map_err(|e| fm_core::t!(net::cert_store_failed(&e)))
}

#[derive(Debug)]
pub struct Verifier {
    trust: Trust,
    provider: Arc<CryptoProvider>,
    rejected: Mutex<Option<Rejected>>,
}

impl Verifier {
    pub fn new(trust: Trust) -> Arc<Self> {
        Arc::new(Self {
            trust,
            provider: provider(),
            rejected: Mutex::new(None),
        })
    }

    /// 最近一次握手因為憑證被擋下來的內容。
    pub fn rejected(&self) -> Option<Rejected> {
        self.rejected.lock().ok().and_then(|r| r.clone())
    }

    fn refuse(&self, der: &[u8], why: String, revoked: bool) -> rustls::Error {
        if let Ok(mut slot) = self.rejected.lock() {
            *slot = Some(Rejected {
                revoked,
                ..describe(der, why.clone())
            });
        }
        rustls::Error::General(why)
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match &self.trust {
            Trust::Pinned(pin) => {
                if *pin == fingerprint(end_entity) {
                    Ok(ServerCertVerified::assertion())
                } else {
                    Err(self.refuse(
                        end_entity,
                        fm_core::t!(net::why_not_confirmed).into(),
                        false,
                    ))
                }
            }
            Trust::System(system) => system
                .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
                .map_err(|e| {
                    let revoked = matches!(
                        e,
                        rustls::Error::InvalidCertificate(CertificateError::Revoked)
                    );
                    let why = reasons(&e, end_entity, server_name, now);
                    self.refuse(end_entity, why, revoked)
                }),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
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
        rustls::crypto::verify_tls13_signature(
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

/// rustls 的工作階段快取，多數一件事：收到幾張 TLS 1.3 票券。
#[derive(Debug)]
struct Store {
    inner: ClientSessionMemoryCache,
    tickets: AtomicUsize,
}

impl ClientSessionStore for Store {
    fn set_kx_hint(&self, name: ServerName<'static>, group: rustls::NamedGroup) {
        self.inner.set_kx_hint(name, group)
    }
    fn kx_hint(&self, name: &ServerName<'_>) -> Option<rustls::NamedGroup> {
        self.inner.kx_hint(name)
    }
    fn set_tls12_session(
        &self,
        name: ServerName<'static>,
        value: rustls::client::Tls12ClientSessionValue,
    ) {
        self.inner.set_tls12_session(name, value)
    }
    fn tls12_session(
        &self,
        name: &ServerName<'_>,
    ) -> Option<rustls::client::Tls12ClientSessionValue> {
        self.inner.tls12_session(name)
    }
    fn remove_tls12_session(&self, name: &ServerName<'static>) {
        self.inner.remove_tls12_session(name)
    }
    fn insert_tls13_ticket(
        &self,
        name: ServerName<'static>,
        value: rustls::client::Tls13ClientSessionValue,
    ) {
        self.tickets.fetch_add(1, Ordering::SeqCst);
        self.inner.insert_tls13_ticket(name, value)
    }
    fn take_tls13_ticket(
        &self,
        name: &ServerName<'static>,
    ) -> Option<rustls::client::Tls13ClientSessionValue> {
        self.inner.take_tls13_ticket(name)
    }
}

/// 一條控制連線自己的 `ClientConfig`（含工作階段快取），它的資料連線沿用。**不可以共用。**
#[derive(Clone)]
pub struct Connector {
    config: Arc<ClientConfig>,
    store: Arc<Store>,
    version: Arc<Mutex<Option<ProtocolVersion>>>,
    verifier: Arc<Verifier>,
}

impl std::fmt::Debug for Connector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Connector")
    }
}

impl Connector {
    /// `only12` 只用 TLS 1.2；否則 1.3 與 1.2 都可以。
    pub fn new(verifier: Arc<Verifier>, only12: bool) -> Result<Self, String> {
        let versions: &[&rustls::SupportedProtocolVersion] = if only12 {
            &[&rustls::version::TLS12]
        } else {
            &[&rustls::version::TLS13, &rustls::version::TLS12]
        };
        let mut config = ClientConfig::builder_with_provider(provider())
            .with_protocol_versions(versions)
            .map_err(|e| fm_core::t!(net::tls_setup_failed(&e)))?
            .dangerous()
            .with_custom_certificate_verifier(verifier.clone())
            .with_no_client_auth();
        let store = Arc::new(Store {
            inner: ClientSessionMemoryCache::new(64),
            tickets: AtomicUsize::new(0),
        });
        config.resumption = Resumption::store(store.clone());
        Ok(Self {
            config: Arc::new(config),
            store,
            version: Arc::default(),
            verifier,
        })
    }

    /// 這個連接器上有沒有握手因為憑證被擋下來過。
    pub fn rejected(&self) -> bool {
        self.verifier.rejected().is_some()
    }

    /// 只做握手。
    pub async fn handshake(&self, host: &str, stream: TcpStream) -> std::io::Result<()> {
        let name = ServerName::try_from(host.to_owned()).map_err(std::io::Error::other)?;
        tokio_rustls::TlsConnector::from(self.config.clone())
            .connect(name, stream)
            .await
            .map(drop)
    }

    pub fn tickets(&self) -> usize {
        self.store.tickets.load(Ordering::SeqCst)
    }

    /// 控制連線實際談成的是不是 TLS 1.3。
    pub fn is_tls13(&self) -> bool {
        self.version
            .lock()
            .is_ok_and(|v| *v == Some(ProtocolVersion::TLSv1_3))
    }
}

#[async_trait]
impl AsyncTlsConnector for Connector {
    type Stream = AsyncRustlsStream;

    async fn connect(&self, domain: &str, stream: TcpStream) -> FtpResult<Self::Stream> {
        let name = ServerName::try_from(domain.to_owned())
            .map_err(|e| FtpError::SecureError(e.to_string()))?;
        let stream = tokio_rustls::TlsConnector::from(self.config.clone())
            .connect(name, stream)
            .await
            .map_err(|e| FtpError::SecureError(e.to_string()))?;
        if let Ok(mut version) = self.version.lock() {
            *version = version.or(stream.get_ref().1.protocol_version());
        }
        Ok(AsyncRustlsStream::from(stream))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 測試用的驗證根與憑證（只有公開部分），見 `tests/fixtures/README.txt`。
    const ROOT: &[u8] = include_bytes!("../../tests/fixtures/root.der");
    const GOOD: &[u8] = include_bytes!("../../tests/fixtures/good.der");
    const EXPIRED: &[u8] = include_bytes!("../../tests/fixtures/expired.der");

    fn check(verifier: &Verifier, der: &[u8], host: &str) -> Result<(), rustls::Error> {
        verifier
            .verify_server_cert(
                &CertificateDer::from(der.to_vec()),
                &[],
                &ServerName::try_from(host.to_owned()).unwrap(),
                &[],
                UnixTime::now(),
            )
            .map(|_| ())
    }

    /// Windows 憑證庫加上這次測試自己的根（只在記憶體裡，不寫進 Windows）。
    fn with_test_root() -> Arc<Verifier> {
        let system = rustls_platform_verifier::Verifier::new_with_extra_roots(
            [CertificateDer::from(ROOT.to_vec())],
            provider(),
        )
        .unwrap();
        Verifier::new(Trust::System(Arc::new(system)))
    }

    #[test]
    fn windows_verification_passes_and_fails() {
        let verifier = with_test_root();
        check(&verifier, GOOD, "localhost").unwrap();
        check(&verifier, GOOD, "127.0.0.1").unwrap();
        assert_eq!(verifier.rejected(), None);

        assert!(check(&verifier, GOOD, "other.example").is_err());
        assert_eq!(
            verifier.rejected().unwrap().reason,
            "憑證上的名稱跟主機不符"
        );

        assert!(check(&verifier, EXPIRED, "localhost").is_err());
        assert_eq!(verifier.rejected().unwrap().reason, "憑證已過期");
    }

    #[test]
    fn without_the_root_windows_rejects_and_the_details_are_reported() {
        let verifier = Verifier::new(system_trust().unwrap());
        assert!(check(&verifier, GOOD, "localhost").is_err());
        let seen = verifier.rejected().unwrap();
        assert_eq!(seen.fingerprint, fingerprint(GOOD));
        assert!(
            seen.subject.contains("fmlab test server"),
            "{}",
            seen.subject
        );
        assert!(seen.issuer.contains("fmlab test root"), "{}", seen.issuer);
        assert!(seen.not_before > 0 && seen.not_after > seen.not_before);
        assert_eq!(seen.reason, "發行者不受 Windows 信任（例如 NAS 自簽憑證）");
    }

    #[test]
    fn a_pin_accepts_exactly_that_certificate() {
        let verifier = Verifier::new(Trust::Pinned(fingerprint(GOOD)));
        check(&verifier, GOOD, "anything.example").unwrap();
        assert!(check(&verifier, EXPIRED, "localhost").is_err());
        assert_eq!(
            verifier.rejected().unwrap().fingerprint,
            fingerprint(EXPIRED)
        );
    }

    #[test]
    fn fingerprint_format() {
        let text = fingerprint(b"");
        assert!(text.starts_with("SHA256:E3:B0:C4:42:"));
        assert_eq!(text.len(), "SHA256:".len() + 32 * 3 - 1);
    }
}
