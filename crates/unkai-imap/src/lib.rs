//! Unkai IMAP — handles mail retrieval over IMAP.
//!
//! This crate provides async IMAP connectivity for fetching,
//! syncing, and managing mailboxes.

mod attachment_filename;
mod client;
mod inline_images;
mod mime_parts;
mod mutf7;
mod raw_message;
mod search;
mod stream;

pub use client::{
    EnvelopeBatch, FlagSnapshot, ImapClient, MdnReportData, OlderEnvelopeBatch, encrypted_with,
    extract_decrypted_attachment, is_opaque_signed, parse_eml_bytes, parse_eml_bytes_with_crypto,
    parse_mdn_report, probe_server_certificate, verify_signed_message,
};
pub use inline_images::{InlineImage, collect_inline_images, extract_decrypted_inline_images};
pub use raw_message::{attachment, calendar_payload, parse_received_message, parse_stored_message};
