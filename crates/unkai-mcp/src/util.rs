//! Shared helpers for tool handlers: argument parsing, error
//! construction, and result shaping (#441 — extracted from the
//! mail tools so the groupware tool modules use one vocabulary).
//!
//! Conventions:
//!
//! - Argument errors are `invalid_params` with a message that tells
//!   the agent how to fix the call (which parameter, what shape,
//!   which discovery tool lists valid values).
//! - Infrastructure failures are `internal_error`.
//! - Tool output is one JSON text block with snake_case keys.

use chrono::{DateTime, NaiveDate, Utc};
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock, JsonObject};
use serde_json::Value;
use unkai_core::mail_util::FolderRole;
use unkai_core::models::Account;
use unkai_store::account_store;

use crate::registry::ToolContext;

pub(crate) fn invalid(message: impl Into<String>) -> ErrorData {
    ErrorData::invalid_params(message.into(), None)
}

pub(crate) fn internal(message: impl Into<String>) -> ErrorData {
    ErrorData::internal_error(message.into(), None)
}

pub(crate) fn arg<'a>(args: &'a Option<JsonObject>, key: &str) -> Option<&'a Value> {
    args.as_ref()
        .and_then(|a| a.get(key))
        .filter(|v| !v.is_null())
}

pub(crate) fn optional_str(
    args: &Option<JsonObject>,
    key: &str,
) -> Result<Option<String>, ErrorData> {
    match arg(args, key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(invalid(format!("parameter '{key}' must be a string"))),
    }
}

pub(crate) fn required_str(args: &Option<JsonObject>, key: &str) -> Result<String, ErrorData> {
    optional_str(args, key)?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid(format!("parameter '{key}' is required")))
}

pub(crate) fn optional_u32(args: &Option<JsonObject>, key: &str) -> Result<Option<u32>, ErrorData> {
    match arg(args, key) {
        None => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| invalid(format!("parameter '{key}' is out of range"))),
        Some(_) => Err(invalid(format!("parameter '{key}' must be an integer"))),
    }
}

pub(crate) fn required_u32(args: &Option<JsonObject>, key: &str) -> Result<u32, ErrorData> {
    optional_u32(args, key)?.ok_or_else(|| invalid(format!("parameter '{key}' is required")))
}

pub(crate) fn optional_bool(
    args: &Option<JsonObject>,
    key: &str,
) -> Result<Option<bool>, ErrorData> {
    match arg(args, key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(invalid(format!("parameter '{key}' must be a boolean"))),
    }
}

pub(crate) fn optional_str_list(
    args: &Option<JsonObject>,
    key: &str,
) -> Result<Vec<String>, ErrorData> {
    match arg(args, key) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| match v {
                Value::String(s) if !s.trim().is_empty() => Ok(s.clone()),
                _ => Err(invalid(format!(
                    "parameter '{key}' must be an array of non-empty strings"
                ))),
            })
            .collect(),
        Some(_) => Err(invalid(format!(
            "parameter '{key}' must be an array of strings"
        ))),
    }
}

pub(crate) fn required_str_list(
    args: &Option<JsonObject>,
    key: &str,
) -> Result<Vec<String>, ErrorData> {
    let list = optional_str_list(args, key)?;
    if list.is_empty() {
        return Err(invalid(format!(
            "parameter '{key}' is required and must not be empty"
        )));
    }
    Ok(list)
}

/// RFC 3339 timestamp parameter (e.g. `2026-08-01T09:00:00Z` or
/// with a numeric offset).  Everything is normalised to UTC —
/// the same convention the cache stores events in.
pub(crate) fn required_datetime(
    args: &Option<JsonObject>,
    key: &str,
) -> Result<DateTime<Utc>, ErrorData> {
    let raw = required_str(args, key)?;
    DateTime::parse_from_rfc3339(&raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| {
            invalid(format!(
                "parameter '{key}' must be an RFC 3339 timestamp like \
                 2026-08-01T09:00:00Z ({e})"
            ))
        })
}

/// The day a timestamp or a plain date (`2026-08-01`) names, as written:
/// midnight in Berlin is still the evening before in UTC.
pub(crate) fn required_day(args: &Option<JsonObject>, key: &str) -> Result<NaiveDate, ErrorData> {
    let raw = required_str(args, key)?;
    DateTime::parse_from_rfc3339(&raw)
        .map(|dt| dt.date_naive())
        .or_else(|_| raw.parse())
        .map_err(|e| {
            invalid(format!(
                "parameter '{key}' must be a date like 2026-08-01 ({e})"
            ))
        })
}

