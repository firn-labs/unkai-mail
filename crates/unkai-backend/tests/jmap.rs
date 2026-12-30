//! JMAP mail behind the common interface: which message has which UID.

#[path = "../../unkai-jmap/tests/mock/mod.rs"]
#[allow(dead_code)]
mod mock;

use mock::Mock;
use unkai_backend::{JmapBackend, MailBackend, find_by_message_id, search_folders, search_start};
use unkai_core::UnkaiError;
use unkai_core::search::MailQuery;
use unkai_jmap::{JmapClient, LoginScheme};
use unkai_store::Cache;
use unkai_store::cache::SyncState;

fn mail(subject: &str) -> String {
    format!("From: a@example.com\nSubject: {subject}\n\nbody of {subject}\n")
}

async fn backend(mock: &Mock, cache: &Cache) -> JmapBackend {
    let login = LoginScheme::Basic;
    let client = JmapClient::connect(&mock.url, "me@example.com", "secret", login, &[])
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
    assert_eq!(jmap.list_unread_uids("Inbox").await.unwrap(), [uid]);
    jmap.set_read("Inbox", uid, true).await.unwrap();
    assert!(jmap.list_unread_uids("Inbox").await.unwrap().is_empty());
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

/// Subjects of a page of older mail, and where the next one starts.
async fn older(jmap: &mut JmapBackend, before: u32, limit: u32) -> (Vec<String>, u32) {
    let page = jmap
        .fetch_older_envelopes("Inbox", before, limit)
        .await
        .unwrap();
    let subjects = page.envelopes.into_iter().map(|e| e.subject).collect();
    (subjects, page.next_before_uid)
}

#[tokio::test]
async fn older_mail_comes_page_by_page() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    for n in 0..9 {
        let name = format!("m{n}");
        mock.server().deliver(&name, "in", n, &mail(&name));
    }
    let mut jmap = backend(&mock, &cache).await;
    let lowest = sync(&mut jmap, &cache, 2).await[1].0;
    // A whole page of messages that disappeared.
    for gone in ["m6", "m5", "m4"] {
        mock.server().mails.remove(gone);
    }
    let (page, next) = older(&mut jmap, lowest, 3).await;
    assert_eq!(page, ["m3", "m2", "m1"]);
    let (page, next) = older(&mut jmap, next, 3).await;
    assert_eq!((page, next), (vec!["m0".to_string()], 1));

    // From the top, in a folder nobody opened before.
    let cache = Cache::open_in_memory().unwrap();
    let mut jmap = backend(&mock, &cache).await;
    let (page, _) = older(&mut jmap, u32::MAX, 2).await;
    assert_eq!(page, ["m8", "m7"]);
}

#[tokio::test]
async fn moved_mail_shows_up_even_if_it_is_old() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    for n in 1..5 {
        let name = format!("m{n}");
        mock.server().deliver(&name, "in", n, &mail(&name));
    }
    mock.server().deliver("old", "work", 0, &mail("old"));
    let mut jmap = backend(&mock, &cache).await;
    let before = sync(&mut jmap, &cache, 2).await;
    let old = jmap.fetch_envelopes("Inbox/Work", 9, None).await.unwrap();
    let uid = old.envelopes[0].uid;

    jmap.move_message("Inbox/Work", uid, "Inbox").await.unwrap();
    assert!(mock.server().mails["old"].is_only_in("in"));
    let again = jmap.move_message("Inbox/Work", uid, "Inbox").await;
    assert!(matches!(again, Err(UnkaiError::MessageGone)));

    let new = jmap
        .fetch_envelopes("Inbox", 2, Some(before[0].0))
        .await
        .unwrap();
    assert_eq!(new.envelopes[0].subject, "old");
    assert_eq!(new.envelopes.len(), 3);

    // Another program moves one here.  The listing finds it.
    mock.server().deliver("other", "in", 0, &mail("other"));
    jmap.list_all_uids("Inbox").await.unwrap();
    let new = jmap
        .fetch_envelopes("Inbox", 2, Some(new.envelopes[0].uid))
        .await
        .unwrap();
    assert_eq!(new.envelopes[0].subject, "other");

    // There and back again.
    let uid = before[0].0;
    jmap.move_messages("Inbox", &[uid, 9999], "Inbox/Work")
        .await
        .unwrap();
    let there = jmap.fetch_envelopes("Inbox/Work", 9, None).await.unwrap();
    let uid = there.envelopes[0].uid;
    jmap.move_message("Inbox/Work", uid, "Inbox").await.unwrap();
    let back = jmap.fetch_envelopes("Inbox", 1, None).await.unwrap();
    assert_eq!(back.envelopes[0].subject, "m4");
    assert!(back.envelopes[0].uid > before[0].0);
}

