//! Building drafts, for the app and the MCP server (#700).

use unkai_core::UnkaiError;
use unkai_core::crypto::CryptoBridge;
use unkai_core::models::{Account, OutgoingEmail};
use unkai_store::Cache;

use crate::crypto_bridge::AppCryptoBridge;

/// The bytes to store in the Drafts folder.
///
/// The draft of a mail that will be encrypted is encrypted to the user's
/// own key.  Without one this fails, and nothing may be stored.
pub fn build(
    account: &Account,
    email: &OutgoingEmail,
    cache: &Cache,
) -> Result<Vec<u8>, UnkaiError> {
    let bridge = AppCryptoBridge::for_draft(account, email, cache)?;
    unkai_smtp::build_draft(email, bridge.as_ref().map(|b| b as &dyn CryptoBridge))
}

/// The `encryption_mode` for an answer to an encrypted mail.
///
/// The answer uses what the mail itself was encrypted with, if this
/// account has a key for it, and otherwise what it has.  `raw` is the
/// mail as it came from the server, if we have it.  Never says "not
/// encrypted": an account without any key gets a mode that [`build`]
/// then refuses.
pub fn reply_encryption_mode(account: &Account, raw: Option<&[u8]>) -> &'static str {
    let has_pgp = account.pgp_key_fingerprint.is_some();
    let has_smime = account.smime_cert_fingerprint.is_some();
    match (has_pgp, has_smime) {
        (true, false) => "pgp",
        (false, true) => "smime",
        _ => raw.and_then(unkai_imap::encrypted_with).unwrap_or("pgp"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PGP: &[u8] = b"Subject: Hi\r\nContent-Type: multipart/encrypted; \
        protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n";
    const SMIME: &[u8] = b"Subject: Hi\r\nContent-Type: application/pkcs7-mime; \
        smime-type=enveloped-data; name=smime.p7m\r\n\r\n";

    #[test]
    fn an_answer_is_encrypted_like_the_mail() {
        let mode = |pgp: bool, smime: bool, raw| {
            let account: Account = serde_json::from_value(serde_json::json!({
                "id": "a", "display_name": "Me", "email": "me@example.com",
                "imap_host": "imap.example.com", "imap_port": 993,
                "smtp_host": "smtp.example.com", "smtp_port": 465,
                "pgp_key_fingerprint": pgp.then_some("P"),
                "smime_cert_fingerprint": smime.then_some("S"),
            }))
            .unwrap();
            reply_encryption_mode(&account, raw)
        };
        assert_eq!(mode(true, true, Some(PGP)), "pgp");
        assert_eq!(mode(true, true, Some(SMIME)), "smime");
        assert_eq!(mode(true, true, None), "pgp");
        // Only one of them can be used.
        assert_eq!(mode(true, false, Some(SMIME)), "pgp");
        assert_eq!(mode(false, true, None), "smime");
        assert_eq!(mode(false, false, None), "pgp");
    }
}
