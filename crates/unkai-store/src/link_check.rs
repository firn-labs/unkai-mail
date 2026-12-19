//! URLhaus-backed link-safety check (#165).
//!
//! Stores a periodically-refreshed snapshot of abuse.ch's URLhaus
//! "online malicious URLs" feed inside the machine-level
//! [`SharedCache`] (`shared.db`, #532 — one snapshot and one hourly
//! download per machine, regardless of how many profiles exist) and
//! exposes a small lookup API.  Two questions matter:
//!
//!   - **Is this exact URL on URLhaus?** — strongest signal; the
//!     URL has been observed serving malware or phishing.
//!   - **Has this host been on URLhaus?** — weaker signal; the
//!     domain has hosted malicious content in the past.  v1 of
//!     the UI collapses both into a single "unsafe" verdict;
//!     keeping the distinction in the API leaves room for a
//!     future "caution" tier without a schema change.
//!
//! Lookups are case-insensitive on host and trim a single
//! trailing slash on the path so cosmetic differences between
//! `https://evil.example.com/foo` and
//! `https://evil.example.com/foo/` don't desynchronise.  The
//! match isn't a security boundary — a determined attacker can
//! always permute the path to evade an exact-string list — but
//! it's the contract of the upstream feed and it's the right
//! tier of paranoia for a "warn the user before they click"
//! affordance.

use std::collections::HashSet;

use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::SharedCache;
use crate::cache::CacheError;

/// Hosts where anyone can publish files under the same host name.
/// They always have listed URLs, which says nothing about the rest of
/// the host, so only an exact URL match counts here.  Without this,
/// every ordinary repository or file-sharing link would be "unsafe".
///
/// Only hosts shared by *all* users belong here (`www.` is implied).
/// Where each user gets their own subdomain (`name.github.io`), the
/// host rule works as intended.
const SHARED_HOSTS: &[&str] = &[
    "1drv.ms",
    "archive.org",
    "bitbucket.org",
    "cdn.discordapp.com",
    "cdn.jsdelivr.net",
    "codeberg.org",
    "discord.com",
    "docs.github.com",
    "docs.google.com",
    "drive.google.com",
    "drive.usercontent.google.com",
    "dropbox.com",
    "firebasestorage.googleapis.com",
    "gist.github.com",
    "gist.githubusercontent.com",
    "github.com",
    "gitlab.com",
    "huggingface.co",
    "media.discordapp.net",
    "mediafire.com",
    "mega.nz",
    "objects.githubusercontent.com",
    "onedrive.live.com",
    "pastebin.com",
    "raw.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "s3.amazonaws.com",
    "sites.google.com",
    "sourceforge.net",
    "storage.googleapis.com",
];

fn is_shared_host(host: &str) -> bool {
    let host = host.strip_prefix("www.").unwrap_or(host);
    SHARED_HOSTS.contains(&host)
}

/// One URLhaus row matched against a candidate URL.  Returned
/// from `lookup` so callers know *which* dimension matched and
/// can render a different pill colour / hover hint per tier.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UrlhausMatch {
    /// `true` if the full URL was on the list; `false` if only
    /// the host matched (i.e. the same domain has hosted other
    /// malicious URLs but this exact URL isn't currently flagged).
    pub exact: bool,
    /// URLhaus' `threat` column — typically `"malware_download"`
    /// or `"phishing"`.  Plain-text passthrough.
    pub threat: String,
    /// URLhaus' `tags` column — comma-separated list of tags
    /// like `"emotet,exe"`.  Plain-text passthrough; the UI
    /// renders this verbatim in a tooltip.
    pub tags: String,
}

/// Snapshot summary for the Settings UI — how many URLs we
/// currently know about and when the local copy was last
/// refreshed.  `None` for `last_refreshed_at` means "we've
/// never successfully refreshed", which the UI surfaces as
/// "Never" rather than the unix epoch zero.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UrlhausStatus {
    pub total_urls: u32,
    pub last_refreshed_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Machine-readable code of the most recent refresh failure,
    /// cleared by the next success.  Persisted so Settings can show a
    /// failure that happened in the background worker.  A code only,
    /// never free text: the download URL contains the user's key.
    pub last_error: Option<String>,
}

