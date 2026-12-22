//! Don't repeat what a server refused (#683).
//!
//! Every request that only finds out whether something is possible goes
//! through here: ask [`known`] first, and [`remember`] what the server
//! said. How long an answer counts is up to
//! `unkai_store::cache::server_answers`. A cache that can't be read must
//! not break a sync, so it only means asking the server.

use unkai_store::Cache;
use unkai_store::cache::ServerQuestion;

/// The remembered answer, or `None` if the server has to be asked.
/// `basis` is what the server claims by itself, or empty.
pub(crate) fn known(
    cache: &Cache,
    nc_id: &str,
    question: ServerQuestion,
    resource: &str,
    basis: &str,
) -> Option<bool> {
    cache
        .server_answer(nc_id, question, resource, basis)
        .unwrap_or_else(|e| {
            tracing::warn!("reading the answer to {question:?} for '{resource}' failed: {e}");
            None
        })
}

pub(crate) fn remember(
    cache: &Cache,
    nc_id: &str,
    question: ServerQuestion,
    resource: &str,
    basis: &str,
    allowed: bool,
) {
    if let Err(e) = cache.remember_server_answer(nc_id, question, resource, basis, allowed) {
        tracing::warn!("storing the answer to {question:?} for '{resource}' failed: {e}");
    }
}

/// Is this a collection the server doesn't sync?
pub(crate) fn sync_unsupported(cache: &Cache, nc_id: &str, url: &str) -> bool {
    known(cache, nc_id, ServerQuestion::SyncCollection, url, "") == Some(false)
}

/// Call after every sync of a collection. Only a refusal is stored: a
/// supported sync is useful in itself and runs every time anyway.
pub(crate) fn note_sync(cache: &Cache, nc_id: &str, url: &str, unsupported: bool) {
    if unsupported {
        remember(cache, nc_id, ServerQuestion::SyncCollection, url, "", false);
    }
}

/// Start over if the user asked for a refresh by hand: they may just
/// have been given access.
pub(crate) fn forget_if(ask_again: bool, cache: &Cache, nc_id: &str) {
    if ask_again && let Err(e) = cache.forget_server_answers(nc_id) {
        tracing::warn!("forgetting the server's answers for '{nc_id}' failed: {e}");
    }
}
