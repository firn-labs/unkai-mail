//! DNS SRV-based autoconfiguration (RFC 6186).
//!
//! Some providers don't host an autoconfig XML but do publish SRV
//! records like:
//!
//! ```text
//! _imaps._tcp.example.com. 3600 IN SRV 0 1 993 imap.example.com.
//! _submission._tcp.example.com. 3600 IN SRV 0 1 587 smtp.example.com.
//! ```
//!
//! We probe in priority order: implicit-TLS first (`_imaps`,
//! `_submissions`), STARTTLS second (`_imap`, `_submission`). The
//! first record set that gives us an IMAP+SMTP pair wins.

use std::cmp::Reverse;
use std::time::Duration;

use hickory_resolver::TokioResolver;
use hickory_resolver::proto::rr::RData;
use tracing::debug;

use crate::{DiscoveredAccount, DiscoveryError, DiscoverySource};

/// Resolve SRV records for the given mail domain. Returns the first
/// (IMAP, SMTP) pair we manage to put together; `Err(NotFound)` if
/// no usable records exist.
pub async fn discover(domain: &str) -> Result<DiscoveredAccount, DiscoveryError> {
    let resolver = resolver()?;

    let (imap_tls, smtp_tls, imap_starttls, smtp_starttls) = tokio::join!(
        lookup_first_srv(&resolver, "_imaps._tcp", domain),
        lookup_first_srv(&resolver, "_submissions._tcp", domain),
        lookup_first_srv(&resolver, "_imap._tcp", domain),
        lookup_first_srv(&resolver, "_submission._tcp", domain),
    );
    // Implicit TLS first.
    let imap = imap_tls
        .map(|server| (server, true))
        .or(imap_starttls.map(with_tls_of(993)));
    let smtp = smtp_tls
        .map(|server| (server, true))
        .or(smtp_starttls.map(with_tls_of(465)));
    let (Some((imap, imap_tls)), Some((smtp, smtp_tls))) = (imap, smtp) else {
        return Err(DiscoveryError::NotFound);
    };
    debug!("SRV: imap={imap:?} smtp={smtp:?}");
    Ok(DiscoveredAccount {
        confirm: !is_inside(&imap.host, domain) || !is_inside(&smtp.host, domain),
        imap_host: imap.host,
        imap_port: imap.port,
        imap_tls,
        smtp_host: smtp.host,
        smtp_port: smtp.port,
        smtp_tls,
        source: DiscoverySource::Srv,
    })
}

/// The JMAP server a mail domain names (RFC 8620, 2.2).
pub(crate) async fn jmap(domain: &str) -> Result<SrvEndpoint, DiscoveryError> {
    lookup_first_srv(&resolver()?, "_jmap._tcp", domain)
        .await
        .ok_or(DiscoveryError::NotFound)
}

fn resolver() -> Result<TokioResolver, DiscoveryError> {
    // The DNS servers of this computer: the mail domain is nobody else's
    // business. `ResolverConfig::default()` has no servers at all.
    let mut builder = TokioResolver::builder_tokio()
        .map_err(|e| DiscoveryError::Network(format!("no DNS configuration: {e}")))?;
    // Default DNS timeout is 5s per attempt × 2 attempts = 10s — too
    // long when the wizard is waiting on us. Cap it at 4s total.
    builder.options_mut().timeout = Duration::from_secs(2);
    builder.options_mut().attempts = 2;

    builder
        .build()
        .map_err(|e| DiscoveryError::Network(format!("DNS resolver init failed: {e}")))
}

/// The STARTTLS records can name the port with implicit TLS too.
fn with_tls_of(tls_port: u16) -> impl Fn(SrvEndpoint) -> (SrvEndpoint, bool) {
    move |server| {
        let tls = server.port == tls_port;
        (server, tls)
    }
}

/// Whether `host` is the mail domain or below it.
pub(crate) fn is_inside(host: &str, domain: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host.strip_suffix(domain)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

#[derive(Debug, Clone)]
pub(crate) struct SrvEndpoint {
    pub host: String,
    pub port: u16,
}

/// Look up `<service>.<domain>` and return the host and port of the
/// record to try first. RFC 2782 picks at random by weight, to spread the
/// load. One fixed answer is better here: the user sees and can change it.
async fn lookup_first_srv(
    resolver: &TokioResolver,
    service: &str,
    domain: &str,
) -> Option<SrvEndpoint> {
    let name = format!("{service}.{domain}.");
    match resolver.srv_lookup(&name).await {
        Ok(lookup) => {
            let mut best: Option<(Preference, SrvEndpoint)> = None;
            for record in lookup.answers() {
                let RData::SRV(ref srv) = record.data else {
                    continue;
                };
                let host = srv.target.to_ascii().trim_end_matches('.').to_string();
                if host.is_empty() {
                    continue;
                }
                let candidate = SrvEndpoint {
                    host,
                    port: srv.port,
                };
                let key = preference(srv.priority, srv.weight);
                if best.as_ref().is_none_or(|(known, _)| key < *known) {
                    best = Some((key, candidate));
                }
            }
            best.map(|(_, endpoint)| endpoint)
        }
        Err(e) => {
            debug!("SRV lookup '{name}' failed: {e}");
            None
        }
    }
}

/// Sorts SRV records, the best one first.
type Preference = (u16, Reverse<u16>);

/// The lowest priority wins, then the highest weight.
fn preference(priority: u16, weight: u16) -> Preference {
    (priority, Reverse(weight))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_weight_decides_between_equal_priorities() {
        assert!(preference(0, 1) < preference(1, 100));
        assert!(preference(0, 100) < preference(0, 1));
    }

    #[test]
    fn only_hosts_of_the_domain_are_inside() {
        assert!(is_inside("example.com", "example.com"));
        assert!(is_inside("IMAP.Example.com", "example.com"));
        assert!(!is_inside("imap.badexample.com", "example.com"));
        assert!(!is_inside("example.com.evil.net", "example.com"));
    }

    /// Asks the real DNS: `cargo test -p unkai-discovery -- --ignored`.
    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn finds_published_records() {
        let found = discover("fastmail.com").await.expect("records");
        assert_eq!((found.imap_port, found.imap_tls), (993, true));
    }
}
