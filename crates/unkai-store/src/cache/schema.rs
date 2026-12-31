//! Database schema and migrations for the local mail cache.
//!
//! # How migrations work
//!
//! The `MIGRATIONS` array is an ordered list of SQL blocks. Each entry is
//! one "version" of the schema; applying entry `N` moves the database from
//! version `N` to version `N+1`. The `schema_version` table stores the
//! current version as a single integer row.
//!
//! On startup we read `schema_version`, then run every migration whose
//! index is `>=` the current version. Each migration runs inside a
//! transaction so a failure leaves the DB untouched.
//!
//! # Why hand-rolled instead of a crate
//!
//! A project this size has a handful of migrations over its lifetime.
//! A crate like `refinery` or `rusqlite_migration` is fine, but brings
//! its own opinions; keeping the list right here is easier to reason
//! about while we're still exploring the schema. We can swap to a
//! migration crate later without disruption.
//!
//! # Adding a new migration
//!
//! **Only ever append** — never edit an existing entry, since users will
//! have the old one applied. Bump the schema by pushing another `&str`
//! onto `MIGRATIONS`. Keep each migration self-contained (all statements
//! needed to move from version N → N+1).

use rusqlite::Connection;

use crate::cache::CacheError;

/// Ordered migration scripts. Index `i` migrates schema version `i` → `i+1`.
///
/// The initial migration sets up the whole cache schema:
///
/// - `folders`: one row per mailbox per account (mirrors IMAP LIST output).
///   Primary key is `(account_id, name)` so a folder name is unique per
///   account but two accounts can both have an "INBOX".
///
/// - `messages`: envelope-level metadata — the light-weight fields shown
///   in the mail list. `uid` alone is not unique across folders (IMAP UIDs
///   are scoped per folder), so the natural key is `(account_id, folder, uid)`.
///   `internal_date` is indexed descending because the mail list view sorts
///   newest-first, which is the hot query path.
///
/// - `message_bodies`: the heavy fields (plain text, HTML, size) kept in a
///   separate table so envelope scans never drag MIME blobs through the
///   page cache. 1:1 with `messages`, same composite key, `ON DELETE CASCADE`.
///
/// - `folder_sync_state`: per-folder IMAP sync bookmarks. `uidvalidity` from
///   the server tells us whether our cached UIDs are still valid — if the
///   server returns a new value, everything for that folder must be wiped
///   and re-fetched. `highest_uid_seen` lets us do incremental syncs with
///   `UID FETCH highest+1:*`.
const MIGRATIONS: &[&str] = &[
    // ─────────────────────────────────────────────────────────────
    // v0 → v1: initial schema
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE folders (
        account_id     TEXT NOT NULL,
        name           TEXT NOT NULL,
        delimiter      TEXT,
        attributes     TEXT NOT NULL DEFAULT '[]',  -- JSON array of IMAP flags
        unread_count   INTEGER,
        PRIMARY KEY (account_id, name)
    );

    CREATE TABLE messages (
        account_id     TEXT    NOT NULL,
        folder         TEXT    NOT NULL,
        uid            INTEGER NOT NULL,
        from_addr      TEXT    NOT NULL DEFAULT '',
        subject        TEXT    NOT NULL DEFAULT '',
        internal_date  INTEGER NOT NULL,  -- unix epoch seconds
        is_read        INTEGER NOT NULL DEFAULT 0,
        is_starred     INTEGER NOT NULL DEFAULT 0,
        cached_at      INTEGER NOT NULL,  -- unix epoch seconds
        PRIMARY KEY (account_id, folder, uid)
    );

    -- Hot path: "newest 50 in this folder" — composite index ordered
    -- descending on internal_date so SQLite can satisfy the query
    -- with an index scan, no sort needed.
    CREATE INDEX messages_by_folder_date
        ON messages (account_id, folder, internal_date DESC);

    CREATE TABLE message_bodies (
        account_id       TEXT    NOT NULL,
        folder           TEXT    NOT NULL,
        uid              INTEGER NOT NULL,
        body_text        TEXT,
        body_html        TEXT,
        has_attachments  INTEGER NOT NULL DEFAULT 0,
        raw_size         INTEGER,
        cached_at        INTEGER NOT NULL,
        PRIMARY KEY (account_id, folder, uid),
        FOREIGN KEY (account_id, folder, uid)
            REFERENCES messages (account_id, folder, uid)
            ON DELETE CASCADE
    );

    CREATE TABLE folder_sync_state (
        account_id        TEXT    NOT NULL,
        folder            TEXT    NOT NULL,
        uidvalidity       INTEGER,
        highest_uid_seen  INTEGER,
        last_synced_at    INTEGER,
        PRIMARY KEY (account_id, folder)
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v1 → v2: cache recipient headers so MailView can render from
    // the cache alone (no network round-trip on reopen).
    //
    // Stored as JSON-encoded arrays. IMAP address lists can get
    // genuinely weird (groups, nested comments, encoded words) so
    // a text blob is safer than trying to model rows per address —
    // and recipients are a display-only field for now, never
    // queried on.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE message_bodies ADD COLUMN to_addrs TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE message_bodies ADD COLUMN cc_addrs TEXT NOT NULL DEFAULT '[]';
    "#,
    // ─────────────────────────────────────────────────────────────
    // v2 → v3: CardDAV contacts cache.
    //
    // - `contacts`: one row per vCard. Keyed by app-side `id`
    //   (`{nc_id}::{vcard_uid}`) so the UI has a single string handle,
    //   plus the natural `(nextcloud_account_id, addressbook, vcard_uid)`
    //   triple as a UNIQUE constraint to keep imports idempotent.
    //   `vcard_raw` is kept so we can re-extract fields if the model
    //   evolves without re-syncing every contact from the server.
    //
    // - `addressbook_sync_state`: per-collection bookmark for RFC 6578
    //   sync-collection. `sync_token` is what the server gave us last;
    //   we send it back to ask "what changed since". `ctag` is the
    //   pre-RFC-6578 cheap-check for "did anything change at all" —
    //   Nextcloud exposes both, we use ctag as the early-out and the
    //   sync token to enumerate the actual delta.
    //
    // Indexes:
    //   - display_name COLLATE NOCASE for the autocomplete LIKE scan
    //   - (nc_id, addressbook) for the per-addressbook sync upserts
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE contacts (
        id                    TEXT PRIMARY KEY,
        nextcloud_account_id  TEXT NOT NULL,
        addressbook           TEXT NOT NULL,
        vcard_uid             TEXT NOT NULL,
        href                  TEXT NOT NULL,
        etag                  TEXT NOT NULL,
        display_name          TEXT NOT NULL DEFAULT '',
        emails_json           TEXT NOT NULL DEFAULT '[]',
        phones_json           TEXT NOT NULL DEFAULT '[]',
        organization          TEXT,
        photo_mime            TEXT,
        photo_data            BLOB,
        vcard_raw             TEXT NOT NULL,
        cached_at             INTEGER NOT NULL,
        UNIQUE (nextcloud_account_id, addressbook, vcard_uid)
    );

    CREATE INDEX contacts_by_display_name
        ON contacts (display_name COLLATE NOCASE);

    CREATE INDEX contacts_by_addressbook
        ON contacts (nextcloud_account_id, addressbook);

    CREATE TABLE addressbook_sync_state (
        nextcloud_account_id  TEXT NOT NULL,
        addressbook           TEXT NOT NULL,
        display_name          TEXT,
        sync_token            TEXT,
        ctag                  TEXT,
        last_synced_at        INTEGER,
        PRIMARY KEY (nextcloud_account_id, addressbook)
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v3 → v4: full-text search index for emails (Issue #15).
    //
    // FTS5 virtual table acting as a *contentless external-content*
    // index over `messages` joined with `message_bodies`. We use the
    // `content=''` (contentless) form and write index rows explicitly
    // via triggers so the indexed columns can come from two tables.
    //
    // Tokenizer:
    //   - `unicode61`  — Unicode-aware word splitter, handles UTF-8
    //     correctly for international names and subjects.
    //   - `remove_diacritics 2` — matches "müller" when searching
    //     "muller" (the common mail-client behaviour).
    //   - `porter` over unicode61 — stems English word endings so
    //     "invoices" matches "invoice". For non-English mail this
    //     is a no-op, which is fine.
    //
    // `rowid` is a synthetic row index — we keep an inverse lookup
    // via (account_id, folder, uid) stored on the row so we can map
    // FTS hits back to real messages.
    //
    // Triggers keep the index in lockstep with `messages` /
    // `message_bodies` so the app never has to remember to re-index.
    // Because FTS5 rows reference message data we guard deletes too.
    //
    // `search_meta` holds the lookup triple for each rowid — FTS5's
    // own rowid is the join key. We use INTEGER PRIMARY KEY so that
    // INSERT returns a stable autoincrementing rowid we can feed to
    // the FTS5 index.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE search_meta (
        rowid        INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id   TEXT NOT NULL,
        folder       TEXT NOT NULL,
        uid          INTEGER NOT NULL,
        UNIQUE (account_id, folder, uid)
    );

    CREATE VIRTUAL TABLE search_index USING fts5(
        subject,
        from_addr,
        to_addrs,
        cc_addrs,
        body,
        tokenize = 'porter unicode61 remove_diacritics 2'
    );

    -- Keep search_meta row in sync with messages lifecycle.
    CREATE TRIGGER search_meta_insert
    AFTER INSERT ON messages
    BEGIN
        INSERT OR IGNORE INTO search_meta (account_id, folder, uid)
        VALUES (NEW.account_id, NEW.folder, NEW.uid);
    END;

    CREATE TRIGGER search_meta_delete
    AFTER DELETE ON messages
    BEGIN
        DELETE FROM search_index
        WHERE rowid = (
            SELECT rowid FROM search_meta
            WHERE account_id = OLD.account_id
              AND folder = OLD.folder
              AND uid = OLD.uid
        );
        DELETE FROM search_meta
        WHERE account_id = OLD.account_id
          AND folder = OLD.folder
          AND uid = OLD.uid;
    END;

    -- Index the envelope fields as soon as the message row lands.
    -- Body columns are empty until a message_bodies row joins.
    CREATE TRIGGER search_index_envelope_insert
    AFTER INSERT ON messages
    BEGIN
        INSERT INTO search_index (rowid, subject, from_addr, to_addrs, cc_addrs, body)
        VALUES (
            (SELECT rowid FROM search_meta
             WHERE account_id = NEW.account_id
               AND folder = NEW.folder
               AND uid = NEW.uid),
            NEW.subject, NEW.from_addr, '', '', ''
        );
    END;

    CREATE TRIGGER search_index_envelope_update
    AFTER UPDATE OF subject, from_addr ON messages
    BEGIN
        UPDATE search_index
        SET subject = NEW.subject,
            from_addr = NEW.from_addr
        WHERE rowid = (
            SELECT rowid FROM search_meta
            WHERE account_id = NEW.account_id
              AND folder = NEW.folder
              AND uid = NEW.uid
        );
    END;

    -- When the body lands (or gets refreshed) splice in the heavy
    -- columns. We intentionally concat plain text only; HTML would
    -- pollute the index with tag noise and full-text mail search
    -- conventionally ignores markup.
    CREATE TRIGGER search_index_body_upsert
    AFTER INSERT ON message_bodies
    BEGIN
        UPDATE search_index
        SET to_addrs = NEW.to_addrs,
            cc_addrs = NEW.cc_addrs,
            body     = COALESCE(NEW.body_text, '')
        WHERE rowid = (
            SELECT rowid FROM search_meta
            WHERE account_id = NEW.account_id
              AND folder = NEW.folder
              AND uid = NEW.uid
        );
    END;

    CREATE TRIGGER search_index_body_update
    AFTER UPDATE ON message_bodies
    BEGIN
        UPDATE search_index
        SET to_addrs = NEW.to_addrs,
            cc_addrs = NEW.cc_addrs,
            body     = COALESCE(NEW.body_text, '')
        WHERE rowid = (
            SELECT rowid FROM search_meta
            WHERE account_id = NEW.account_id
              AND folder = NEW.folder
              AND uid = NEW.uid
        );
    END;

    -- Backfill: index everything already cached from earlier versions.
    -- New installs start empty so this is a no-op.
    INSERT INTO search_meta (account_id, folder, uid)
    SELECT account_id, folder, uid FROM messages;

    INSERT INTO search_index (rowid, subject, from_addr, to_addrs, cc_addrs, body)
    SELECT
        sm.rowid,
        m.subject,
        m.from_addr,
        COALESCE(b.to_addrs, ''),
        COALESCE(b.cc_addrs, ''),
        COALESCE(b.body_text, '')
    FROM search_meta sm
    INNER JOIN messages m
        ON m.account_id = sm.account_id
        AND m.folder = sm.folder
        AND m.uid = sm.uid
    LEFT JOIN message_bodies b
        ON b.account_id = sm.account_id
        AND b.folder = sm.folder
        AND b.uid = sm.uid;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v4 → v5: CalDAV calendars + events cache (Issue #47).
    //
    // - `calendars`: one row per remote calendar. Keyed by app-side
    //   `id` (`{nc_id}::{path}`) so events can reference a single
    //   stable string; the natural `(nextcloud_account_id, path)` is
    //   also UNIQUE so a server-side rename stays idempotent.
    //   `sync_token` lives here — it's the RFC 6578 bookmark that
    //   makes every app-restart's first sync an incremental delta
    //   instead of a full re-fetch. `ctag` is the cheaper-than-
    //   sync-collection "did anything change at all" pre-check.
    //
    // - `calendar_events`: one row per VEVENT. A single href on the
    //   server can carry a master plus recurrence-id overrides; each
    //   of those lands as its own row sharing `(calendar_id, uid)`
    //   but distinguished by `recurrence_id` (NULL for the master,
    //   epoch seconds for an override). FK to `calendars` with
    //   CASCADE so deleting a calendar wipes its events in one go.
    //   `ics_raw` is kept so future model changes (and the
    //   recurrence expander in `unkai_caldav::expand`) can
    //   re-extract from the cached blob without re-syncing.
    //
    // Indexes:
    //   - `calendar_events_by_start` on `(calendar_id, start_utc)`
    //     so the sidebar "next N events in this window" query can be
    //     satisfied by a single index range scan, no sort.
    //   - `calendar_events_by_href` on `(calendar_id, href)` so
    //     sync-collection deletes (which come as href lists) are O(1).
    //   - `calendars_by_nc_account` so "list calendars for this
    //     Nextcloud account" is a simple index seek.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE calendars (
        id                    TEXT PRIMARY KEY,
        nextcloud_account_id  TEXT NOT NULL,
        path                  TEXT NOT NULL,
        display_name          TEXT NOT NULL DEFAULT '',
        color                 TEXT,
        ctag                  TEXT,
        sync_token            TEXT,
        last_synced_at        INTEGER,
        UNIQUE (nextcloud_account_id, path)
    );

    CREATE INDEX calendars_by_nc_account
        ON calendars (nextcloud_account_id);

    CREATE TABLE calendar_events (
        id             TEXT PRIMARY KEY,
        calendar_id    TEXT    NOT NULL,
        uid            TEXT    NOT NULL,
        href           TEXT    NOT NULL,
        etag           TEXT    NOT NULL,
        summary        TEXT    NOT NULL DEFAULT '',
        description    TEXT,
        start_utc      INTEGER NOT NULL,  -- unix epoch seconds
        end_utc        INTEGER NOT NULL,  -- unix epoch seconds
        location       TEXT,
        rrule          TEXT,
        rdate_json     TEXT    NOT NULL DEFAULT '[]',
        exdate_json    TEXT    NOT NULL DEFAULT '[]',
        -- NULL for a master (or a non-recurring event); epoch seconds
        -- of the original occurrence start for a RECURRENCE-ID override.
        recurrence_id  INTEGER,
        ics_raw        TEXT    NOT NULL,
        cached_at      INTEGER NOT NULL,
        FOREIGN KEY (calendar_id)
            REFERENCES calendars (id)
            ON DELETE CASCADE
    );

    CREATE INDEX calendar_events_by_start
        ON calendar_events (calendar_id, start_utc);

    CREATE INDEX calendar_events_by_href
        ON calendar_events (calendar_id, href);
    "#,
    // ─────────────────────────────────────────────────────────────
    // v5 → v6: cache attachment metadata for received messages.
    //
    // Before this migration the cache only remembered "does this
    // message have attachments?" as a bool. That's fine for the mail
    // list paperclip icon, but MailView now renders a proper
    // attachment list with filename / size / mime — which needs one
    // record per attachment.
    //
    // Shape: JSON-encoded `Vec<EmailAttachment>` on the
    // `message_bodies` row. We go with a blob column rather than a
    // separate table because:
    //   - Attachments never leave their message; there's no need to
    //     query across them or join from elsewhere.
    //   - We already treat `to_addrs` / `cc_addrs` the same way, so
    //     the pattern is established.
    //   - A cached `Email` deserialises straight back by feeding the
    //     text through `serde_json` — no per-attachment rehydration.
    //
    // NOT NULL with a '[]' default so older rows (written before this
    // column existed) decode to an empty list. That lines up with
    // `has_attachments = 0` on those rows.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE message_bodies
        ADD COLUMN attachments TEXT NOT NULL DEFAULT '[]';
    "#,
    // ─────────────────────────────────────────────────────────────
    // v6 → v7: extra calendar-event fields the editor exposes
    // (Issue #50).
    //
    // Adds the four fields that the new "all fields" editor edits but
    // the original sync schema only kept inside `ics_raw`:
    //
    //   - `url`            — VEVENT `URL` property.
    //   - `transparency`   — `TRANSP`, the busy/free flag.
    //   - `attendees_json` — `Vec<EventAttendee>` (CN + email + status).
    //   - `reminders_json` — `Vec<EventReminder>` (one row per VALARM).
    //
    // We could re-parse them out of `ics_raw` on every read, but the
    // expansion path runs on every UI repaint and re-parsing would
    // burn cycles for no benefit. JSON columns match the existing
    // pattern (`rdate_json`, `exdate_json`, `attachments`) and let
    // `serde_json` round-trip the whole `Vec<…>` in one call.
    //
    // NOT NULL with sensible defaults so older rows (written before
    // this column existed) decode without a separate backfill: empty
    // arrays for the lists and NULL for the singletons.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE calendar_events
        ADD COLUMN url TEXT;
    ALTER TABLE calendar_events
        ADD COLUMN transparency TEXT;
    ALTER TABLE calendar_events
        ADD COLUMN attendees_json TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE calendar_events
        ADD COLUMN reminders_json TEXT NOT NULL DEFAULT '[]';
    "#,
    // ─────────────────────────────────────────────────────────────
    // v7 → v8: move email accounts from `accounts.json` into the
    // encrypted SQLite cache (Issue #60).
    //
    // Why: accounts.json sits next to the database in the user's
    // config dir as plaintext. Moving it inside SQLCipher gives us
    // at-rest encryption for the whole account record (host names,
    // signatures, the lot) without a separate keychain entry per
    // field. It also opens the door to foreign keys from `messages`
    // onto an `account_id` once we want cascade-on-delete semantics.
    //
    // Schema mirrors the `Account` struct one-to-one. Lists / option
    // types that don't fit a column (`folder_icons`,
    // `trusted_fingerprints` once #60 lands TLS trust) are kept as
    // JSON blobs — same pattern we use elsewhere (`rdate_json`,
    // `attendees_json`, …) and lets `serde_json` round-trip the
    // whole field in one call.
    //
    // Migration of existing data is *not* part of this DDL — it
    // happens lazily in `account_store::load_accounts` on the first
    // call after the upgrade. That keeps the migration code owned
    // by the same module that knows about the JSON file format.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE accounts (
        id                TEXT PRIMARY KEY,
        display_name      TEXT NOT NULL,
        email             TEXT NOT NULL,
        imap_host         TEXT NOT NULL,
        imap_port         INTEGER NOT NULL,
        smtp_host         TEXT NOT NULL,
        smtp_port         INTEGER NOT NULL,
        use_jmap          INTEGER NOT NULL DEFAULT 0,
        jmap_url          TEXT,
        signature         TEXT,
        folder_icons_json TEXT NOT NULL DEFAULT '[]',
        -- Insertion order is the natural sort for the account
        -- switcher; SQLite assigns rowids monotonically so we read
        -- back with `ORDER BY rowid`.
        created_at        INTEGER NOT NULL
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v8 → v9: per-account TLS trust list (Issue #60).
    //
    // When the user knowingly accepts a self-signed cert during
    // account setup, we stash the cert's DER bytes here so every
    // future IMAP/SMTP connect from that account can plug it into
    // the rustls root store. The list is a JSON array of
    // `TrustedCert` records (DER, sha256 fingerprint, host, added
    // timestamp) — same JSON-blob pattern the rest of the schema
    // uses for variable-length structured fields.
    //
    // NOT NULL with `'[]'` default so older account rows decode
    // without a backfill: an empty list means "trust webpki-roots
    // only", which is the historical behaviour.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE accounts
        ADD COLUMN trusted_certs_json TEXT NOT NULL DEFAULT '[]';
    "#,
    // ─────────────────────────────────────────────────────────────
    // v9 → v10: extra contact fields (Issue #66).
    //
    // Adds the fields the new contact-card view exposes — title,
    // birthday, addresses, urls, note. We store the variable-length
    // ones (addresses, urls) as JSON blobs alongside the existing
    // `emails_json` / `phones_json` columns; the singletons get
    // their own scalar columns.
    //
    // NOT NULL with sensible empty defaults so older contact rows
    // (written before this column existed) decode straight back to
    // an empty list / NULL singleton without a separate backfill.
    // The `vcard_raw` blob still carries the source data so a future
    // re-parse can pull anything we missed.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE contacts ADD COLUMN title TEXT;
    ALTER TABLE contacts ADD COLUMN birthday TEXT;
    ALTER TABLE contacts ADD COLUMN note TEXT;
    ALTER TABLE contacts ADD COLUMN addresses_json TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE contacts ADD COLUMN urls_json TEXT NOT NULL DEFAULT '[]';
    "#,
    // ─────────────────────────────────────────────────────────────
    // v10 → v11: per-folder icon overrides on the account record.
    //
    // Backs the Sidebar's right-click → Change icon flow. Stored as
    // a JSON blob keyed by the full folder path (same convention as
    // `folder_icons_json` — the keyword-rule list that predates
    // this) so nested paths like `INBOX/Projects/2026` don't
    // collide with sibling folders that happen to share a leaf
    // name. Empty map is the historical behaviour — every folder
    // falls through to special-use detection + keyword rules + 📁.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE accounts
        ADD COLUMN folder_icon_overrides_json TEXT NOT NULL DEFAULT '{}';
    "#,
    // ─────────────────────────────────────────────────────────────
    // v11 → v12: per-calendar visibility toggle (Issue #82).
    //
    // Local-only state — never synced to the server. Drives the
    // "hide this calendar from the sidebar" checkboxes in
    // NextcloudSettings and the `hidden` filter in CalendarView.
    // Default 0 (visible) so existing calendars roll forward
    // unchanged; the toggle is opt-in per calendar.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE calendars
        ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v12 → v13: per-calendar mute toggle (two-layer visibility).
    //
    // `hidden` (Layer 1, Settings) removes a calendar from the
    // sidebar entirely. `muted` (Layer 2, sidebar swatch) keeps the
    // calendar listed in the sidebar but stops its events from
    // painting on the grid. Also local-only — never synced to the
    // server. Default 0 so existing calendars are fully visible.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE calendars
        ADD COLUMN muted INTEGER NOT NULL DEFAULT 0;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v13 → v14: persisted iMIP RSVP responses (#58).
    //
    // When the user clicks Accept / Decline / Tentative on an
    // inbound invite, we send a REPLY mail and remember the chosen
    // PARTSTAT keyed by the event's iCalendar UID. Reopening the
    // invite later (different folder, app restart, account switch)
    // shows the post-reply state instead of the fresh "Accept /
    // Decline" buttons.
    //
    // UID is the natural key — globally unique per RFC 5545 — and
    // is what pairs the inbound REQUEST with whichever REPLY we
    // sent for it. A later RSVP overwrites the previous row, so
    // changing the answer just updates `partstat` + `responded_at`.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE IF NOT EXISTS rsvp_responses (
        uid           TEXT PRIMARY KEY,
        partstat      TEXT NOT NULL,
        responded_at  INTEGER NOT NULL
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v14 → v15: cancelled-invite registry.
    //
    // When MailView opens a `METHOD:CANCEL` iMIP message, we
    // persist its iCalendar UID here.  The inbox RSVP card's
    // pre-render sync checks this table and flips the original
    // `METHOD:REQUEST` mail's card to the cancelled banner —
    // stops the user from accidentally answering an invite
    // whose meeting has since been cancelled.
    //
    // Keyed by UID since the same meeting can have a REQUEST
    // mail and a CANCEL mail in different folders / accounts;
    // both should reflect the cancellation.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE IF NOT EXISTS cancelled_invites (
        uid           TEXT PRIMARY KEY,
        cancelled_at  INTEGER NOT NULL
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v15 → v16: account UI polish (Issue #115).
    //
    // - `emoji` — optional avatar emoji shown in the IconRail in
    //   place of the initials bubble.  NULL falls back to initials.
    // - `sort_order` — display rank in the IconRail / Settings.
    //   Lower values render first; ties break on `id`.  Defaults to
    //   `0` so existing rows keep their insertion order until the
    //   user reorders.
    // - `person_name` — human's full name for the From: header,
    //   separate from `display_name` (the account label).  NULL
    //   falls back to `display_name`, preserving pre-#115 behaviour.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE accounts ADD COLUMN emoji TEXT;
    ALTER TABLE accounts ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE accounts ADD COLUMN person_name TEXT;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v16 → v17: contact groups / mailing lists (#133, #113).
    //
    // Groups live as plain vCards with `KIND:group` and `MEMBER:`
    // properties — we just need to flag them in the cache and
    // carry the member UID list alongside the regular contact
    // fields.  `group_emoji` and `group_hidden` are local-only
    // (no vCard equivalent) and only meaningful for rows where
    // `kind = 'group'`; we keep them on every contact row to
    // avoid a separate table.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE contacts ADD COLUMN kind TEXT NOT NULL DEFAULT '';
    ALTER TABLE contacts ADD COLUMN member_uids_json TEXT NOT NULL DEFAULT '[]';
    ALTER TABLE contacts ADD COLUMN group_emoji TEXT;
    ALTER TABLE contacts ADD COLUMN group_hidden INTEGER NOT NULL DEFAULT 0;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v17 → v18: CATEGORIES (Kontaktgruppen) on contacts (#133
    // redesign).  Comma-separated tags on each vCard — what NC's
    // Contacts UI calls "Kontaktgruppen" and what iOS shows as
    // Groups.  Stored as JSON so adding/removing one tag stays
    // a single column rewrite.
    //
    // Plus a `mailing_list_settings` table for per-row local
    // overlays (the per-row hide-from-autocomplete swatch on
    // the new Mailing Lists tab).  Keyed by the unified
    // mailing-list id (`cat:<name>` / `group:<id>` /
    // `team:<id>` / `list:<vcard-uid>`) so all four sources
    // share one settings table.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE contacts ADD COLUMN categories_json TEXT NOT NULL DEFAULT '[]';
    CREATE TABLE IF NOT EXISTS mailing_list_settings (
        id                       TEXT PRIMARY KEY,
        hidden_from_autocomplete INTEGER NOT NULL DEFAULT 0
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v18 → v19: per-list emoji overlay (#133 follow-up).  Local-
    // only avatar override shown in place of the source icon
    // (🏷️/📨/⚡) on the Mailing Lists tab.  NULL falls back to
    // the source icon.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE mailing_list_settings ADD COLUMN emoji TEXT;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v19 → v20: attachment-thumbnail cache (#157).
    //
    // MailView used to re-fetch every image / video attachment's
    // bytes on each open to build a 36×36 thumbnail strip.  For
    // a video that means a fresh GStreamer pipeline + canvas
    // extraction each visit; for a 5 MiB photo it's an IPC round-
    // trip + Blob construction per render.  Persist the
    // generated thumbnail (JPEG-encoded, ≤256 px on the long
    // edge) per (account, folder, uid, part_id) so repeat opens
    // skip the work entirely.
    //
    // Keyed on the same tuple MailView already addresses
    // attachments by; cascades-on-delete are not strictly
    // necessary because the IMAP UID is reused only after
    // EXPUNGE and a new fetch repopulates the row, but we lean
    // on a foreign key from `message_bodies(account_id,
    // folder, uid)` so that a message's removal also evicts
    // its previews and we don't accumulate orphans.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE IF NOT EXISTS attachment_previews (
        account_id TEXT    NOT NULL,
        folder     TEXT    NOT NULL,
        uid        INTEGER NOT NULL,
        part_id    INTEGER NOT NULL,
        mime       TEXT    NOT NULL,
        bytes      BLOB    NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (account_id, folder, uid, part_id)
    );
    CREATE INDEX IF NOT EXISTS idx_attachment_previews_msg
        ON attachment_previews(account_id, folder, uid);
    "#,
    // ─────────────────────────────────────────────────────────────
    // v20 → v21: move Nextcloud connections from
    // `<config-dir>/unkai-mail/nextcloud_accounts.json` into the
    // encrypted cache (#155).  Mirrors what #60 did for the mail
    // accounts table.
    //
    // - `id` is the stable UUID also used as the keychain account
    //   key for the app password.  Keychain entry is unchanged.
    // - `capabilities_json` is the `NextcloudCapabilities` struct
    //   serialised as JSON.  We never query into it from SQL —
    //   the UI deserialises the whole thing — so a single TEXT
    //   column is simpler than splitting each cap into its own
    //   column and re-serialising.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE IF NOT EXISTS nextcloud_accounts (
        id                 TEXT PRIMARY KEY,
        server_url         TEXT NOT NULL,
        username           TEXT NOT NULL,
        display_name       TEXT,
        capabilities_json  TEXT
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v21 → v22: optimistic-action tombstone column (#174).
    //
    // The mail-triage IPCs (`delete_message`, `move_message`,
    // `move_messages`) used to await the IMAP roundtrip before
    // returning, so the UI couldn't drop the row until the server
    // confirmed.  We now want optimistic UI: the row disappears
    // immediately and the IMAP work runs in the background.
    //
    // To keep the optimistic state consistent across folder
    // switches (where a fresh `get_envelopes` would otherwise
    // resurrect the row from the cache), each in-flight action
    // marks the cache row with a `pending_action` string before
    // the IMAP call.  Envelope-list queries filter out rows
    // where `pending_action IS NOT NULL`.  On IMAP success the
    // existing post-action cleanup already drops or moves the
    // row; on failure the IPC clears `pending_action` so the
    // row reappears in the next list pull.
    //
    // Values: `'delete'` for delete/move-to-trash, `'move:<dest>'`
    // for explicit folder moves.  Rolling our own enum-as-text
    // keeps the migration trivial — no new table, no FK pain.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE messages ADD COLUMN pending_action TEXT;
    "#,
    // ─────────────────────────────────────────────────────────────
    // vN → vN+1: URLhaus link-safety table (#165)
    //
    // Local snapshot of abuse.ch's URLhaus "online malicious URLs"
    // dump.  Refreshed every ~hour by a background task; the
    // mail-render path looks up each <a href> against this table
    // and renders a Safe / Unsafe pill next to the link.
    //
    // We store both the full URL and a derived `host` so we can
    // ask either question (exact match → "this link is on
    // URLhaus", or just-host match → "this domain has hosted
    // malware before").  v1 only renders the binary safe/unsafe
    // pill, but we keep the host index in case a future tier of
    // "caution" is wanted without another migration.
    //
    // `meta` is the small key/value table for sync state — last
    // refresh timestamp, source ETag, etc.  One row per key.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE urlhaus_urls (
        url            TEXT PRIMARY KEY,
        host           TEXT NOT NULL,
        threat         TEXT NOT NULL DEFAULT '',
        tags           TEXT NOT NULL DEFAULT '',  -- comma-separated tag list
        date_added     INTEGER NOT NULL,           -- unix epoch seconds
        last_refreshed INTEGER NOT NULL            -- unix epoch seconds
    );

    CREATE INDEX urlhaus_by_host ON urlhaus_urls (host);

    CREATE TABLE urlhaus_meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v23 → v24: Nextcloud Notes cache (#138)
    //
    // The Notes REST app exposes flat documents keyed by an integer
    // `id`, with `etag` for optimistic concurrency and `modified` as
    // a Unix timestamp.  We cache them locally so the list paints
    // instantly and edits work offline.  `category` is a vCard-
    // style path string that NC interprets as nested folders
    // (e.g. `Joplin/ProjectX` renders as a sub-folder); we store
    // it verbatim and let the UI tree-build at render time.
    //
    // `notes_sync_state` carries the high-water marks the
    // background sync uses to skip unchanged documents; it's
    // intentionally separate from the main notes table so a forced
    // re-sync only has to clear one row per account.
    r#"
    CREATE TABLE notes (
        nextcloud_account_id  TEXT NOT NULL,
        note_id               INTEGER NOT NULL,
        etag                  TEXT NOT NULL,
        modified_unix         INTEGER NOT NULL,
        title                 TEXT NOT NULL DEFAULT '',
        category              TEXT NOT NULL DEFAULT '',
        content               TEXT NOT NULL DEFAULT '',
        favorite              INTEGER NOT NULL DEFAULT 0,
        cached_at             INTEGER NOT NULL,
        PRIMARY KEY (nextcloud_account_id, note_id)
    );

    CREATE INDEX notes_by_modified
        ON notes (nextcloud_account_id, modified_unix DESC);

    CREATE INDEX notes_by_category
        ON notes (nextcloud_account_id, category);

    CREATE TABLE notes_sync_state (
        nextcloud_account_id  TEXT PRIMARY KEY,
        last_synced_at        INTEGER
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v24 → v25: per-Nextcloud-account self-signed cert trust list
    // (#253).  Mirrors `accounts.trusted_certs_json` for IMAP/SMTP
    // — JSON-serialised `Vec<TrustedCert>` so the same fingerprint
    // verifier in `unkai-core::tls` covers Nextcloud HTTPS too
    // (OCS, CalDAV, CardDAV, Notes, Talk, Files).  Defaults to the
    // empty array so existing accounts deserialise cleanly.
    r#"
    ALTER TABLE nextcloud_accounts
        ADD COLUMN trusted_certs_json TEXT NOT NULL DEFAULT '[]';
    "#,
    // ─────────────────────────────────────────────────────────────
    // v25 → v26: track which messages the user has answered so the
    // mail list can show a small reply / reply-all / meeting-reply
    // icon in front of the subject (#255).
    //
    // Two columns:
    //   * `is_answered` — mirrors the IMAP `\Answered` system flag.
    //     Refreshed on every envelope re-fetch.  `1` is enough to
    //     show a generic reply icon for messages the user
    //     answered before this feature shipped (or answered from
    //     a different client) — IMAP-canonical fallback.
    //   * `replied_kind` — Unkai-only metadata recording *how*
    //     the user replied: `'reply'`, `'reply-all'`, or
    //     `'meeting'`.  IMAP carries one boolean answered bit;
    //     the kind is something only we know, so we store it
    //     locally and never overwrite it on envelope re-fetches.
    //     `NULL` means "we didn't reply via Unkai" — fall back
    //     to `is_answered` for the icon decision.
    r#"
    ALTER TABLE messages
        ADD COLUMN is_answered INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE messages
        ADD COLUMN replied_kind TEXT;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v26 → v27: local-only Outbox folder (#276).
    //
    // Every send routes through this table first.  On a healthy
    // network the row is created and removed within the same tick
    // (the send-driven drain task handles it sub-second), so the
    // user never sees the synthetic "Outbox" folder appear.  When
    // SMTP fails (offline, timeout, server refusal), the row stays
    // and the periodic `background_sync_loop` retry sweep keeps
    // attempting on every sync tick until success or the user
    // manually deletes / edits.
    //
    // Stored fields:
    //   * `outgoing_json` — full `OutgoingEmail` for both edit
    //     (re-open in Compose) and retry (rebuild lettre Message).
    //   * `replied_to_json` — optional `RepliedToRef` so a
    //     successful retry still flips the IMAP `\Answered` flag
    //     on the original message (#255 follow-up).
    //   * `from_header` / `to_display` / `subject` — pre-computed
    //     display fields so the Outbox list view renders without
    //     re-parsing the JSON for every row.
    //   * `attempt_count` / `last_attempt_at` / `last_error` — UI
    //     status, surfaces "Why is this stuck?" inline on the row.
    //   * `skip_sent_copy` — preserved through retries so calendar
    //     machinery (RSVP REPLY, grid invites) still skips the
    //     IMAP APPEND-to-Sent on success, same as today.
    r#"
    CREATE TABLE outbox_messages (
        id              INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id      TEXT NOT NULL,
        outgoing_json   TEXT NOT NULL,
        replied_to_json TEXT,
        from_header     TEXT NOT NULL DEFAULT '',
        to_display      TEXT NOT NULL DEFAULT '',
        subject         TEXT NOT NULL DEFAULT '',
        queued_at       INTEGER NOT NULL,
        attempt_count   INTEGER NOT NULL DEFAULT 0,
        last_attempt_at INTEGER,
        last_error      TEXT,
        skip_sent_copy  INTEGER NOT NULL DEFAULT 0
    );

    CREATE INDEX outbox_by_account
        ON outbox_messages (account_id, queued_at DESC);
    "#,
    // ─────────────────────────────────────────────────────────────
    // v27 → v28: per-calendar read-only flag (#236).
    //
    // Reflects the CalDAV `current-user-privilege-set` PROPFIND
    // result.  `1` means the user only has read access
    // (typical for shared calendars where the owner granted
    // view-only access), so the EventEditor hides the Delete
    // button and removes the calendar from the new-event picker.
    // Default `0` keeps existing rows writable until the next
    // discovery cycle stamps the actual value — preserves the
    // pre-#236 happy path for servers that don't advertise the
    // prop at all.
    r#"
    ALTER TABLE calendars
        ADD COLUMN read_only INTEGER NOT NULL DEFAULT 0;
    "#,
    // v28 → v29: GEO lat/lon on calendar events (#280).
    //
    // RFC 5545 §3.8.1.6.  Populated by the EventEditor's
    // location-autocomplete pick so the inline map preview can
    // drop a pin on the canonical place; round-trips through
    // `text/calendar` so other CalDAV clients see the same
    // geocoded location.  `NULL` for events whose `LOCATION`
    // is plain text without a geocoded match — pre-#280 rows
    // start there and stay there until the user re-saves.
    r#"
    ALTER TABLE calendar_events
        ADD COLUMN latitude REAL;
    ALTER TABLE calendar_events
        ADD COLUMN longitude REAL;

    -- Local cache for Nominatim geocoding hits.  Hit by the
    -- LocationField autocomplete (#280) so the same query
    -- typed twice (or two events to the same address) doesn't
    -- spend two upstream API calls.  Keyed by the lower-cased
    -- query text + a canonical language code so a `?cafe`
    -- search and a separate `cafe ` search dedupe to one row.
    CREATE TABLE IF NOT EXISTS geocode_cache (
        query        TEXT NOT NULL,
        lang         TEXT NOT NULL DEFAULT '',
        results_json TEXT NOT NULL,
        cached_at    INTEGER NOT NULL,
        PRIMARY KEY (query, lang)
    );
    "#,
    // v29 → v30: drop the geocode-cache rows written before
    // #259 added the `address` block to `GeocodeResult` (#259).
    //
    // Pre-#259 cache rows hold a serialised result whose
    // `address` field is missing entirely (the struct didn't
    // have it yet).  When the contact form's autocomplete
    // hits one of those rows the structured-fill path sees
    // `address: None` and falls back to dumping `display_name`
    // into the street field — which is the "long string in
    // street, other fields empty" symptom.  Rather than carry a
    // cache-version column for what's purely a perf cache,
    // wipe it once on upgrade and let the next user search
    // re-populate with the new shape.
    r#"
    DELETE FROM geocode_cache;
    "#,
    // v30 → v31: RFC 5322 threading headers on cached
    // messages (#277).
    //
    // Three new columns lift the canonical headers out of the
    // raw body blob so the inbox-grouping path can `JOIN` and
    // `WHERE` on them without re-parsing per row.  All three
    // are nullable because the headers themselves are optional
    // — most messages carry a `Message-ID`, replies carry
    // `In-Reply-To`, top-of-thread mails have neither — and we
    // store empty values as `NULL` not `''` so the indexed
    // lookups stay sparse on threadless mail.
    //
    // `references_ids` holds the `References:` header's
    // ordered list of Message-IDs as JSON (same shape as the
    // existing `rdate_json` / `attendees_json` patterns) —
    // simpler than a separate join table for what's a list
    // attached to one row.
    //
    // No back-fill: existing messages keep `NULL` until the
    // user re-fetches them or new messages arrive.  The
    // bodies blob still has the raw headers, so a future PR
    // can add a one-shot back-fill walking the cache if
    // needed.
    r#"
    ALTER TABLE messages
        ADD COLUMN message_id TEXT;
    ALTER TABLE messages
        ADD COLUMN in_reply_to TEXT;
    ALTER TABLE messages
        ADD COLUMN references_ids TEXT;

    -- Index on the parent reference so the inbox-grouping path
    -- can find every reply to a given message in a single
    -- O(log n) lookup rather than scanning the table.  We
    -- index `in_reply_to` (the immediate parent) because
    -- that's what reply-bundling needs; full-thread queries
    -- walk up via `message_id` separately.
    CREATE INDEX IF NOT EXISTS idx_messages_in_reply_to
        ON messages (in_reply_to);
    CREATE INDEX IF NOT EXISTS idx_messages_message_id
        ON messages (message_id);
    "#,
    // ─────────────────────────────────────────────────────────────
    // v31 → v32: stored threading index (#334).
    //
    // The frontend used to do all the grouping work at render time
    // off `message_id` / `references_ids[0]`, and tried to bring in
    // missing thread members via an IMAP UID SEARCH at every poll.
    // Result: the conversation-count badge under-reported until the
    // user scrolled, and even after backfill the count would flicker
    // because cache reads and IMAP backfill landed at different times.
    //
    // New shape:
    //   - Every cached envelope carries a stable `thread_id` (the
    //     canonical thread key — `references_ids[0]` for replies, or
    //     the envelope's own `message_id` for the chain root, with a
    //     `solo:` fallback for envelopes that have neither).
    //   - `thread_total_count` is the number of cached members of
    //     that thread *within this folder*; maintained incrementally
    //     on upsert / remove / move so reads never have to aggregate.
    //
    // Both columns are nullable for the upgrade path — existing rows
    // start as NULL and get populated by a one-shot warm-up the
    // first time a folder is read after migration (see
    // `Cache::assign_pending_thread_ids`).  The frontend hides the
    // conversation badge while warm-up is in progress so the user
    // never sees a temporarily-wrong count.
    r#"
    ALTER TABLE messages
        ADD COLUMN thread_id TEXT;
    ALTER TABLE messages
        ADD COLUMN thread_total_count INTEGER;

    -- Grouping by thread is the hot path for the MailList view;
    -- without this index, every fetch would scan the whole folder
    -- to count members.  Composite with `(account_id, folder)`
    -- because the count is folder-scoped.
    CREATE INDEX IF NOT EXISTS idx_messages_thread
        ON messages (account_id, folder, thread_id);
    "#,
    // ─────────────────────────────────────────────────────────────
    // v32 → v33: end-to-end mail encryption metadata (#57).
    //
    // Three additions, all driven by the OpenPGP rollout:
    //
    // 1. `accounts.pgp_key_fingerprint` — hex fingerprint of the
    //    user's own private signing/decryption key for this account.
    //    The armored key bytes themselves live in the OS keychain
    //    (`unkai-mail-pgp-private-key`); this column just carries
    //    the fingerprint so the UI can display "Key 9F2A…AAAA"
    //    without unlocking the keychain on every render.  `NULL`
    //    means "no PGP key imported yet" — historical behaviour
    //    rolls forward unchanged.
    //
    // 2. `message_bodies.{protection,signature_status,signer_fingerprint}`
    //    — three nullable text columns capturing the crypto state of
    //    an inbound message at decrypt/verify time.  Populated by
    //    the IMAP / JMAP receive path (Phases 5 + 7); legacy rows
    //    stay `NULL` and the UI treats `NULL` as "plain message, no
    //    chip".  Stored as plain text strings rather than enum codes
    //    so the schema stays self-explanatory and matches the
    //    existing `replied_kind` precedent.
    //
    // 3. `pgp_public_keys` — local cache of trusted recipients'
    //    OpenPGP public keys.  Keyed by `fingerprint` (the
    //    canonical OpenPGP identifier) with a secondary index on
    //    `email` so the Compose layer can answer "do we have a key
    //    for bob@example.com?" in one indexed lookup.  `source`
    //    records where the key came from (`'vcard'` for keys
    //    auto-imported from a contact's vCard KEY property,
    //    `'manual'` for paste-in-the-key, `'inbound-message'` for
    //    autocrypt-style discovery from a signed inbound mail) so
    //    a future UI can show provenance.  No FK to anything — the
    //    trust model is "key fingerprint, period"; the email
    //    column is a hint for lookup, not a constraint.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE accounts
        ADD COLUMN pgp_key_fingerprint TEXT;

    ALTER TABLE message_bodies ADD COLUMN protection TEXT;
    ALTER TABLE message_bodies ADD COLUMN signature_status TEXT;
    ALTER TABLE message_bodies ADD COLUMN signer_fingerprint TEXT;

    CREATE TABLE pgp_public_keys (
        fingerprint   TEXT NOT NULL PRIMARY KEY,
        email         TEXT,
        armored_key   TEXT NOT NULL,
        source        TEXT NOT NULL,
        added_at      INTEGER NOT NULL
    );

    CREATE INDEX pgp_public_keys_by_email
        ON pgp_public_keys (email);
    "#,
    // ─────────────────────────────────────────────────────────────
    // Background-decrypt during sync (#341 follow-up to PR #355).
    //
    // `messages.protection` lets the envelope-fetch path stamp the
    // encryption / signature status of a message *without* waiting
    // for the body to be fetched and parsed — so the mail-list lock
    // chip appears the moment new mail arrives, not only after the
    // user opens the message once.  The body-side
    // `message_bodies.protection` stays authoritative once we've
    // decrypted (it carries the post-decrypt label
    // `"signed-and-encrypted"`); envelope reads `COALESCE` to the
    // body's value when both are present.  Legacy rows stay `NULL`
    // and continue to behave exactly as before the migration.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE messages ADD COLUMN protection TEXT;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v34 → v35: cache armored ciphertext locally (#341).
    //
    // `encrypted_raw_eml` stores the raw RFC 5322 bytes of an
    // encrypted message so subsequent decrypts (manual Decrypt
    // click, attachment download, auto-decrypt on re-open) can
    // run without going back to IMAP for `BODY.PEEK[]`.  Before
    // this column every decrypt was a fresh fetch — measurable
    // latency on slow networks and a hard fail when offline.
    //
    // `BLOB` not `TEXT` because the wire format is binary: even
    // when the inner OpenPGP packet is ASCII-armoured the
    // surrounding MIME envelope can carry non-UTF-8 bytes from
    // older transfer encodings, and SQLite TEXT enforces UTF-8.
    //
    // `NULL` means "not cached" — covers plaintext messages
    // (column irrelevant), envelope-only rows the user hasn't
    // opened yet, and rows that pre-date this migration.  All
    // three roll forward unchanged: the decrypt path falls back
    // to the IMAP fetch the same way it did before.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE message_bodies ADD COLUMN encrypted_raw_eml BLOB;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v35 → v36: Nextcloud Tasks cache (#92).
    //
    // Nextcloud Tasks stores tasks as VTODO components inside the
    // same CalDAV collections the Calendar app uses for VEVENTs.
    // We give them their own pair of tables — `task_lists` for
    // the collection metadata and `tasks` for the VTODO rows —
    // because (a) the "list of lists" sidebar wants a separate
    // ordering / colour / read-only flag from the calendar set
    // and (b) tasks have a different set of fields (status,
    // priority, due / completed) the calendar table doesn't
    // need.  Keeping the schemas independent also means a future
    // change to one model doesn't churn the other's storage.
    //
    // - `task_lists.id` is the composite `{nc_id}::{path}` so the
    //   UI can carry a single string handle the same way it does
    //   for calendars.  `sync_token` / `ctag` / `last_synced_at`
    //   live here because RFC 6578 sync is collection-scoped.
    // - `tasks` is keyed by `(task_list_id, uid)` — VTODO UIDs
    //   are globally unique per RFC 5545 but we still scope to the
    //   list to keep upserts O(log n) inside a single collection.
    //   `due_utc` / `completed_utc` / `created_utc` /
    //   `last_modified_utc` are unix epoch seconds (NULL when
    //   absent); `categories_json` carries the free-form tag list
    //   the same JSON-blob pattern other tables use; `ics_raw`
    //   keeps the source body so future model evolutions can
    //   re-extract without a re-sync.
    // - Two indexes: by-list-and-due-date for the sort the list
    //   view uses, and by-href so sync-collection's delete
    //   pass is O(1).
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE task_lists (
        id                    TEXT PRIMARY KEY,
        nextcloud_account_id  TEXT NOT NULL,
        path                  TEXT NOT NULL,
        name                  TEXT NOT NULL,
        display_name          TEXT NOT NULL DEFAULT '',
        color                 TEXT,
        read_only             INTEGER NOT NULL DEFAULT 0,
        sync_token            TEXT,
        ctag                  TEXT,
        last_synced_at        INTEGER,
        UNIQUE (nextcloud_account_id, path)
    );

    CREATE INDEX task_lists_by_nc_account
        ON task_lists (nextcloud_account_id);

    CREATE TABLE tasks (
        task_list_id        TEXT    NOT NULL,
        uid                 TEXT    NOT NULL,
        href                TEXT    NOT NULL,
        etag                TEXT    NOT NULL,
        summary             TEXT    NOT NULL DEFAULT '',
        description         TEXT,
        status              TEXT    NOT NULL DEFAULT 'NEEDS-ACTION',
        priority            INTEGER NOT NULL DEFAULT 0,
        due_utc             INTEGER,
        completed_utc       INTEGER,
        created_utc         INTEGER,
        last_modified_utc   INTEGER,
        url                 TEXT,
        categories_json     TEXT    NOT NULL DEFAULT '[]',
        ics_raw             TEXT    NOT NULL DEFAULT '',
        cached_at           INTEGER NOT NULL,
        PRIMARY KEY (task_list_id, uid),
        FOREIGN KEY (task_list_id)
            REFERENCES task_lists (id)
            ON DELETE CASCADE
    );

    CREATE INDEX tasks_by_list_due
        ON tasks (task_list_id, due_utc);

    CREATE INDEX tasks_by_href
        ON tasks (task_list_id, href);
    "#,
    // ─────────────────────────────────────────────────────────────
    // v36 → v37: per-task-list local hide toggle (#92 follow-up).
    //
    // Mirrors `calendars.hidden` (v11 → v12).  Local-only —
    // never synced to the server.  Drives the "Disable task
    // list for the UI" checkboxes in NextcloudSettings and the
    // sidebar / virtual-bucket filters in TasksView.  Default
    // 0 (visible) so existing task lists roll forward unchanged.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE task_lists
        ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v37 → v38: per-task-list mute toggle (#92 follow-up,
    // mirrors v12 → v13 for calendars).
    //
    // Layer 1 (`hidden`, v36 → v37) removes the list from the
    // TasksView sidebar entirely.  Layer 2 (`muted`, this
    // migration) keeps it in the sidebar (greyed out) but
    // suppresses its tasks from the All / Today / Overdue /
    // Completed virtual buckets — controlled via the per-row
    // colour swatch.  Default 0 so existing lists carry the
    // pre-#92 happy path forward.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE task_lists
        ADD COLUMN muted INTEGER NOT NULL DEFAULT 0;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v38 → v39: S/MIME (X.509) certificate storage (#338, chunk 2).
    //
    // The X.509 counterpart to the v32 → v33 PGP storage above.  Two
    // parts, mirroring the PGP migration's shape:
    //
    // 1. `accounts.smime_cert_fingerprint` — SHA-256 fingerprint of
    //    the user's own S/MIME certificate (colon-separated uppercase
    //    hex, the `openssl x509 -fingerprint -sha256` form).  Display-
    //    only hint that an identity exists for the account; the actual
    //    `.p12` (cert + private key) lives in the OS keychain under the
    //    `unkai-mail-smime-private-cert` service, keyed by account id.
    //    Caching the fingerprint here means the "do I have an S/MIME
    //    identity?" status read never has to crack open the keychain —
    //    exactly the trick `pgp_key_fingerprint` plays for OpenPGP.
    //
    // 2. `smime_certs` — local cache of *recipients'* (and inbound
    //    signers') X.509 leaf certificates.  Sibling table to
    //    `pgp_public_keys` rather than an extension of it, because the
    //    two key formats share no columns worth unifying: PGP stores an
    //    armored ASCII block, X.509 stores binary DER.  Keyed by
    //    `fingerprint` (the canonical X.509 identifier) with a secondary
    //    index on `email` so the Compose / receive layers can answer
    //    "do we have a cert for bob@example.com?" in one indexed lookup,
    //    the same question the PGP table answers for keys.  `der_cert` is
    //    a BLOB (not TEXT) because DER is binary — storing the canonical
    //    wire form means round-tripping through the database can't drift
    //    the fingerprint.  `source` records provenance (`'vcard'` /
    //    `'manual'` / `'inbound-message'`) identically to the PGP table.
    //    No FK to anything — the trust model is "cert fingerprint,
    //    period"; the email column is a lookup hint, not a constraint.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE accounts
        ADD COLUMN smime_cert_fingerprint TEXT;

    CREATE TABLE smime_certs (
        fingerprint   TEXT NOT NULL PRIMARY KEY,
        email         TEXT,
        der_cert      BLOB NOT NULL,
        source        TEXT NOT NULL,
        added_at      INTEGER NOT NULL
    );

    CREATE INDEX smime_certs_by_email
        ON smime_certs (email);
    "#,
    // ─────────────────────────────────────────────────────────────
    // v39 → v40: per-message pin + priority state (#414).
    //
    // Three columns on `messages`, one per new organizational state:
    //
    //   * `is_pinned` — local-only "keep at the top of the list"
    //     toggle.  No IMAP/JMAP equivalent exists, so like
    //     `replied_kind` it is never written by the envelope upsert
    //     path — only the user-action setter touches it, and a
    //     background re-fetch can't clobber it.  Default 0 so
    //     existing rows roll forward unpinned.
    //
    //   * `priority` — sender-declared priority parsed from the
    //     `X-Priority:` / `Importance:` headers at envelope-fetch
    //     time: `'high'` / `'low'`, NULL = normal.  Refreshed by
    //     the upsert path with the same COALESCE guard the
    //     threading headers use, so an older fetch path that
    //     didn't parse the headers can't wipe a value we already
    //     extracted.  NULL for pre-migration rows until the next
    //     re-fetch (or forever, for ordinary mail — the column is
    //     intentionally sparse).
    //
    //   * `priority_override` — the user's own priority choice:
    //     `'high'` / `'normal'` / `'low'`, NULL = untouched.
    //     Local-only like `is_pinned`; wins over `priority` at
    //     read time.  `'normal'` is a stored value (not NULL) so
    //     the user can explicitly downgrade a sender's "high".
    //
    // The pin-aware index mirrors `messages_by_folder_date` with
    // `is_pinned DESC` in front: the mail-list query now orders by
    // pin state first so pinned rows can never age out of the
    // newest-N window, and this index lets SQLite satisfy that
    // ordering with a plain index scan, no sort step.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE messages
        ADD COLUMN is_pinned INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE messages
        ADD COLUMN priority TEXT;
    ALTER TABLE messages
        ADD COLUMN priority_override TEXT;

    CREATE INDEX messages_by_folder_pinned_date
        ON messages (account_id, folder, is_pinned DESC, internal_date DESC);
    "#,
    // ─────────────────────────────────────────────────────────────
    // v40 → v41: separate CardDAV/CalDAV providers + local store
    // (#413).
    //
    // The `nextcloud_accounts` record generalises into "any
    // groupware source":
    //
    //   * `kind` — 'nextcloud' (default, all pre-existing rows),
    //     'dav' (a generic CardDAV/CalDAV server on some other
    //     host), or 'local' (no remote at all; contacts/calendars
    //     live only in this cache).
    //
    //   * `carddav_home` / `caldav_home` — absolute collection-home
    //     URLs for 'dav' rows, resolved once via RFC 6764
    //     well-known discovery when the source is added.  NULL for
    //     'nextcloud' rows (the home is derived from the server's
    //     `/remote.php/dav/...` layout on every sync) and for
    //     'local' rows.
    //
    // Reusing this table — rather than adding a parallel
    // `dav_accounts` one — keeps every existing sync command,
    // cache table and UI view working unchanged: they are all
    // keyed by `nextcloud_account_id`, which now simply identifies
    // any groupware source.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE nextcloud_accounts
        ADD COLUMN kind TEXT NOT NULL DEFAULT 'nextcloud';
    ALTER TABLE nextcloud_accounts
        ADD COLUMN carddav_home TEXT;
    ALTER TABLE nextcloud_accounts
        ADD COLUMN caldav_home TEXT;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v41 → v42: per-message reminders (#415).
    //
    // `reminder_at` — unix-epoch seconds at which the user asked to
    // be re-surfaced about this message.  Local-only user state with
    // no IMAP/JMAP equivalent, so — exactly like `is_pinned` /
    // `priority_override` (#414) — the envelope-upsert path never
    // writes it: only the user-action setter and the fired-reminder
    // clear touch the column.  NULL = no reminder (the
    // overwhelmingly common case), keeping the column sparse and
    // the partial index below tiny.
    //
    // Persisting the fire time here is what makes reminders survive
    // an app restart: the scanner asks "any row with reminder_at <=
    // now?" on every tick, so a reminder that elapsed while the app
    // was closed fires on the first tick after the next launch.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE messages
        ADD COLUMN reminder_at INTEGER;

    CREATE INDEX messages_by_reminder
        ON messages (reminder_at)
        WHERE reminder_at IS NOT NULL;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v42 → v43: read receipts / MDN (RFC 8098, #416).
    //
    // Two columns on `messages` for the *incoming* side:
    //
    //   * `mdn_requested_to` — the sender's
    //     `Disposition-Notification-To:` header value, i.e. "please
    //     tell me when this was read" plus the address the receipt
    //     should go to.  Header-derived like `priority`, so the
    //     full-message upsert refreshes it with the same COALESCE
    //     guard.  NULL = no receipt requested (almost all mail).
    //
    //   * `mdn_handled` — what already happened about that request:
    //     'sent' or 'declined', NULL = not yet decided.  Local-only
    //     user state exactly like `is_pinned` / `reminder_at`: no
    //     wire equivalent, the upsert paths never write it, only
    //     the receipt-response setter does.  This is what stops the
    //     reading pane from asking twice.
    //
    // And one table for the *outgoing* side — receipts we asked
    // for.  A row is created at SMTP-send time (keyed on the sent
    // mail's Message-ID, bracket-free per the #277 convention) and
    // patched when a `message/disposition-notification` reply
    // arrives naming that ID:
    //
    //   * `disposition` NULL = requested, nothing back yet;
    //     'displayed' / 'deleted' / … = what the recipient's client
    //     reported.  `reporter` is the address that confirmed, when
    //     the report named one.
    //
    // Deliberately NOT a column on `messages`: the sent copy lands
    // in the Sent folder via a server-side APPEND and its UID is
    // unknown at send time — the Message-ID is the only stable key
    // both sides of the round-trip share.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE messages
        ADD COLUMN mdn_requested_to TEXT;
    ALTER TABLE messages
        ADD COLUMN mdn_handled TEXT;

    CREATE TABLE sent_receipts (
        account_id     TEXT NOT NULL,
        message_id     TEXT NOT NULL,
        requested_at   INTEGER NOT NULL,
        disposition    TEXT,
        disposition_at INTEGER,
        reporter       TEXT,
        PRIMARY KEY (account_id, message_id)
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v43 → v44: `To:` recipients on cached envelopes (#417).
    //
    // The conversation grouper's subject fallback (the merge pass
    // that rescues threads whose References/Message-ID chain broke
    // in transit) used to match on normalized subject alone, which
    // over-grouped unrelated mail sharing a common subject
    // ("Invoice", "Meeting"). The fix requires overlapping
    // *participants* too — and participants need the recipient
    // list, which until now only existed on `message_bodies` rows
    // (i.e. after the user opened the message).
    //
    // One nullable JSON-array column, same display-string shape as
    // `message_bodies.to_addrs` (v1 → v2). NULL = unknown (row
    // pre-dates this migration and its body was never fetched), so
    // the column stays sparse and the upsert's COALESCE guard can
    // tell "no data" apart from "no recipients".
    //
    // Back-fill from `message_bodies` where a body was already
    // cached — that's the "re-thread existing messages on
    // migration" half of #417. Rows without a cached body heal
    // lazily: the next envelope sync of the folder re-fetches the
    // newest window with the recipient slot populated, and opening
    // a message stamps it via the full-message upsert.
    r#"
    ALTER TABLE messages
        ADD COLUMN to_addrs TEXT;

    UPDATE messages
    SET to_addrs = (
        SELECT b.to_addrs FROM message_bodies b
        WHERE b.account_id = messages.account_id
          AND b.folder     = messages.folder
          AND b.uid        = messages.uid
          AND b.to_addrs IS NOT NULL
          AND b.to_addrs != '[]'
    );
    "#,
    // ── One-time full DAV resync after the quick-xml body-corruption
    //    fix (#479).
    //
    // quick-xml ≥0.37 emits entity/character references as separate
    // `GeneralRef` events; our DAV text readers dropped them, so every
    // vCard / iCalendar body fetched since that dependency bump lost
    // all its line breaks, failed to parse, and was skipped — while
    // the sync token still advanced. The affected upserts are
    // unrecoverable locally (they were never cached), so clearing the
    // sync tokens forces the next sync of each collection to run as a
    // full initial pull with the fixed parser. Deletions were applied
    // correctly all along (they ride on hrefs, not bodies), so the
    // full re-upsert converges the cache exactly; a full pull of an
    // in-sync collection is cheap and happens once.
    r#"
    UPDATE addressbook_sync_state SET sync_token = NULL, ctag = NULL;
    UPDATE calendars              SET sync_token = NULL, ctag = NULL;
    UPDATE task_lists             SET sync_token = NULL, ctag = NULL;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v45 → v46: the URLhaus tables move to the machine-level
    // `shared.db` (#532) — the first (and only) schema change in
    // the whole profiles series (#530).
    //
    // The snapshot is a verbatim copy of abuse.ch's public feed:
    // identical in every profile, refreshed hourly, zero user
    // data.  With per-profile databases (#531) each profile was
    // downloading and storing its own copy; #532 moves the pair
    // into `SharedCache` (see `shared_cache.rs`, migration v1)
    // and this entry drops the per-profile copies.
    //
    // No data carry-over: cross-database copy from an encrypted
    // source isn't worth building for a feed the machine-level
    // refresh worker re-downloads within the hour anyway — its
    // startup staleness check sees the empty shared DB and
    // refreshes immediately.  `IF EXISTS` keeps the entry
    // idempotent for caches that somehow never ran v23 (the
    // index disappears with its table automatically).
    // ─────────────────────────────────────────────────────────────
    r#"
    DROP TABLE IF EXISTS urlhaus_urls;
    DROP TABLE IF EXISTS urlhaus_meta;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v46 → v47: complete messages of local archives (#658).
    //
    // An archive has no server to fetch attachments from, so it keeps
    // the whole message.  A table of its own rather than a column on
    // `message_bodies`: SQLite rewrites the entire row on every
    // update, and opening a message updates its body row.  Stays empty
    // in the caches of online accounts.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE raw_messages (
        account_id   TEXT NOT NULL,
        folder       TEXT NOT NULL,
        uid          INTEGER NOT NULL,
        raw          BLOB NOT NULL,
        PRIMARY KEY (account_id, folder, uid),
        FOREIGN KEY (account_id, folder, uid)
            REFERENCES messages (account_id, folder, uid)
            ON DELETE CASCADE
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v47 → v48: how far a mail import got (#658).
    //
    // Lives in the archive the import fills or uploads from, so it
    // disappears together with it.  One row of JSON, owned by
    // `unkai-commands`; none if no import is going on.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE import_state (
        id     INTEGER PRIMARY KEY CHECK (id = 1),
        state  TEXT NOT NULL
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v48 → v49: contacts and appointments of an import (#658).
    //
    // They are read from the file together with the mail and wait here
    // until they are in their address book or calendar.  A row is
    // deleted as soon as it is, so an interrupted import goes on with
    // the rest.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE import_items (
        id    INTEGER PRIMARY KEY,
        kind  TEXT NOT NULL,
        data  TEXT NOT NULL
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v49 → v50: Nextcloud's internal user ID (#679).
    //
    // DAV URLs contain this ID, not the name the user signs in with.
    // NULL = not looked up yet; the next sync asks the server.
    // ─────────────────────────────────────────────────────────────
    r#"
    ALTER TABLE nextcloud_accounts
        ADD COLUMN user_id TEXT;
    "#,
    // ─────────────────────────────────────────────────────────────
    // v50 → v51: what the server allowed or refused (#683).
    //
    // See `cache/server_answers.rs`.  `basis` is what the server
    // claimed about the resource when we asked.
    // ─────────────────────────────────────────────────────────────
    r#"
    CREATE TABLE server_answers (
        nextcloud_account_id  TEXT NOT NULL,
        question              TEXT NOT NULL,
        resource              TEXT NOT NULL,
        basis                 TEXT NOT NULL,
        allowed               INTEGER NOT NULL,
        asked_at              INTEGER NOT NULL,
        PRIMARY KEY (nextcloud_account_id, question, resource)
    );
    "#,
    // ─────────────────────────────────────────────────────────────
    // v51 → v52: the search index finds the right mail again.
    //
    // Two triggers handled a new message: one numbered it in
    // `search_meta`, one added it to `search_index` under that number.
    // SQLite doesn't promise an order, and ran the second one first.
    // The index then picked a number itself, which was only the same
    // until the newest message was deleted.  From then on a search
    // returned the wrong mail, and no mail text was indexed.
    //
    // One trigger does both now, and the index is rebuilt.  The update
    // triggers only run if the text changed: fetching a folder again
    // writes every envelope, and moving a folder every row.
    // ─────────────────────────────────────────────────────────────
    r#"
    DROP TRIGGER search_meta_insert;
    DROP TRIGGER search_index_envelope_insert;
    DROP TRIGGER search_index_envelope_update;
    DROP TRIGGER search_index_body_update;

    CREATE TRIGGER search_insert
    AFTER INSERT ON messages
    BEGIN
        INSERT INTO search_meta (account_id, folder, uid)
        VALUES (NEW.account_id, NEW.folder, NEW.uid);

        INSERT INTO search_index (rowid, subject, from_addr, to_addrs, cc_addrs, body)
        SELECT rowid, NEW.subject, NEW.from_addr, '', '', ''
        FROM search_meta
        WHERE account_id = NEW.account_id
          AND folder = NEW.folder
          AND uid = NEW.uid;
    END;

    CREATE TRIGGER search_index_envelope_update
    AFTER UPDATE OF subject, from_addr ON messages
    WHEN NEW.subject IS NOT OLD.subject
      OR NEW.from_addr IS NOT OLD.from_addr
    BEGIN
        UPDATE search_index
        SET subject = NEW.subject,
            from_addr = NEW.from_addr
        WHERE rowid = (
            SELECT rowid FROM search_meta
            WHERE account_id = NEW.account_id
              AND folder = NEW.folder
              AND uid = NEW.uid
        );
    END;

    CREATE TRIGGER search_index_body_update
    AFTER UPDATE OF to_addrs, cc_addrs, body_text ON message_bodies
    WHEN NEW.to_addrs IS NOT OLD.to_addrs
      OR NEW.cc_addrs IS NOT OLD.cc_addrs
      OR NEW.body_text IS NOT OLD.body_text
    BEGIN
        UPDATE search_index
        SET to_addrs = NEW.to_addrs,
            cc_addrs = NEW.cc_addrs,
            body     = COALESCE(NEW.body_text, '')
        WHERE rowid = (
            SELECT rowid FROM search_meta
            WHERE account_id = NEW.account_id
              AND folder = NEW.folder
              AND uid = NEW.uid
        );
    END;

    -- Recreating the table is much faster than deleting every row.
    DROP TABLE search_index;
    CREATE VIRTUAL TABLE search_index USING fts5(
        subject,
        from_addr,
        to_addrs,
        cc_addrs,
        body,
        tokenize = 'porter unicode61 remove_diacritics 2'
    );

    DELETE FROM search_meta;
    INSERT INTO search_meta (account_id, folder, uid)
    SELECT account_id, folder, uid FROM messages;

    INSERT INTO search_index (rowid, subject, from_addr, to_addrs, cc_addrs, body)
    SELECT
        sm.rowid,
        m.subject,
        m.from_addr,
        COALESCE(b.to_addrs, ''),
        COALESCE(b.cc_addrs, ''),
        COALESCE(b.body_text, '')
    FROM search_meta sm
    INNER JOIN messages m
        ON m.account_id = sm.account_id
        AND m.folder = sm.folder
        AND m.uid = sm.uid
    LEFT JOIN message_bodies b
        ON b.account_id = sm.account_id
        AND b.folder = sm.folder
        AND b.uid = sm.uid;
    "#,
    // v52 → v53: BCC recipients of our own drafts and sent mail, and a
    // lasting UID for every JMAP message (see `jmap_ids.rs`).
    //
    // JMAP folders had no UIDVALIDITY and UIDs that changed with the
    // position in the list.  0 is never a server's value, so these
    // folders are loaded again on the next sync.
    r#"
    ALTER TABLE message_bodies ADD COLUMN bcc_addrs TEXT NOT NULL DEFAULT '[]';

    CREATE TABLE jmap_emails (
        uid        INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id TEXT NOT NULL,
        mailbox_id TEXT NOT NULL,
        jmap_id    TEXT NOT NULL,
        UNIQUE (account_id, mailbox_id, jmap_id)
    );

    UPDATE folder_sync_state SET uidvalidity = 0 WHERE uidvalidity IS NULL;
    "#,
    // v53 → v54: who already got a queued mail, as a JSON list.  Encrypted
    // mail goes out in several copies, and a retry must only send those
    // that failed.
    r#"
    ALTER TABLE outbox_messages ADD COLUMN delivered_to TEXT NOT NULL DEFAULT '[]';
    "#,
    // v54 → v55: cleaning up what was left behind.
    //
    // Previews outlived their message, and after the folder's UIDs
    // changed they could show up on another one.  Tasks outlived a
    // removed Nextcloud account.  Every message gets its `thread_id`
    // here once, all writers set it since; before, every read of the
    // mail list ran this as an update and had to wait for the sync.
    r#"
    DELETE FROM attachment_previews
    WHERE NOT EXISTS (
        SELECT 1 FROM messages m
        WHERE m.account_id = attachment_previews.account_id
          AND m.folder = attachment_previews.folder
          AND m.uid = attachment_previews.uid
    );
    -- The primary key starts with the same columns.
    DROP INDEX idx_attachment_previews_msg;

    DROP INDEX contacts_by_addressbook;
    CREATE INDEX contacts_by_href
        ON contacts (nextcloud_account_id, addressbook, href);

    CREATE TRIGGER attachment_previews_delete
    AFTER DELETE ON messages
    BEGIN
        DELETE FROM attachment_previews
        WHERE account_id = OLD.account_id
          AND folder = OLD.folder
          AND uid = OLD.uid;
    END;

    DELETE FROM task_lists
    WHERE nextcloud_account_id NOT IN (SELECT id FROM nextcloud_accounts);

    UPDATE messages
    SET thread_id = COALESCE(
        json_extract(references_ids, '$[0]'),
        message_id,
        'solo:' || account_id || ':' || folder || ':' || uid
    )
    WHERE thread_id IS NULL;
    "#,
    // v55 → v56: less work for the background sync.
    //
    // `jmap_listings` remembers the server's state of a mailbox when it
    // was last listed as a whole (see `jmap_ids.rs`).  The two indexes
    // are for `list_unverified_signed`, which read all mail before.
    r#"
    CREATE TABLE jmap_listings (
        account_id  TEXT NOT NULL,
        mailbox_id  TEXT NOT NULL,
        query_state TEXT NOT NULL,
        PRIMARY KEY (account_id, mailbox_id)
    );

    CREATE INDEX messages_signed
        ON messages (account_id, internal_date DESC)
        WHERE protection = 'signed';
    CREATE INDEX message_bodies_unverified
        ON message_bodies (account_id)
        WHERE protection = 'signed' AND signature_status IS NULL;
    "#,
    // v56 → v57: one name for the inbox of a JMAP account.
    //
    // It is always "INBOX" now (#740).  Before, the folder list used the
    // server's name, such as "Inbox", while the poll already said "INBOX".
    // So its mail can be here under both names, and a search finds it
    // twice.  The UIDs are the same under both, see `jmap_ids.rs`.
    //
    // The old rows are merged, not deleted: reminders, pins and priorities
    // exist only here.  `renames` is dropped again at the end; a temporary
    // table could end up on the disk unencrypted.
    r#"
    PRAGMA defer_foreign_keys = ON;

    CREATE TABLE renames (
        account_id TEXT NOT NULL,
        old        TEXT NOT NULL,
        new        TEXT NOT NULL,
        PRIMARY KEY (account_id, old)
    );
    -- The inbox by its role or, if the folder list was already refreshed,
    -- by its name.  Then everything below it.
    WITH known AS (
        SELECT account_id, name FROM folders
        UNION
        SELECT DISTINCT account_id, folder FROM messages
        UNION
        SELECT account_id, folder FROM folder_sync_state
    ),
    inboxes AS (
        SELECT k.account_id, k.name FROM known k
        JOIN accounts a ON a.id = k.account_id AND a.use_jmap = 1
        LEFT JOIN folders f ON f.account_id = k.account_id AND f.name = k.name
        WHERE k.name <> 'INBOX'
          AND instr(k.name, '/') = 0
          AND (lower(k.name) = 'inbox'
               OR EXISTS (SELECT 1 FROM json_each(f.attributes) WHERE value = 'Inbox'))
    )
    INSERT OR IGNORE INTO renames (account_id, old, new)
    SELECT k.account_id, k.name, 'INBOX' || substr(k.name, length(i.name) + 1)
    FROM known k
    JOIN inboxes i ON i.account_id = k.account_id
     AND (k.name = i.name OR substr(k.name, 1, length(i.name) + 1) = i.name || '/');

    -- Other UIDs than those of JMAP (always 4294967295) mean another
    -- message, so such rows can't be merged.  The next sync would drop
    -- them anyway.
    DELETE FROM messages
    WHERE EXISTS (
        SELECT 1 FROM renames r
        JOIN folder_sync_state s ON s.account_id = r.account_id
         AND s.folder IN (r.old, r.new)
        WHERE r.account_id = messages.account_id
          AND s.folder = messages.folder
          AND s.uidvalidity <> 4294967295
    );
    DELETE FROM folder_sync_state
    WHERE uidvalidity <> 4294967295
      AND EXISTS (
        SELECT 1 FROM renames r
        WHERE r.account_id = folder_sync_state.account_id
          AND folder_sync_state.folder IN (r.old, r.new)
    );

    -- A message under both names: give both rows the same state ...
    UPDATE messages
    SET is_pinned         = MAX(messages.is_pinned, o.is_pinned),
        priority_override = COALESCE(messages.priority_override, o.priority_override),
        reminder_at       = COALESCE(messages.reminder_at, o.reminder_at),
        mdn_handled       = COALESCE(messages.mdn_handled, o.mdn_handled),
        replied_kind      = COALESCE(messages.replied_kind, o.replied_kind)
    FROM renames r
    JOIN messages o ON o.account_id = r.account_id AND o.folder = r.old
    WHERE messages.account_id = r.account_id
      AND messages.folder = r.new
      AND messages.uid = o.uid;
    UPDATE messages
    SET is_read           = n.is_read,
        is_starred        = n.is_starred,
        is_answered       = n.is_answered,
        pending_action    = n.pending_action,
        is_pinned         = n.is_pinned,
        priority_override = n.priority_override,
        reminder_at       = n.reminder_at,
        mdn_handled       = n.mdn_handled,
        replied_kind      = n.replied_kind
    FROM renames r
    JOIN messages n ON n.account_id = r.account_id AND n.folder = r.new
    WHERE messages.account_id = r.account_id
      AND messages.folder = r.old
      AND messages.uid = n.uid;
    -- ... and keep the one whose text was already loaded.
    DELETE FROM messages
    WHERE EXISTS (
        SELECT 1 FROM renames r
        JOIN message_bodies b ON b.account_id = r.account_id
         AND b.folder = r.old AND b.uid = messages.uid
        WHERE r.account_id = messages.account_id AND r.new = messages.folder
    )
      AND NOT EXISTS (
        SELECT 1 FROM message_bodies b
        WHERE b.account_id = messages.account_id
          AND b.folder = messages.folder
          AND b.uid = messages.uid
    );
    DELETE FROM messages
    WHERE EXISTS (
        SELECT 1 FROM renames r
        JOIN messages n ON n.account_id = r.account_id
         AND n.folder = r.new AND n.uid = messages.uid
        WHERE r.account_id = messages.account_id AND r.old = messages.folder
    );

    UPDATE messages SET folder = r.new FROM renames r
    WHERE messages.account_id = r.account_id AND messages.folder = r.old;
    UPDATE message_bodies SET folder = r.new FROM renames r
    WHERE message_bodies.account_id = r.account_id AND message_bodies.folder = r.old;
    UPDATE raw_messages SET folder = r.new FROM renames r
    WHERE raw_messages.account_id = r.account_id AND raw_messages.folder = r.old;
    UPDATE search_meta SET folder = r.new FROM renames r
    WHERE search_meta.account_id = r.account_id AND search_meta.folder = r.old;
    UPDATE attachment_previews SET folder = r.new FROM renames r
    WHERE attachment_previews.account_id = r.account_id
      AND attachment_previews.folder = r.old;

    -- One row per folder: what is there under the new name is newer.
    UPDATE OR IGNORE folder_sync_state SET folder = r.new FROM renames r
    WHERE folder_sync_state.account_id = r.account_id
      AND folder_sync_state.folder = r.old;
    DELETE FROM folder_sync_state
    WHERE (account_id, folder) IN (SELECT account_id, old FROM renames);
    UPDATE OR IGNORE folders SET name = r.new FROM renames r
    WHERE folders.account_id = r.account_id AND folders.name = r.old;
    DELETE FROM folders
    WHERE (account_id, name) IN (SELECT account_id, old FROM renames);

    -- The icons the user picked for these folders.
    UPDATE accounts
    SET folder_icon_overrides_json = (
        SELECT json_group_object(COALESCE(r.new, e.key), e.value)
        FROM json_each(accounts.folder_icon_overrides_json) e
        LEFT JOIN renames r ON r.account_id = accounts.id AND r.old = e.key
    )
    WHERE id IN (SELECT account_id FROM renames)
      AND json_valid(folder_icon_overrides_json);

    DROP TABLE renames;
    "#,
    // v57 → v58: the accounts whose JMAP server takes an API token instead
    // of a password.  Without this every new connection would start with a
    // failed login.
    r#"
    CREATE TABLE jmap_token_logins (
        account_id TEXT PRIMARY KEY,
        server     TEXT NOT NULL
    );
    "#,
    // v58 → v59: whether a task is due on a day or at a time.  Taken from
    // the stored text, because the server only sends a task again when it
    // changes.
    r#"
    ALTER TABLE tasks ADD COLUMN due_is_day INTEGER NOT NULL DEFAULT 0;
    UPDATE tasks SET due_is_day = 1 WHERE ics_raw LIKE '%DUE;VALUE=DATE:%';
    "#,
];

const SCHEMA_VERSION_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS schema_version (
        id      INTEGER PRIMARY KEY CHECK (id = 1),
        version INTEGER NOT NULL
    );
    INSERT OR IGNORE INTO schema_version (id, version) VALUES (1, 0);
"#;

/// Bring the database up to the latest schema version.
///
/// Runs every pending migration inside its own transaction, bumping the
/// recorded `schema_version` after each one. If a migration fails, the
/// transaction rolls back and we return the error — the DB stays at the
/// previous version rather than landing in a half-migrated state.
pub fn run_migrations(conn: &mut Connection) -> Result<(), CacheError> {
    migrate_to(conn, MIGRATIONS.len())
}

fn migrate_to(conn: &mut Connection, target: usize) -> Result<(), CacheError> {
    // Ensure the version table exists before we try to read from it.
    conn.execute_batch(SCHEMA_VERSION_SQL)
        .map_err(|e| CacheError::Migration(format!("failed to init schema_version: {e}")))?;

    let current: i64 = conn
        .query_row("SELECT version FROM schema_version WHERE id = 1", [], |r| {
            r.get(0)
        })
        .map_err(|e| CacheError::Migration(format!("failed to read schema_version: {e}")))?;

    if current == target as i64 {
        tracing::debug!("Cache schema already at version {current}");
        return Ok(());
    }

    tracing::info!("Migrating cache schema v{current} → v{target}");

    for (i, sql) in MIGRATIONS[..target]
        .iter()
        .enumerate()
        .skip(current as usize)
    {
        let tx = conn
            .transaction()
            .map_err(|e| CacheError::Migration(format!("begin tx: {e}")))?;

        tx.execute_batch(sql)
            .map_err(|e| CacheError::Migration(format!("migration v{} → v{}: {e}", i, i + 1)))?;

        tx.execute(
            "UPDATE schema_version SET version = ?1 WHERE id = 1",
            [(i + 1) as i64],
        )
        .map_err(|e| CacheError::Migration(format!("bump version: {e}")))?;

        tx.commit()
            .map_err(|e| CacheError::Migration(format!("commit tx: {e}")))?;

        tracing::debug!("Applied migration v{} → v{}", i, i + 1);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add_mail(conn: &Connection, uid: u32, subject: &str, body: &str) {
        conn.execute(
            "INSERT INTO messages (account_id, folder, uid, from_addr, subject, internal_date, cached_at)
             VALUES ('acc', 'INBOX', ?1, 'a@example.com', ?2, 0, 0)",
            (uid, subject),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO message_bodies (account_id, folder, uid, body_text, cached_at)
             VALUES ('acc', 'INBOX', ?1, ?2, 0)",
            (uid, body),
        )
        .unwrap();
    }

    fn found(conn: &Connection, word: &str) -> Vec<u32> {
        conn.prepare(
            "SELECT m.uid FROM search_index i JOIN search_meta m ON m.rowid = i.rowid
             WHERE search_index MATCH ?1",
        )
        .unwrap()
        .query_map([word], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    #[test]
    fn v57_merges_the_two_names_of_a_jmap_inbox() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrate_to(&mut conn, 56).unwrap();
        // "listed": as v0.8.0 left it.  "renamed": the folder list was
        // refreshed since.  "stale": the UIDs under one name are old.
        // "imap" may have a folder of that name.
        conn.execute_batch(
            r#"INSERT INTO accounts (id, display_name, email, imap_host, imap_port,
                                     smtp_host, smtp_port, created_at, use_jmap,
                                     folder_icon_overrides_json) VALUES
                   ('listed', '', '', '', 0, '', 0, 0, 1, '{"Inbox/Work":"W","Sent":"S"}'),
                   ('renamed', '', '', '', 0, '', 0, 0, 1, '{}'),
                   ('german', '', '', '', 0, '', 0, 0, 1, '{}'),
                   ('stale', '', '', '', 0, '', 0, 0, 1, '{}'),
                   ('imap', '', '', '', 0, '', 0, 0, 0, '{}');
               INSERT INTO folders (account_id, name, attributes, unread_count) VALUES
                   ('listed', 'Inbox', '["Inbox"]', 3), ('listed', 'Inbox/Work', '[]', 1),
                   ('listed', 'Inboxes', '[]', 0),
                   ('renamed', 'INBOX', '["Inbox"]', 2),
                   ('german', 'Posteingang', '["Inbox"]', 0),
                   ('stale', 'INBOX', '["Inbox"]', 0),
                   ('imap', 'Inbox', '["Inbox"]', 0);
               INSERT INTO folder_sync_state (account_id, folder, uidvalidity) VALUES
                   ('listed', 'Inbox', 4294967295), ('listed', 'INBOX', 4294967295),
                   ('renamed', 'Inbox', 4294967295),
                   ('stale', 'Inbox', 0), ('stale', 'INBOX', 4294967295);
               INSERT INTO messages (account_id, folder, uid, subject, is_read, is_pinned,
                                     reminder_at, internal_date, cached_at) VALUES
                   ('listed', 'Inbox', 1, 'alpha', 0, 1, 77, 0, 0),
                   ('listed', 'INBOX', 1, 'alpha', 1, 0, NULL, 0, 0),
                   ('listed', 'Inbox', 2, 'bravo', 0, 1, NULL, 0, 0),
                   ('listed', 'INBOX', 2, 'bravo', 1, 0, 88, 0, 0),
                   ('listed', 'Inbox', 3, 'charlie', 0, 0, NULL, 0, 0),
                   ('listed', 'Inbox/Work', 4, 'delta', 0, 0, NULL, 0, 0),
                   ('listed', 'Inboxes', 5, 'echo', 0, 0, NULL, 0, 0),
                   ('renamed', 'Inbox', 6, 'foxtrot', 0, 0, NULL, 0, 0),
                   ('renamed', 'INBOX', 6, 'foxtrot', 0, 0, NULL, 0, 0),
                   ('german', 'Posteingang', 7, 'golf', 0, 0, NULL, 0, 0),
                   ('stale', 'Inbox', 8, 'hotel', 0, 0, NULL, 0, 0),
                   ('stale', 'INBOX', 9, 'hotel', 0, 0, NULL, 0, 0),
                   ('imap', 'Inbox', 10, 'india', 0, 0, NULL, 0, 0);
               INSERT INTO message_bodies (account_id, folder, uid, body_text, cached_at) VALUES
                   ('listed', 'Inbox', 1, 'apple', 0),
                   ('listed', 'INBOX', 2, 'banana', 0),
                   ('listed', 'Inbox/Work', 4, 'date', 0);
               INSERT INTO attachment_previews VALUES
                   ('listed', 'Inbox', 1, 0, 'image/png', x'00', 0);"#,
        )
        .unwrap();
        assert_eq!(found(&conn, "alpha"), [1, 1], "the bug this repairs");

        run_migrations(&mut conn).unwrap();
        let all = |sql: &str| -> Vec<String> {
            conn.prepare(sql)
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        for (word, uid) in [
            ("alpha", 1),
            ("apple", 1),
            ("bravo", 2),
            ("banana", 2),
            ("charlie", 3),
            ("delta", 4),
            ("date", 4),
            ("echo", 5),
            ("foxtrot", 6),
            ("golf", 7),
            ("hotel", 9),
            ("india", 10),
        ] {
            assert_eq!(found(&conn, word), [uid], "{word}");
        }
        assert_eq!(
            all("SELECT account_id || ' ' || folder || ' ' || uid FROM messages ORDER BY uid"),
            [
                "listed INBOX 1",
                "listed INBOX 2",
                "listed INBOX 3",
                "listed INBOX/Work 4",
                "listed Inboxes 5",
                "renamed INBOX 6",
                "german INBOX 7",
                "stale INBOX 9",
                "imap Inbox 10",
            ]
        );
        assert_eq!(
            all("SELECT is_read || ' ' || is_pinned || ' ' || reminder_at
                 FROM messages WHERE uid <= 2 ORDER BY uid"),
            ["1 1 77", "1 1 88"]
        );
        assert_eq!(all("SELECT folder FROM attachment_previews"), ["INBOX"]);
        assert_eq!(
            all("SELECT account_id || ' ' || folder FROM folder_sync_state ORDER BY 1"),
            ["listed INBOX", "renamed INBOX", "stale INBOX"]
        );
        assert_eq!(
            all("SELECT name FROM folders WHERE account_id = 'listed' ORDER BY name"),
            ["INBOX", "INBOX/Work", "Inboxes"]
        );
        let icons = all("SELECT folder_icon_overrides_json FROM accounts WHERE id = 'listed'");
        let icons: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&icons[0]).unwrap();
        let icons: Vec<_> = icons
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(icons, [("INBOX/Work", "W"), ("Sent", "S")]);
        assert!(all("SELECT name FROM sqlite_master WHERE name = 'renames'").is_empty());
    }

    #[test]
    fn v55_removes_leftovers() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrate_to(&mut conn, 54).unwrap();
        add_mail(&conn, 1, "alpha", "apple");
        add_mail(&conn, 2, "bravo", "banana");
        conn.execute_batch(
            r#"UPDATE messages SET references_ids = '["root@x"]' WHERE uid = 2;
               INSERT INTO attachment_previews VALUES
                   ('acc', 'INBOX', 1, 0, 'image/png', x'00', 0),
                   ('acc', 'INBOX', 9, 0, 'image/png', x'00', 0);
               INSERT INTO nextcloud_accounts (id, server_url, username) VALUES ('nc', '', '');
               INSERT INTO task_lists (id, nextcloud_account_id, path, name)
                   VALUES ('kept', 'nc', '', ''), ('orphan', 'gone', '', '');
               INSERT INTO tasks (task_list_id, uid, href, etag, cached_at)
                   VALUES ('kept', 'a', '', '', 0), ('orphan', 'b', '', '', 0);"#,
        )
        .unwrap();

        run_migrations(&mut conn).unwrap();
        let all = |sql: &str| -> Vec<String> {
            conn.prepare(sql)
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert_eq!(
            all("SELECT thread_id FROM messages ORDER BY uid"),
            ["solo:acc:INBOX:1", "root@x"]
        );
        assert_eq!(all("SELECT uid || '' FROM attachment_previews"), ["1"]);
        assert_eq!(all("SELECT uid FROM tasks"), ["a"]);

        conn.execute("DELETE FROM messages", []).unwrap();
        assert!(all("SELECT uid || '' FROM attachment_previews").is_empty());
    }

    #[test]
    fn v59_finds_the_tasks_due_on_a_day() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate_to(&mut conn, 58).unwrap();
        conn.execute_batch(
            r#"INSERT INTO nextcloud_accounts (id, server_url, username) VALUES ('nc', '', '');
               INSERT INTO task_lists (id, nextcloud_account_id, path, name)
                   VALUES ('l', 'nc', '', '');
               INSERT INTO tasks (task_list_id, uid, href, etag, cached_at, ics_raw) VALUES
                   ('l', 'day', 'a', '', 0, 'DUE;VALUE=DATE:20260420'),
                   ('l', 'time', 'b', '', 0, 'DTSTART;VALUE=DATE:20260420 DUE:20260420T000000Z');"#,
        )
        .unwrap();
        run_migrations(&mut conn).unwrap();
        let days: Vec<String> = conn
            .prepare("SELECT uid FROM tasks WHERE due_is_day")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(days, ["day"]);
    }

    #[test]
    fn v52_repairs_a_search_index_that_is_off() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        migrate_to(&mut conn, 51).unwrap();
        add_mail(&conn, 1, "alpha", "apple");
        add_mail(&conn, 2, "bravo", "banana");
        conn.execute("DELETE FROM messages WHERE uid = 2", [])
            .unwrap();
        add_mail(&conn, 3, "charlie", "cherry");
        add_mail(&conn, 4, "delta", "date");
        assert_eq!(found(&conn, "delta"), [3], "the bug this repairs");

        run_migrations(&mut conn).unwrap();
        for (word, uid) in [
            ("apple", 1),
            ("charlie", 3),
            ("cherry", 3),
            ("delta", 4),
            ("date", 4),
        ] {
            assert_eq!(found(&conn, word), [uid], "{word}");
        }
        assert!(found(&conn, "bravo").is_empty());
    }
}
