//! Unkai Core — shared types, traits, and domain models for the Unkai mail client.

pub mod address;
pub mod archive_id;
pub mod bytes;
pub mod content_line;
pub mod crypto;
pub mod error;
pub mod file_name;
pub mod http;
pub mod image;
pub mod mail_util;
pub mod merge;
pub mod models;
pub mod search;
pub mod smime;
pub mod tls;
pub mod url;

pub use crypto::{CryptoBridge, DecryptedPayload, EncryptedOutput, VerifyOutcome};
pub use error::UnkaiError;