#[tokio::test]
async fn deleting_never_touches_mail_that_was_moved_away() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    for n in 0..3 {
        let name = format!("m{n}");
        mock.server().deliver(&name, "in", n, &mail(&name));
    }
    let mut jmap = backend(&mock, &cache).await;
    let uids = sync(&mut jmap, &cache, 9).await;
    mock.server().mails.get_mut("m2").unwrap().mailboxes = ["work".to_string()].into();

    let gone = jmap.delete_message("Inbox", uids[0].0).await;
    assert!(matches!(gone, Err(UnkaiError::MessageGone)));
    jmap.delete_message("Inbox", uids[1].0).await.unwrap();
    assert_eq!(mock.server().mails.len(), 2);

    jmap.mark_all_as_read("Inbox").await.unwrap();
    assert!(mock.server().mails["m0"].keywords.contains_key("$seen"));
    assert!(mock.server().mails["m2"].keywords.is_empty());
    assert_eq!(jmap.delete_all_messages("Inbox").await.unwrap(), 1);
    assert_eq!(mock.server().mails.len(), 1);
}

#[tokio::test]
async fn a_draft_is_saved_found_and_replaced() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    let mut jmap = backend(&mock, &cache).await;
    let mut last = None;
    for n in 0..2 {
        let raw = format!("Subject: d{n}\r\nMessage-ID: <d{n}@x>\r\n\r\ntext\r\n");
        jmap.append_message("Drafts", raw.as_bytes(), &["\\Draft", "\\Seen"], None)
            .await
            .unwrap();
        if let Some(uid) = last {
            jmap.delete_message("Drafts", uid).await.unwrap();
        }
        last = jmap
            .find_uid_by_message_id("Drafts", &format!("<d{n}@x>"))
            .await
            .unwrap();
        assert!(last.is_some());
    }
    let missing = jmap.find_uid_by_message_id("Drafts", "d0@x").await;
    assert_eq!(missing.unwrap(), None);
    let known = jmap.list_message_ids("Drafts").await.unwrap();
    assert_eq!(known.into_iter().collect::<Vec<_>>(), ["d1@x"]);
    let server = mock.server();
    let draft = server.mails.values().next().unwrap();
    assert!(draft.is_only_in("drafts"));
    let keywords: Vec<_> = draft.keywords.keys().collect();
    assert_eq!(keywords, ["$draft", "$seen"]);
}

#[tokio::test]
async fn stored_mail_keeps_its_date() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    let mut jmap = backend(&mock, &cache).await;
    let received = "2020-02-03T04:05:06Z".parse().unwrap();
    jmap.append_message("Inbox", b"Subject: x\r\n\r\n", &[], Some(received))
        .await
        .unwrap();
    let batch = jmap.fetch_envelopes("Inbox", 9, None).await.unwrap();
    assert_eq!(batch.envelopes[0].date, received);
}

#[tokio::test]
async fn an_unchanged_folder_is_not_listed_again() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    for n in 0..5 {
        let name = format!("m{n}");
        mock.server().deliver(&name, "in", n, &mail(&name));
    }
    let sorted = |mut uids: Vec<u32>| {
        uids.sort_unstable();
        uids
    };
    // Every ID comes on a page of its own, so a listing takes 5 queries.
    mock.server().page_size = Some(1);
    let mut jmap = backend(&mock, &cache).await;
    let first = sorted(jmap.list_all_uids("Inbox").await.unwrap());
    assert_eq!(first.len(), 5);

    // Also after a restart.
    let mut jmap = backend(&mock, &cache).await;
    let before = mock.server().count("Email/query");
    let again = sorted(jmap.list_all_uids("Inbox").await.unwrap());
    assert_eq!(again, first);
    assert_eq!(mock.server().count("Email/query"), before + 1);

    // One gone, one new: the number of messages is the same.
    mock.server().mails.remove("m2");
    mock.server().deliver("m9", "in", 9, &mail("m9"));
    let changed = sorted(jmap.list_all_uids("Inbox").await.unwrap());
    assert_eq!(changed.len(), 5);
    assert!(!changed.contains(&first[2]) && changed[4] > first[4]);

    // Our side forgot one.
    cache
        .forget_jmap_ids("acc", "in", [&"m1".to_string()])
        .unwrap();
    let healed = jmap.list_all_uids("Inbox").await.unwrap();
    assert_eq!(healed.len(), 5);
}

