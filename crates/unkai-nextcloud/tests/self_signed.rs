//! Connecting to a server with a self-signed certificate. The UI offers to
//! trust it only if the error names the certificate (`certTrust.ts`).
//!
//! CalDAV and CardDAV are tested here too, to need only one TLS server.

use std::sync::Arc;

use rcgen::{CertifiedKey, generate_simple_self_signed};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::{self, pki_types::PrivatePkcs8KeyDer};
use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;
use unkai_core::tls;
use unkai_dav::DavService;
use unkai_dav::discovery::resolve_home;
use unkai_nextcloud::start_login;

/// A server that hangs up after the TLS handshake, and its certificate.
async fn serve() -> (String, TrustedCert) {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(["127.0.0.1".to_string()]).unwrap();
    let key = PrivatePkcs8KeyDer::from(signing_key.serialize_der());
    let config = rustls::ServerConfig::builder_with_provider(tls::provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], key.into())
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let _ = acceptor.accept(tcp).await;
        }
    });
    let der = cert.der().to_vec();
    let trusted = TrustedCert {
        sha256: tls::fingerprint_sha256(&der),
        der,
        host: "127.0.0.1".into(),
        added_at: 0,
    };
    (url, trusted)
}

/// `connect` fails either way, but only blames an unknown certificate.
async fn blames_the_certificate<T: std::fmt::Debug>(
    connect: impl AsyncFn(&str, &[TrustedCert]) -> Result<T, UnkaiError>,
) {
    let (url, cert) = serve().await;
    let unknown = connect(&url, &[]).await.unwrap_err().to_string();
    assert!(unknown.contains("invalid peer certificate"), "{unknown}");
    let trusted = connect(&url, &[cert]).await.unwrap_err().to_string();
    assert!(!trusted.contains("certificate"), "{trusted}");
}

#[tokio::test]
async fn nextcloud_login_names_the_certificate() {
    blames_the_certificate(start_login).await;
}

#[tokio::test]
async fn dav_discovery_names_the_certificate() {
    for service in [DavService::CalDav, DavService::CardDav] {
        blames_the_certificate(async |url: &str, trusted: &[TrustedCert]| {
            resolve_home(service, url, "jane", "secret", trusted).await
        })
        .await;
    }
}