/// Every address can mean a request or a mail, so one call can't name
/// any number of them.
const MAX_PEOPLE: usize = 100;

/// A list of plain mail addresses, for everything that isn't a mail
/// header and so can't have a name in it.
pub(crate) fn optional_addresses(
    args: &Option<JsonObject>,
    key: &str,
) -> Result<Vec<String>, ErrorData> {
    let list = optional_str_list(args, key)?;
    if list.len() > MAX_PEOPLE {
        return Err(invalid(format!(
            "parameter '{key}' has more than {MAX_PEOPLE} entries"
        )));
    }
    list.iter()
        .map(|value| {
            let address = value.trim();
            let plain = !address
                .contains(|c: char| c.is_whitespace() || c.is_control() || "<>,;:\"".contains(c));
            match address.split_once('@') {
                Some((user, host)) if plain && !user.is_empty() && !host.is_empty() => {
                    Ok(address.to_string())
                }
                _ => Err(invalid(format!(
                    "'{value}' in parameter '{key}' is not an email address like \
                     jane@example.com"
                ))),
            }
        })
        .collect()
}

pub(crate) fn required_addresses(
    args: &Option<JsonObject>,
    key: &str,
) -> Result<Vec<String>, ErrorData> {
    required_str_list(args, key)?;
    optional_addresses(args, key)
}

// ── Mail-account helpers ────────────────────────────────────────

pub(crate) fn load_accounts(ctx: &ToolContext) -> Result<Vec<Account>, ErrorData> {
    account_store::load_accounts(&ctx.cache)
        .map_err(|e| internal(format!("could not load accounts: {e}")))
}

/// The mail account with this id.  The error points at `list_accounts`,
/// because an empty result would send the agent down a dead end.
pub(crate) fn find_account(ctx: &ToolContext, account_id: &str) -> Result<Account, ErrorData> {
    load_accounts(ctx)?
        .into_iter()
        .find(|a| a.id == account_id)
        .ok_or_else(|| {
            invalid(format!(
                "unknown account_id '{account_id}' — call list_accounts for valid ids"
            ))
        })
}

pub(crate) fn drafts_folder(ctx: &ToolContext, account_id: &str) -> Result<String, ErrorData> {
    let folders = ctx
        .cache
        .get_folders(account_id)
        .map_err(|e| internal(format!("cache read failed: {e}")))?;
    FolderRole::Drafts.find(&folders).ok_or_else(|| {
        ErrorData::invalid_request(
            "no Drafts folder found in the account's synced folder list — open the account \
             in Unkai Mail once so its folders are synced",
            None,
        )
    })
}

// ── Output helpers ──────────────────────────────────────────────

/// Cut `s` to at most `max` characters on a char boundary.
/// Returns the (possibly cut) string and whether it was cut.
pub(crate) fn truncate_chars(mut s: String, max: usize) -> (String, bool) {
    match s.char_indices().nth(max) {
        None => (s, false),
        Some((byte_index, _)) => {
            s.truncate(byte_index);
            (s, true)
        }
    }
}

pub(crate) fn json_result(value: Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(value.to_string())])
}

pub(crate) fn schema(value: Value) -> JsonObject {
    match value {
        Value::Object(map) => map,
        _ => unreachable!("tool schemas are object literals"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_plain_addresses_pass() {
        let read = |value: &str| optional_addresses(&Some(schema(json!({"to": [value]}))), "to");
        assert_eq!(read(" jane@example.com ").unwrap(), ["jane@example.com"]);
        for bad in [
            "jane",
            "@example.com",
            "jane@",
            "Jane <jane@example.com>",
            "a@example.com,b@example.com",
            "a@example.com\r\nATTENDEE:mailto:b@example.com",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
        let many = vec!["a@example.com"; MAX_PEOPLE + 1];
        assert!(optional_addresses(&Some(schema(json!({"to": many}))), "to").is_err());
    }

    #[test]
    fn a_day_is_the_one_that_was_written() {
        for value in [
            "2026-08-01",
            "2026-08-01T00:00:00+02:00",
            "2026-08-01T23:30:00-05:00",
        ] {
            let day = required_day(&Some(schema(json!({"d": value}))), "d").unwrap();
            assert_eq!(day.to_string(), "2026-08-01", "{value}");
        }
    }
}