#[tokio::test]
async fn a_long_list_of_unread_mail_is_only_loaded_if_it_changed() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    for n in 0..600 {
        let name = format!("m{n}");
        mock.server().deliver(&name, "in", n, &mail(&name));
    }
    let mut jmap = backend(&mock, &cache).await;
    let all = jmap.list_all_uids("Inbox").await.unwrap();
    // Three pages.
    mock.server().page_size = Some(250);
    let queries = || mock.server().count("Email/query");
    let start = queries();
    assert_eq!(jmap.list_unread_uids("Inbox").await.unwrap().len(), 600);
    assert_eq!(queries(), start + 3);
    assert_eq!(jmap.list_unread_uids("Inbox").await.unwrap().len(), 600);
    assert_eq!(queries(), start + 4, "one request finds nothing new");

    // Read on another device.
    let read = all.iter().max().unwrap();
    backend(&mock, &cache)
        .await
        .set_read("Inbox", *read, true)
        .await
        .unwrap();
    let unread = jmap.list_unread_uids("Inbox").await.unwrap();
    assert!(unread.len() == 599 && !unread.contains(read));
}

/// UIDs and subjects of one page of hits.
async fn search(
    jmap: &mut JmapBackend,
    query: &str,
    before_uid: Option<u32>,
    limit: u32,
) -> Vec<(u32, String)> {
    let query = MailQuery::parse(query);
    let hits = jmap
        .search_envelopes("Inbox", &query, before_uid, limit)
        .await
        .unwrap()
        .envelopes;
    assert!(hits.iter().all(|e| e.folder == "Inbox"));
    hits.into_iter().map(|e| (e.uid, e.subject)).collect()
}

fn subjects(hits: &[(u32, String)]) -> Vec<&str> {
    hits.iter().map(|(_, subject)| subject.as_str()).collect()
}

#[tokio::test]
async fn the_server_finds_mail_that_is_not_cached() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    for n in 0..5 {
        let name = format!("m{n}");
        mock.server().deliver(&name, "in", n, &mail(&name));
    }
    mock.server().deliver("other", "work", 9, &mail("m1"));
    let mut jmap = backend(&mock, &cache).await;
    let newest = sync(&mut jmap, &cache, 1).await[0].0;

    let hits = search(&mut jmap, "subject:m1", None, 10).await;
    assert_eq!(subjects(&hits), ["m1"], "not the one in the other folder");
    assert!(hits[0].0 < newest, "old mail must not count as new");
    let email = jmap.fetch_message("Inbox", hits[0].0, "acc").await.unwrap();
    assert_eq!(email.subject, "m1");

    jmap.set_read("Inbox", hits[0].0, true).await.unwrap();
    let hits = search(&mut jmap, "is:read \"body of\"", None, 10).await;
    assert_eq!(subjects(&hits), ["m1"]);
    assert!(search(&mut jmap, "before:2025", None, 10).await.is_empty());

    // Nothing to search for is not everything.
    let queries = mock.server().count("Email/query");
    assert!(search(&mut jmap, "in:Sent", None, 10).await.is_empty());
    assert_eq!(mock.server().count("Email/query"), queries);

    mock.server().broken = vec!["Email/query"];
    let query = MailQuery::parse("m1");
    let refused = jmap.search_envelopes("Inbox", &query, None, 10).await;
    assert!(refused.is_err());
}