/// How old a snapshot may be before "not on the list" stops meaning
/// anything.  The worker refreshes hourly, so two days tolerates an
/// outage without vouching for links from a dead feed.
pub const MAX_SNAPSHOT_AGE_HOURS: i64 = 48;

impl UrlhausStatus {
    /// Whether a URL *missing* from the snapshot may be called safe.
    /// Matches don't need this: being listed stays bad news however
    /// old the list is.
    pub fn is_usable(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        let Some(refreshed) = self.last_refreshed_at else {
            return false;
        };
        let age = now.signed_duration_since(refreshed);
        // A timestamp well in the future means the clock was moved,
        // so the age is unknowable; small skew is tolerated.
        self.total_urls > 0
            && age <= chrono::Duration::hours(MAX_SNAPSHOT_AGE_HOURS)
            && age >= chrono::Duration::hours(-1)
    }
}

/// Look up a URL in the local URLhaus snapshot.  Returns `None`
/// for "not listed" — which only means "safe" when the snapshot is
/// usable, see [`UrlhausStatus::is_usable`].
///
/// Two lookups in sequence:
///   1. Exact-URL match against the primary key.
///   2. Host-only match against the `host` index, except on
///      [`SHARED_HOSTS`].
///
/// Both are O(1) / O(log n) and the index is small enough
/// (typically a few thousand URLs) that the full-table size
/// stays well within SQLite's page cache.
pub fn lookup(shared: &SharedCache, url: &str) -> Result<Option<UrlhausMatch>, CacheError> {
    let trimmed = trim_url(url);
    let host = match extract_host(&trimmed) {
        Some(h) => h,
        // Couldn't parse a host — nothing to match against, so
        // we report "not listed".
        // A weird URL is much more likely to be a `mailto:` /
        // `tel:` / `javascript:` than something URLhaus would
        // flag anyway.
        None => return Ok(None),
    };

    let conn = shared.conn()?;

    // Exact URL match first — it's the stronger signal and
    // costs nothing to check.
    if let Some((threat, tags)) = conn
        .query_row(
            "SELECT threat, tags FROM urlhaus_urls WHERE url = ?1",
            params![&trimmed],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
    {
        return Ok(Some(UrlhausMatch {
            exact: true,
            threat,
            tags,
        }));
    }

    if is_shared_host(&host) {
        return Ok(None);
    }

    // Fall back to host-only match.  We pick the most recent
    // entry by `date_added` so the surfaced threat label
    // reflects current activity rather than ancient history.
    let host_match = conn
        .query_row(
            "SELECT threat, tags
             FROM urlhaus_urls
             WHERE host = ?1
             ORDER BY date_added DESC
             LIMIT 1",
            params![&host],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;

    Ok(host_match.map(|(threat, tags)| UrlhausMatch {
        exact: false,
        threat,
        tags,
    }))
}

/// Make the snapshot equal to `entries` in one transaction, writing
/// only the rows that differ: the list has well over 100,000 entries
/// and hardly changes between two hourly refreshes, so rewriting it
/// would mean tens of megabytes of disk writes every hour.
///
/// Called by the background refresh worker after a successful
/// CSV download — the safest atomic-update story for "wholesale
/// list replacement" data.
///
/// `entries` is the parsed CSV; rows with an unparseable URL or
/// missing host are silently skipped (the upstream CSV
/// occasionally carries malformed lines).
pub fn replace_all(shared: &SharedCache, entries: &[UrlhausCsvRow]) -> Result<u32, CacheError> {
    let now = Utc::now().timestamp();
    let mut conn = shared.conn()?;
    let tx = conn.transaction()?;

    let mut listed: HashSet<String> = HashSet::with_capacity(entries.len());
    {
        let mut stmt = tx.prepare(
            "INSERT INTO urlhaus_urls
                    (url, host, threat, tags, date_added, last_refreshed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(url) DO UPDATE SET
                    host = excluded.host,
                    threat = excluded.threat,
                    tags = excluded.tags,
                    date_added = excluded.date_added,
                    last_refreshed = excluded.last_refreshed
                 WHERE host <> excluded.host
                    OR threat <> excluded.threat
                    OR tags <> excluded.tags
                    OR date_added <> excluded.date_added",
        )?;

        for entry in entries {
            let trimmed = trim_url(&entry.url);
            let Some(host) = extract_host(&trimmed) else {
                continue;
            };
            // The feed is newest first; keep that entry.
            if listed.contains(&trimmed) {
                continue;
            }
            stmt.execute(params![
                &trimmed,
                &host,
                &entry.threat,
                &entry.tags,
                entry.date_added,
                now,
            ])?;
            listed.insert(trimmed);
        }

        let mut dropped: Vec<String> = Vec::new();
        let mut existing = tx.prepare("SELECT url FROM urlhaus_urls")?;
        let mut rows = existing.query([])?;
        while let Some(row) = rows.next()? {
            let url: String = row.get(0)?;
            if !listed.contains(&url) {
                dropped.push(url);
            }
        }
        let mut delete = tx.prepare("DELETE FROM urlhaus_urls WHERE url = ?1")?;
        for url in &dropped {
            delete.execute(params![url])?;
        }
    }

    tx.execute(
        "INSERT INTO urlhaus_meta (key, value) VALUES ('last_refreshed_at', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![now.to_string()],
    )?;
    tx.execute("DELETE FROM urlhaus_meta WHERE key = 'last_error'", [])?;

    tx.commit()?;

    debug!("URLhaus snapshot updated: {} URL(s)", listed.len());
    Ok(listed.len() as u32)
}

/// Record (or, with `None`, clear) the code of the last refresh
/// failure.  The snapshot itself is left untouched.
pub fn set_last_error(shared: &SharedCache, code: Option<&str>) -> Result<(), CacheError> {
    let conn = shared.conn()?;
    match code {
        Some(code) => conn.execute(
            "INSERT INTO urlhaus_meta (key, value) VALUES ('last_error', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![code],
        )?,
        None => conn.execute("DELETE FROM urlhaus_meta WHERE key = 'last_error'", [])?,
    };
    Ok(())
}

/// Count rows in the snapshot whose `host` column matches a
/// candidate URL's host.  Used by the diagnostic IPC (#165) to
/// tell "URL not in URLhaus" apart from "host known but exact +
/// fallback both missed".  Returns 0 when the URL has no
/// extractable host.
pub fn host_count_for_url(shared: &SharedCache, url: &str) -> Result<u32, CacheError> {
    let Some(host) = extract_host(&trim_url(url)) else {
        return Ok(0);
    };
    let conn = shared.conn()?;
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM urlhaus_urls WHERE host = ?1",
        params![&host],
        |r| r.get(0),
    )?;
    Ok(n as u32)
}

/// Read the snapshot status — used by the Settings UI to render
/// "{n} URLs, last refreshed N hours ago".
pub fn status(shared: &SharedCache) -> Result<UrlhausStatus, CacheError> {
    let conn = shared.conn()?;
    let total: u32 = conn.query_row("SELECT COUNT(*) FROM urlhaus_urls", [], |r| {
        r.get::<_, i64>(0).map(|n| n as u32)
    })?;

    let last_refreshed_epoch: Option<i64> = conn
        .query_row(
            "SELECT value FROM urlhaus_meta WHERE key = 'last_refreshed_at'",
            [],
            |r| {
                let s: String = r.get(0)?;
                Ok(s.parse::<i64>().ok())
            },
        )
        .optional()?
        .flatten();

    let last_error: Option<String> = conn
        .query_row(
            "SELECT value FROM urlhaus_meta WHERE key = 'last_error'",
            [],
            |r| r.get(0),
        )
        .optional()?;

    Ok(UrlhausStatus {
        total_urls: total,
        last_error,
        last_refreshed_at: last_refreshed_epoch
            .and_then(|epoch| chrono::DateTime::<chrono::Utc>::from_timestamp(epoch, 0)),
    })
}

/// One row parsed from the URLhaus CSV.  Public so the
/// http-fetcher (in `unkai-app`, where the http client lives)
/// can build these and hand them to `replace_all`.
#[derive(Debug, Clone)]
pub struct UrlhausCsvRow {
    pub url: String,
    pub threat: String,
    pub tags: String,
    /// `dateadded` column from URLhaus, parsed to unix epoch
    /// seconds.  Used as the tiebreaker in host-only matches.
    pub date_added: i64,
}

fn trim_url(url: &str) -> String {
    // The fragment never reaches the server, so it can't make a
    // listed URL a different one.
    let trimmed = url.trim().split('#').next().unwrap_or_default();
    // Drop a single trailing `/` so two URLs that differ only in
    // that position land on the same row.  Not aggressive about
    // case-folding the path — URLhaus entries are typically
    // case-sensitive (an attacker may serve different content
    // from `/Pay` vs `/pay`).
    if trimmed.ends_with('/') && trimmed.len() > 1 {
        trimmed[..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

fn extract_host(url: &str) -> Option<String> {
    // We don't need a full URL parser here — a hand-rolled
    // scheme-strip + authority minus user info and port is
    // enough for the URLhaus format and saves us a `url` crate
    // dependency for one function.
    let after_scheme = if let Some(idx) = url.find("://") {
        &url[idx + 3..]
    } else {
        url
    };
    if after_scheme.is_empty() {
        return None;
    }
    let end = after_scheme
        .find(['/', '\\', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..end];
    // `https://github.com@evil.example/` goes to evil.example.
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = host_port.split(':').next().unwrap_or(host_port);
    if host.is_empty() {
        None
    } else {
        Some(host.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_host_strips_scheme_and_trailing_path() {
        assert_eq!(
            extract_host("https://evil.example.com/foo/bar?q=1"),
            Some("evil.example.com".into())
        );
        assert_eq!(
            extract_host("http://Evil.Example.COM:8080/x"),
            Some("evil.example.com".into())
        );
        assert_eq!(
            extract_host("https://github.com:x@evil.example.com:8080/x"),
            Some("evil.example.com".into())
        );
        assert_eq!(extract_host("//no-scheme.example.com/x"), None);
        assert_eq!(extract_host(""), None);
    }

    #[test]
    fn trim_url_drops_single_trailing_slash() {
        assert_eq!(
            trim_url("https://x.example.com/foo/"),
            "https://x.example.com/foo"
        );
        assert_eq!(
            trim_url("https://x.example.com/foo"),
            "https://x.example.com/foo"
        );
        // Don't strip the lone `/` that's the path itself —
        // that would conflate two distinct URLs.
        assert_eq!(trim_url("/"), "/");
    }

    fn open_test_cache() -> SharedCache {
        SharedCache::open_in_memory().expect("in-memory shared cache")
    }

    #[test]
    fn lookup_finds_exact_url() {
        let cache = open_test_cache();
        replace_all(
            &cache,
            &[UrlhausCsvRow {
                url: "https://evil.example.com/payload.exe".into(),
                threat: "malware_download".into(),
                tags: "emotet,exe".into(),
                date_added: 1_700_000_000,
            }],
        )
        .expect("replace");
        let m = lookup(&cache, "https://evil.example.com/payload.exe")
            .expect("lookup")
            .expect("hit");
        assert!(m.exact);
        assert_eq!(m.threat, "malware_download");
    }

    #[test]
    fn lookup_falls_back_to_host_match() {
        let cache = open_test_cache();
        replace_all(
            &cache,
            &[UrlhausCsvRow {
                url: "https://evil.example.com/payload.exe".into(),
                threat: "malware_download".into(),
                tags: "emotet".into(),
                date_added: 1_700_000_000,
            }],
        )
        .expect("replace");
        let m = lookup(&cache, "https://evil.example.com/different-path")
            .expect("lookup")
            .expect("host hit");
        assert!(!m.exact);
        assert_eq!(m.threat, "malware_download");
    }

    fn row(url: &str, tags: &str) -> UrlhausCsvRow {
        UrlhausCsvRow {
            url: url.into(),
            threat: "malware_download".into(),
            tags: tags.into(),
            date_added: 1_700_000_000,
        }
    }

    #[test]
    fn shared_hosts_match_only_the_exact_url() {
        let cache = open_test_cache();
        replace_all(
            &cache,
            &[
                row("https://github.com/bad/repo/raw/x.js", ""),
                row("https://www.dropbox.com/s/bad/x.zip?dl=1", ""),
                row("https://bad.github.io/x", ""),
            ],
        )
        .expect("replace");
        let hit = |url| lookup(&cache, url).expect("lookup").map(|m| m.exact);

        assert_eq!(hit("https://github.com/bad/repo/raw/x.js"), Some(true));
        assert_eq!(hit("https://github.com/bad/repo/raw/x.js#L1"), Some(true));
        assert_eq!(hit("https://github.com/good/repo"), None);
        assert_eq!(hit("https://www.dropbox.com/s/good"), None);
        // One user per host: the host rule still applies.
        assert_eq!(hit("https://bad.github.io/other"), Some(false));
    }

    #[test]
    fn replace_all_adds_updates_and_drops_rows() {
        let cache = open_test_cache();
        let a = "https://a.example.com/x";
        let b = "https://b.example.com/x";
        let c = "https://c.example.com/x";
        assert_eq!(
            replace_all(&cache, &[row(a, "old"), row(b, "same")]).expect("replace"),
            2
        );
        // A repeated URL keeps its first (newest) entry.
        let next = [row(a, "new"), row(c, ""), row(a, "older")];
        assert_eq!(replace_all(&cache, &next).expect("replace"), 2);

        let tags = |url| lookup(&cache, url).expect("lookup").map(|m| m.tags);
        assert_eq!(tags(a).as_deref(), Some("new"));
        assert_eq!(tags(b), None);
        assert_eq!(tags(c).as_deref(), Some(""));
        assert_eq!(status(&cache).expect("status").total_urls, 2);
    }

    #[test]
    fn lookup_returns_none_for_safe_url() {
        let cache = open_test_cache();
        replace_all(&cache, &[]).expect("replace");
        let m = lookup(&cache, "https://example.com/").expect("lookup");
        assert!(m.is_none());
    }

    #[test]
    fn status_reflects_replace_all() {
        let cache = open_test_cache();
        replace_all(
            &cache,
            &[
                UrlhausCsvRow {
                    url: "https://a.example.com/x".into(),
                    threat: "malware_download".into(),
                    tags: String::new(),
                    date_added: 1_700_000_000,
                },
                UrlhausCsvRow {
                    url: "https://b.example.com/y".into(),
                    threat: "phishing".into(),
                    tags: String::new(),
                    date_added: 1_700_000_001,
                },
            ],
        )
        .expect("replace");
        let s = status(&cache).expect("status");
        assert_eq!(s.total_urls, 2);
        assert!(s.last_refreshed_at.is_some());
        assert!(s.is_usable(Utc::now()));
    }

    #[test]
    fn snapshot_is_usable_only_when_filled_and_recent() {
        let now = Utc::now();
        let status = |total_urls, age_hours: Option<i64>| UrlhausStatus {
            total_urls,
            last_refreshed_at: age_hours.map(|h| now - chrono::Duration::hours(h)),
            last_error: None,
        };
        assert!(status(5, Some(0)).is_usable(now));
        assert!(status(5, Some(48)).is_usable(now));
        assert!(!status(5, Some(49)).is_usable(now));
        assert!(!status(0, Some(0)).is_usable(now), "empty list");
        assert!(!status(5, None).is_usable(now), "never refreshed");
        assert!(!status(5, Some(-24)).is_usable(now), "clock moved back");
    }

    #[test]
    fn last_error_is_kept_until_the_next_success() {
        let cache = open_test_cache();
        set_last_error(&cache, Some("offline")).expect("set");
        assert_eq!(
            status(&cache).expect("status").last_error.as_deref(),
            Some("offline")
        );
        replace_all(&cache, &[]).expect("replace");
        assert_eq!(status(&cache).expect("status").last_error, None);
        set_last_error(&cache, Some("key_rejected")).expect("set");
        set_last_error(&cache, None).expect("clear");
        assert_eq!(status(&cache).expect("status").last_error, None);
    }
}
