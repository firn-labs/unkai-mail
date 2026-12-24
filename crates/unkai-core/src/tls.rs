//! Which servers the app trusts, in one place for every protocol.
//!
//! A server is trusted if its certificate is valid for its name and
//! issued by a public CA, or if the user trusted it for the account.
//! What the user trusted counts in two ways:
//!
//! - The server presents exactly that certificate.  Only its owner has
//!   the key, so nothing else needs to match, not even the name.
//! - The certificate is *signed* by one the user trusted, such as the
//!   CA of a company.  Then name and dates have to be right as well.
//!
//! That the server merely sends a trusted certificate along proves
//! nothing: certificates are public, so anyone can do that.
//!
//! [`build_client_config`] is for clients that take a rustls config
//! (IMAP, HTTP), [`verify_server_chain`] for a library that doesn't
//! (SMTP).  Both use the same verifier.

use std::sync::{Arc, LazyLock};

use rustls::ClientConfig;
use rustls::RootCertStore;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256};
use tracing::warn;

use crate::error::UnkaiError;
use crate::models::TrustedCert;

/// The crypto provider every config in this module is built with.
///
/// The workspace compiles rustls with only the `ring` backend, so we
/// name it explicitly instead of relying on a process-wide default
/// (rustls deprecated the implicit `builder()` constructors for exactly
/// that reason: with two backends linked, the implicit choice panics).
///
/// rustls 0.23.48 also deprecated the `ring` provider because it has no
/// post-quantum key exchange. That is a real but separate decision:
/// switching to `aws-lc-rs` adds CMake/NASM to every platform's build,
/// so it is tracked on its own rather than slipped into a lockfile
/// sweep. The `allow` is scoped to this one call.
#[allow(deprecated)]
pub fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// `ClientConfig` builder on [`provider`] with rustls's safe default
/// protocol versions (TLS 1.2 + 1.3) — what `config_builder()`
/// used to give us implicitly.
fn config_builder() -> rustls::ConfigBuilder<ClientConfig, rustls::WantsVerifier> {
    ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("ring provider supports the default TLS versions")
}

/// The config for connections to servers this account may use.
///
/// Without trusted certificates everyone gets the same config, which
/// also lets rustls resume TLS sessions across connections.
pub fn build_client_config(trusted: &[TrustedCert]) -> Arc<ClientConfig> {
    static PUBLIC_CAS_ONLY: LazyLock<Arc<ClientConfig>> = LazyLock::new(|| client_config(&[]));
    if trusted.is_empty() {
        return PUBLIC_CAS_ONLY.clone();
    }
    client_config(trusted)
}

fn client_config(trusted: &[TrustedCert]) -> Arc<ClientConfig> {
    Arc::new(
        config_builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AccountVerifier::new(trusted)))
            .with_no_client_auth(),
    )
}

/// Check the certificates a server presented, leaf first.
///
/// For libraries that don't accept a verifier.  The caller must have
/// completed the handshake with signature checks, and must not send
/// anything secret before this returned `Ok`.
pub fn verify_server_chain(
    host: &str,
    chain: &[Vec<u8>],
    trusted: &[TrustedCert],
) -> Result<(), UnkaiError> {
    let name = ServerName::try_from(host)
        .map_err(|e| UnkaiError::Protocol(format!("invalid server name '{host}': {e}")))?;
    let certs: Vec<CertificateDer<'_>> = chain
        .iter()
        .map(|der| CertificateDer::from(der.as_slice()))
        .collect();
    let (leaf, intermediates) = certs
        .split_first()
        .ok_or_else(|| UnkaiError::Protocol(format!("server '{host}' returned no certificate")))?;
    AccountVerifier::new(trusted)
        .verify_server_cert(leaf, intermediates, &name, &[], UnixTime::now())
        .map(|_| ())
        .map_err(|e| UnkaiError::Network(format!("TLS certificate of {host} rejected: {e}")))
}

/// Public CAs plus what the user trusted for the account.  See the
/// module documentation for the rules.
#[derive(Debug)]
struct AccountVerifier {
    /// Checks issuer, name, dates and handshake signatures.
    webpki: Arc<WebPkiServerVerifier>,
    trusted: Vec<CertificateDer<'static>>,
}

impl AccountVerifier {
    fn new(trusted: &[TrustedCert]) -> Self {
        let trusted: Vec<_> = trusted
            .iter()
            .map(|cert| CertificateDer::from(cert.der.clone()))
            .collect();
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // Certificates that can't be an issuer are skipped here.
        roots.add_parsable_certificates(trusted.iter().cloned());
        let webpki = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider())
            .build()
            .expect("the public CAs are never empty");
        Self { webpki, trusted }
    }
}