#[tokio::test]
async fn pages_of_hits_have_no_gaps_and_no_repeats() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    for n in 1..6 {
        let name = format!("m{n}");
        mock.server().deliver(&name, "in", n, &mail(&name));
    }
    let mut jmap = backend(&mock, &cache).await;
    sync(&mut jmap, &cache, 9).await;
    // The oldest message, but the last to arrive in this folder.
    mock.server().deliver("moved", "in", 0, &mail("moved"));
    // The server hands out less than we ask for.
    mock.server().page_size = Some(2);

    let mut found = Vec::new();
    let mut before = None;
    loop {
        let page = search(&mut jmap, "body", before, 4).await;
        let Some((lowest, _)) = page.last() else {
            break;
        };
        before = Some(*lowest);
        found.extend(page);
    }
    assert_eq!(subjects(&found), ["moved", "m5", "m4", "m3", "m2", "m1"]);
}

#[tokio::test]
async fn all_folders_are_searched_as_one() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    // More in one folder than it is asked for at once.
    for n in 0..130 {
        let mailbox = if n < 70 {
            "in"
        } else {
            ["in", "work", "sent"][n % 3]
        };
        let name = format!("m{n:03}");
        mock.server()
            .deliver(&name, mailbox, n as u32, &mail(&name));
    }
    mock.server()
        .deliver("hidden", "work", 500, "Subject: x\n\nno\n");
    let mut jmap = backend(&mock, &cache).await;
    let mut folders = jmap.list_folders().await.unwrap();
    // The mock has two that are inside each other.
    folders.retain(|f| ["INBOX", "INBOX/Work", "Sent", "Drafts"].contains(&f.name.as_str()));
    let query = MailQuery::parse("body");

    for limit in [1000, 60, 7] {
        let mut positions = search_start(&query, None, &folders);
        assert_eq!(positions.len(), 4);
        let mut found = Vec::new();
        loop {
            let page = search_folders(&mut jmap, &query, positions, limit)
                .await
                .unwrap();
            assert!(page.envelopes.len() <= limit as usize);
            assert!(page.failed_folders.is_empty());
            found.extend(page.envelopes);
            positions = page.next;
            if positions.is_empty() {
                break;
            }
        }
        let found: Vec<_> = found.into_iter().map(|e| e.subject).collect();
        let expected: Vec<_> = (0..130).rev().map(|n| format!("m{n:03}")).collect();
        assert_eq!(found, expected, "in order, limit {limit}");
    }
}

#[tokio::test]
async fn mail_that_is_not_cached_is_found_and_marked_as_answered() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    let raw = |id: &str| format!("From: a@example.com\nMessage-ID: <{id}>\n\nhi\n");
    mock.server().deliver("other", "in", 1, &raw("other@x"));
    mock.server().deliver("wanted", "work", 0, &raw("wanted@x"));
    let mut jmap = backend(&mock, &cache).await;
    let mut folders = jmap.list_folders().await.unwrap();
    folders.retain(|f| ["INBOX", "INBOX/Work", "Sent", "Drafts"].contains(&f.name.as_str()));

    let found = find_by_message_id(&mut jmap, &folders, "wanted@x").await;
    let (folder, uid) = found.unwrap().unwrap();
    assert_eq!(folder, "INBOX/Work");
    jmap.mark_as_answered(&folder, uid).await.unwrap();
    let batch = jmap.fetch_envelopes(&folder, 10, None).await.unwrap();
    assert!(batch.envelopes[0].is_answered);

    let missing = find_by_message_id(&mut jmap, &folders, "nobody@x").await;
    assert_eq!(missing.unwrap(), None);
}

#[tokio::test]
async fn a_folder_that_fails_does_not_stop_the_others() {
    let mock = Mock::start().await;
    let cache = Cache::open_in_memory().unwrap();
    mock.server().deliver("m", "in", 0, &mail("m"));
    let mut jmap = backend(&mock, &cache).await;
    let query = MailQuery::parse("body");
    let position = |folder: &str| unkai_backend::SearchPosition {
        folder: folder.into(),
        before_uid: None,
    };

    let both = vec![position("Deleted meanwhile"), position("Inbox")];
    let page = search_folders(&mut jmap, &query, both, 10).await.unwrap();
    assert_eq!(page.envelopes.len(), 1);
    assert_eq!(page.failed_folders, ["Deleted meanwhile"]);
    assert!(page.next.is_empty());

    mock.server().broken = vec!["Email/query"];
    let refused = vec![position("Inbox"), position("Sent")];
    assert!(
        search_folders(&mut jmap, &query, refused, 10)
            .await
            .is_err()
    );
}
