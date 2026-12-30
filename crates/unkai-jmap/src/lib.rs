//! Unkai JMAP — modern mail access via the JMAP protocol (RFC 8620 / 8621).
//!
//! JMAP (JSON Meta Application Protocol) is a more efficient alternative
//! to IMAP for servers that support it. Instead of a line-based protocol
//! over a persistent TCP connection, JMAP uses standard HTTP POST with
//! JSON request/response bodies. This means:
//!
//! - **Fewer round-trips**: multiple operations can be batched into a
//!   single HTTP request.
//! - **Structured data**: responses are typed JSON, not ad-hoc text that
//!   needs fragile parsing.
//! - **Push support**: real-time notifications via Server-Sent Events.
//! - **Stateless**: no session to keep alive — each request is self-contained.
//!
//! # Architecture
//!
//! The entry point is [`JmapClient`], which speaks in JMAP's own IDs.
//! `JmapBackend` in `unkai-backend` puts it behind the interface all mail
//! sources share.

mod client;
mod search;
mod types;

pub use client::{JmapClient, Keywords, LoginScheme, RawMessage, Submission};
