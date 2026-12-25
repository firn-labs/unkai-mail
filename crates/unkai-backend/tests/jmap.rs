//! JMAP mail behind the common interface: which message has which UID.

#[path = "../../unkai-jmap/tests/mock/mod.rs"]
#[allow(dead_code)]
mod mock;

use mock::Mock;
use unkai_backend::{JmapBackend, MailBackend};
use unkai_core::UnkaiError;
use unkai_jmap::JmapClient;
use unkai_store::Cache;
use unkai_store::cache::SyncState;

fn mail(subject: &str) -> String {
    format!("From: a@example.com\nSubject: {subject}\n\nbody of {subject}\n")
}

async fn backend(mock: &Mock, cache: &Cache) -> JmapBackend {
    let client = JmapClient::connect(&mock.url, "me@example.com", "secret", &[])
        .await
        .unwrap();
    JmapBackend::new(client, cache, "acc")
}

/// UIDs and subjects of the newest `limit` messages, and the sync state
/// the poll would store.
async fn sync(backend: &mut JmapBackend, cache: &Cache, limit: u32) -> Vec<(u32, String)> {
    let batch = backend.fetch_envelopes("Inbox", limit, None).await.unwrap();
    let state = SyncState {
        uidvalidity: batch.uidvalidity,
        highest_uid_seen: batch.envelopes.iter().map(|e| e.uid).max(),
        last_synced_at: None,
    };
    cache.set_sync_state("acc", "Inbox", &state).unwrap();
    batch
        .envelopes
        .into_iter()
        .map(|e| (e.uid, e.subject))
        .collect()
}

#[tokio::test]
async fn a_uid_stays_with_its_message() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    for n in 0..4 {
        let name = format!("m{n}");
        mock.server().deliver(&name, "in", n, &mail(&name));
    }
    let mut jmap = backend(&mock, &cache).await;
    let before = sync(&mut jmap, &cache, 2).await;
    assert_eq!(before[0].1, "m3");
    assert!(before[0].0 > before[1].0, "the newest has the highest");

    // Everything moves down by one, and one in the middle disappears.
    mock.server().deliver("m4", "in", 9, &mail("m4"));
    mock.server().mails.remove("m2");
    let after = sync(&mut jmap, &cache, 10).await;
    let subjects: Vec<_> = after.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(subjects, ["m4", "m3", "m1", "m0"]);
    assert_eq!(after[1], before[0]);
    // Only m4 may count as new, not the ones that were outside of the
    // window the first time.
    let new: Vec<_> = after.iter().filter(|(uid, _)| *uid > before[0].0).collect();
    assert_eq!(new.len(), 1);

    let mut listed = jmap.list_all_uids("Inbox").await.unwrap();
    listed.sort_by(|a, b| b.cmp(a));
    assert_eq!(
        listed,
        after.iter().map(|(uid, _)| *uid).collect::<Vec<_>>()
    );

    let gone = jmap.fetch_message("Inbox", before[1].0, "acc").await;
    assert!(matches!(gone, Err(UnkaiError::MessageGone)));
}

#[tokio::test]
async fn messages_open_with_their_attachments_wherever_they_are() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    let raw = "From: a@example.com\nSubject: old\nMIME-Version: 1.0\n\
        Content-Type: multipart/mixed; boundary=m\n\n\
        --m\nContent-Type: text/plain\n\nhello\n\
        --m\nContent-Type: application/pdf; name=a.pdf\n\
        Content-Disposition: attachment; filename=a.pdf\n\
        Content-Transfer-Encoding: base64\n\nJVBERg==\n--m--\n";
    mock.server().deliver("old", "in", 0, raw);
    let mut jmap = backend(&mock, &cache).await;
    let uid = sync(&mut jmap, &cache, 50).await[0].0;
    // More than the 200 the lookup was once limited to.
    for n in 1..300 {
        let name = format!("m{n}");
        mock.server().deliver(&name, "in", n, &mail(&name));
    }
    sync(&mut jmap, &cache, 50).await;

    let (email, raw) = jmap
        .fetch_message_with_raw("Inbox", uid, "acc")
        .await
        .unwrap();
    assert_eq!(email.subject, "old");
    assert_eq!(email.id, format!("Inbox:{uid}"));
    assert_eq!(email.attachments[0].filename, "a.pdf");
    assert!(raw.is_some());
    let part = email.attachments[0].part_id;
    let bytes = jmap.fetch_attachment("Inbox", uid, part).await.unwrap();
    assert_eq!(bytes, b"%PDF");
}

#[tokio::test]
async fn protected_mail_is_recognised() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    for (n, (kind, protocol)) in [("encrypted", "pgp-encrypted"), ("signed", "pgp-signature")]
        .into_iter()
        .enumerate()
    {
        let raw = format!(
            "Subject: {kind}\nContent-Type: multipart/{kind}; \
             protocol=\"application/{protocol}\"; boundary=b\n\n\
             --b\nContent-Type: application/octet-stream\n\nx\n--b--\n"
        );
        mock.server().deliver(kind, "in", n as u32, &raw);
    }
    let mut jmap = backend(&mock, &cache).await;
    for (uid, kind) in sync(&mut jmap, &cache, 50).await {
        let email = jmap.fetch_message("Inbox", uid, "acc").await.unwrap();
        assert_eq!(email.protection, Some(kind));
    }
}

#[tokio::test]
async fn flags_go_both_ways() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    mock.server().deliver("m", "in", 0, &mail("m"));
    let mut jmap = backend(&mock, &cache).await;
    let uid = sync(&mut jmap, &cache, 50).await[0].0;
    jmap.set_read("Inbox", uid, true).await.unwrap();
    jmap.mark_as_answered("Inbox", uid).await.unwrap();
    let flags = jmap.fetch_flags("Inbox", &[uid, 999]).await.unwrap();
    assert_eq!(flags.len(), 1);
    assert_eq!(flags[0].uid, uid);
    assert!(flags[0].is_read && flags[0].is_answered && !flags[0].is_starred);
}

#[tokio::test]
async fn uids_from_an_imap_time_are_not_used() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    mock.server().deliver("m", "in", 0, &mail("m"));
    let mut jmap = backend(&mock, &cache).await;
    let uid = sync(&mut jmap, &cache, 50).await[0].0;
    let imap = SyncState {
        uidvalidity: Some(1),
        highest_uid_seen: Some(uid),
        last_synced_at: None,
    };
    cache.set_sync_state("acc", "Inbox", &imap).unwrap();
    let result = jmap.set_read("Inbox", uid, true).await;
    assert!(matches!(result, Err(UnkaiError::Protocol(_))));
    assert_eq!(mock.server().count("Email/set"), 0);
}

#[tokio::test]
async fn an_unanswered_list_is_not_an_empty_folder() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    let mut jmap = backend(&mock, &cache).await;
    assert!(jmap.list_all_uids("Inbox").await.unwrap().is_empty());
    mock.server().broken = vec!["Email/query"];
    assert!(jmap.list_all_uids("Inbox").await.is_err());
}