impl ServerCertVerifier for AccountVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // Only the leaf: it is the one whose key the handshake proves.
        if self.trusted.iter().any(|cert| cert == end_entity) {
            return Ok(ServerCertVerified::assertion());
        }
        self.webpki
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
            .inspect_err(|e| {
                warn!(
                    "TLS certificate of {server_name:?} rejected: {e}, fingerprint {}",
                    fingerprint_sha256(end_entity)
                );
            })
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.webpki.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.webpki.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.webpki.supported_verify_schemes()
    }
}

/// SHA-256 of the DER bytes, formatted as `aa:bb:cc:…` lowercase
/// hex. Stable representation for the trust prompt and the
/// per-account "trusted certs" list in settings.
pub fn fingerprint_sha256(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    let hex = hex::encode(digest);
    let mut out = String::with_capacity(hex.len() + hex.len() / 2);
    for (i, c) in hex.chars().enumerate() {
        if i > 0 && i % 2 == 0 {
            out.push(':');
        }
        out.push(c);
    }
    out
}

/// "Trust everything" rustls verifier. Used **only** by the
/// probing connect path that captures a server's leaf cert so the
/// user can decide whether to trust it. Never returned from a
/// production code path that handles real mail.
#[derive(Debug)]
pub struct NoVerifier;

impl ServerCertVerifier for NoVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::RSA_PKCS1_SHA384,
            SignatureScheme::RSA_PKCS1_SHA512,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::ECDSA_NISTP521_SHA512,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
            SignatureScheme::RSA_PSS_SHA512,
            SignatureScheme::ED25519,
        ]
    }
}

/// Build a "no-verify" rustls config. Same warning as `NoVerifier`
/// — only the cert-probe path should ever get one.
pub fn no_verify_config() -> Arc<ClientConfig> {
    Arc::new(
        config_builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoVerifier))
            .with_no_client_auth(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};

    const HOST: &str = "mail.example.com";

    fn ca() -> CertifiedIssuer<'static, KeyPair> {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap()
    }

    fn issued_by(ca: &CertifiedIssuer<'static, KeyPair>, host: &str) -> Vec<u8> {
        let params = CertificateParams::new([host.to_string()]).unwrap();
        let key = KeyPair::generate().unwrap();
        params.signed_by(&key, ca).unwrap().der().to_vec()
    }

    fn self_signed(host: &str) -> Vec<u8> {
        let cert = rcgen::generate_simple_self_signed([host.to_string()]).unwrap();
        cert.cert.der().to_vec()
    }

    fn accepts(chain: &[&[u8]], trusted: &[&[u8]]) -> bool {
        let chain: Vec<_> = chain.iter().map(|der| der.to_vec()).collect();
        let trusted: Vec<_> = trusted
            .iter()
            .map(|der| TrustedCert {
                der: der.to_vec(),
                sha256: fingerprint_sha256(der),
                host: HOST.into(),
                added_at: 0,
            })
            .collect();
        verify_server_chain(HOST, &chain, &trusted).is_ok()
    }

    #[test]
    fn a_trusted_certificate_is_accepted_even_for_another_name() {
        let cert = self_signed("other.example.com");
        assert!(accepts(&[&cert], &[&cert]));
    }

    #[test]
    fn unknown_certificates_are_rejected() {
        assert!(!accepts(&[&self_signed(HOST)], &[]));
        assert!(!accepts(&[&self_signed(HOST)], &[&self_signed(HOST)]));
        assert!(!accepts(&[], &[&self_signed(HOST)]));
    }

    #[test]
    fn sending_a_trusted_certificate_along_proves_nothing() {
        let trusted = self_signed(HOST);
        assert!(!accepts(&[&self_signed(HOST), &trusted], &[&trusted]));
        let ca = ca();
        assert!(!accepts(&[&self_signed(HOST), ca.der()], &[ca.der()]));
    }

    #[test]
    fn a_trusted_ca_covers_new_certificates_for_the_right_name_only() {
        let ca = ca();
        assert!(accepts(&[&issued_by(&ca, HOST)], &[ca.der()]));
        assert!(!accepts(
            &[&issued_by(&ca, "evil.example.com")],
            &[ca.der()]
        ));
    }

    #[test]
    fn fingerprint_format() {
        let fp = fingerprint_sha256(b"hello");
        // Pre-computed so the test catches accidental format drift.
        assert_eq!(
            fp,
            "2c:f2:4d:ba:5f:b0:a3:0e:26:e8:3b:2a:c5:b9:e2:9e:1b:16:1e:5c:1f:a7:42:5e:73:04:33:62:93:8b:98:24"
        );
    }
}
