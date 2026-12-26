//! Fresh keys and hand-made messages for the tests of other crates.
//! Only built with the feature `test-support`.

use openssl::asn1::Asn1Time;
use openssl::cms::{CMSOptions, CmsContentInfo};
use openssl::hash::MessageDigest;
use openssl::pkcs12::Pkcs12;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::stack::Stack;
use openssl::symm::Cipher;
use openssl::x509::{X509, X509Name};
use rpgp::composed::{ArmorOptions, EncryptionCaps, KeyType, SecretKeyParamsBuilder};

use crate::{Certificate, CertificateWithKey};

/// An armored private key without a passphrase, for signing and encrypting.
pub fn pgp_private_key(user_id: &str) -> String {
    SecretKeyParamsBuilder::default()
        .key_type(KeyType::Rsa(2048))
        .can_sign(true)
        .can_certify(true)
        .can_encrypt(EncryptionCaps::Communication)
        .primary_user_id(user_id.into())
        .build()
        .unwrap()
        .generate(rand::thread_rng())
        .unwrap()
        .to_armored_string(ArmorOptions::default())
        .unwrap()
}

/// Somebody with a self-signed certificate.  It signs and encrypts with
/// OpenSSL directly, so tests don't only read what we wrote ourselves.
pub struct SmimePerson {
    cert: X509,
    key: PKey<Private>,
}

impl SmimePerson {
    pub fn new(name: &str) -> Self {
        let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
        let mut subject = X509Name::builder().unwrap();
        subject.append_entry_by_text("CN", name).unwrap();
        let subject = subject.build();
        let mut cert = X509::builder().unwrap();
        cert.set_version(2).unwrap();
        cert.set_subject_name(&subject).unwrap();
        cert.set_issuer_name(&subject).unwrap();
        cert.set_pubkey(&key).unwrap();
        let (from, to) = (Asn1Time::days_from_now(0), Asn1Time::days_from_now(9));
        cert.set_not_before(&from.unwrap()).unwrap();
        cert.set_not_after(&to.unwrap()).unwrap();
        cert.sign(&key, MessageDigest::sha256()).unwrap();
        let cert = cert.build();
        Self { cert, key }
    }

    pub fn certificate(&self) -> Certificate {
        crate::parse_der_cert(&self.cert.to_der().unwrap()).unwrap()
    }

    pub fn identity(&self) -> CertificateWithKey {
        let mut p12 = Pkcs12::builder();
        p12.name("me").pkey(&self.key).cert(&self.cert);
        let p12 = p12.build2("pw").unwrap().to_der().unwrap();
        crate::parse_pkcs12(&p12, "pw").unwrap()
    }

    pub fn sign(&self, content: &[u8]) -> Vec<u8> {
        let (cert, key) = (Some(&*self.cert), Some(&*self.key));
        CmsContentInfo::sign(cert, key, None, Some(content), CMSOptions::BINARY)
            .unwrap()
            .to_der()
            .unwrap()
    }

    pub fn encrypt(&self, content: &[u8]) -> Vec<u8> {
        let mut to = Stack::new().unwrap();
        to.push(self.cert.clone()).unwrap();
        CmsContentInfo::encrypt(&to, content, Cipher::aes_256_cbc(), CMSOptions::BINARY)
            .unwrap()
            .to_der()
            .unwrap()
    }
}

/// A message or MIME part with a CMS object in it.
pub fn pkcs7(headers: &str, cms: &[u8]) -> Vec<u8> {
    format!(
        "{headers}Content-Type: application/pkcs7-mime; name=smime.p7m\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        openssl::base64::encode_block(cms)
    )
    .into_bytes()
}
