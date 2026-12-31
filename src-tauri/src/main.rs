//! Unkai — a modern mail client with Nextcloud integration.
//!
//! This is the Tauri **desktop shell** (#476).  The application layer
//! — every command body, the background loops, the crypto bridge —
//! lives in the transport-agnostic `unkai-commands` crate; what
//! remains here is:
//!
//!   * [`commands`]: one thin `#[tauri::command]` shim per command,
//!     which extracts the managed state and delegates,
//!   * the desktop chrome: tray, menus, windows, native notifications,
//!     deep links, launch-argv capture, URI-scheme protocols,
//!   * [`notifier::TauriNotifier`] — the desktop implementation of
//!     `unkai_commands::UiNotifier`, the seam the application layer
//!     talks back to the UI through.
//!
//! Keep it that way: new command logic goes in `unkai-commands`
//! (in the module mirroring the frontend's `ui/src/lib/api/` domain),
//! and its shim in the module of the same name in [`commands`].
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod badge;
mod commands;
mod dialogs;
mod external_open;
mod farewell;
mod flatpak;
mod granted_paths;
mod handoff;
mod navigation;
mod notification_icon;
mod notifier;
mod protocols;
mod registry;
mod startup;
mod toast;
mod tray;
mod updater;
mod windows;

use std::sync::Arc;

use registry::ProfileRegistry;
use tauri::Manager;
use tokio::sync::RwLock;
use unkai_commands as cmds;
use unkai_commands::mail::refresh_unread_badge;
use unkai_commands::state::SystemFontsCache;
use unkai_store::credentials;

// ── App entry point ─────────────────────────────────────────────

fn main() {
    tracing_subscriber::fmt::init();

    // Pick up anything the OS handed us in argv — an `.ics` /
    // `.eml` path (#254) or a `mailto:` URL (#294).  Capturing
    // here, before the Tauri builder runs, means the cold-start
    // buffers are populated by the time the frontend's
    // `take_pending_*` drains arrive on first paint; the argv scan
    // also stays independent of the deep-link plugin's runtime
    // registration (which only takes effect after its first run).
    external_open::capture_launch_args();

    // Resolve the profile storage layout (#531).  `ensure_registry`
    // creates the registry on first run and migrates a pre-profile
    // flat install into `profiles/<id>/` — including the keychain
    // master key — strictly BEFORE the DB is opened (SQLCipher files
    // must never move while a pool holds them).  Failures here are
    // fatal: booting past a half-migrated layout could open (and
    // wipe-recreate) the wrong database.
    let profile_paths =
        unkai_store::ProfilePaths::from_config_dir().expect("cannot resolve config directory");
    let mut registry = unkai_store::profiles::ensure_registry(&profile_paths)
        .expect("failed to initialise profile registry");
    let profile = registry
        .startup_profile()
        .expect("profile registry is empty")
        .clone();
    if let Err(e) =
        unkai_store::profiles::touch_last_used(&profile_paths, &mut registry, &profile.id)
    {
        tracing::warn!("could not update profile last-used bookkeeping: {e}");
    }
    // MCP tokens are keyed per profile (#533).  A pre-profile
    // install left its token under the singleton keychain entry —
    // migrate it, but only while the registry holds exactly one
    // profile, so the target is unambiguous (chunks 3+ are what
    // make a second profile creatable, and by then every token is
    // per-profile).
    if registry.profiles.len() == 1
        && let Err(e) = credentials::migrate_legacy_mcp_token(&profile.id)
    {
        tracing::warn!("MCP token migration failed (token stays on the legacy entry): {e}");
    }

    // The machine-level shared cache (#532): plaintext SQLite next
    // to `profiles.json`, holding machine-scoped data every profile
    // reads (the URLhaus snapshot).  Opened once here and handed to
    // the registry, which clones it into every profile context.
    // Fatal on failure for the same reason the registry init is —
    // every context construction would fail anyway.
    let shared_cache = unkai_store::SharedCache::open(&profile_paths.shared_db())
        .expect("failed to open the machine-level shared cache");

    let fan_out_profile_ids = startup::other_profiles(&registry, &profile.id);

    tauri::Builder::default()
        // single-instance MUST come before any plugin that cares
        // about second-launch argv (here: deep-link).  With the
        // `deep-link` feature on, the plugin's callback routes the
        // forwarded argv through deep-link's own dispatcher, so
        // any `mailto:` URL hits the same `on_open_url` listener
        // whether it came from the fresh-launch or second-launch
        // path.  The callback itself routes every payload —
        // including `.eml` / `.ics` paths, which deep-link never
        // sees — through `external_open`'s single decision point,
        // and raises the app even for a bare second launch.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            tracing::debug!("single-instance argv received: {argv:?}");
            external_open::handle_second_launch(app, &argv);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(navigation::init())
        // #131 follow-up: cross-platform "launch on login".
        // The plugin registers an XDG autostart entry on Linux,
        // a LaunchAgent plist on macOS, and an HKCU\…\Run
        // registry value on Windows.  No launcher args — the
        // binary's default entry point is what we want
        // autostarted.
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        // In-app updater (#229).  The plugin verifies every bundle
        // against the minisign public key in tauri.conf.json; the
        // whole check/download/install flow is driven Rust-side
        // from `updater.rs` (runtime channel endpoints), so no
        // capability permission is exposed to the webview.
        .plugin(tauri_plugin_updater::Builder::new().build())
        // Parking spot for the update found between check /
        // download / install — machine-global, not per-profile.
        .manage(updater::PendingUpdate::default())
        // The multi-profile runtime (#533).  Per-profile state
        // (cache, settings, MCP server, sync plumbing) lives in
        // ProfileHandles inside this registry — the only managed
        // state left outside it is genuinely machine-global.
        // Starts empty; the startup profile's context is built and
        // inserted in `.setup()` once the notifier's `AppHandle`
        // exists.
        .manage(ProfileRegistry::new(
            profile_paths.clone(),
            shared_cache,
            profile.id.clone(),
        ))
        .manage(farewell::Farewells::default())
        .manage(handoff::Handoffs::default())
        .manage::<SystemFontsCache>(Arc::new(RwLock::new(Vec::new())))
        // Off the main thread: a list of contacts asks for dozens.
        .register_asynchronous_uri_scheme_protocol("contact-photo", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let label = ctx.webview_label().to_string();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(protocols::contact_photo_response(&app, &label, &request));
            });
        })
        .register_uri_scheme_protocol("unkai-logo", protocols::logo_protocol)
        .on_window_event(windows::on_window_event)
        .setup(move |app| {
            // Windows toast attribution.  Without an explicit
            // AppUserModelID the OS falls back to the launching
            // process's AUMID — for `cargo tauri dev` that's the
            // shell (PowerShell, cmd, Git Bash), which is what
            // appears as the toast's source.  Setting our own AUMID
            // here makes notifications attribute to "Unkai Mail"
            // in both dev and bundled builds.  The display-name +
            // icon come from a Start-Menu shortcut the installer
            // registers with this same AUMID; in dev the toast
            // shows the AUMID itself, which is still better than
            // "PowerShell".
            #[cfg(windows)]
            windows::set_app_user_model_id();

            // ── `mailto:` deep-link wiring (#294 / #536) ───────
            //
            // Scheme registration, the cold-start `get_current()`
            // drain, and the live `on_open_url` → profile-routing
            // subscription all live in `external_open.rs` — one
            // module owns every road an OS-handed payload travels.
            //
            // The deep-link plugin is `cfg(desktop)`-gated on
            // mobile by Tauri itself, so wrapping the calls in
            // `cfg!(desktop)` would be redundant — on iOS /
            // Android the plugin trait isn't even present.
            external_open::setup_deep_links(app.handle());

            // Drop the app icon onto disk once and stash its path
            // in managed state so the JS layer can pass it to
            // `sendNotification`.  Without this, libnotify on Linux
            // (and macOS' NSUserNotification) fall back to a
            // generic icon next to the toast in dev builds.
            // Always manage the state, even on failure, so commands
            // taking `State<'_, NotificationIconPath>` always extract
            // (an empty path signals "no icon known").
            let icon_path = notification_icon::install_notification_icon()
                .inspect_err(|e| tracing::warn!("install_notification_icon failed: {e}"))
                .unwrap_or_default();
            app.manage(notification_icon::NotificationIconPath(icon_path));

            // ── Startup profile context (#476/#533) ─────────────
            //
            // Open the startup profile: cache, settings, MCP
            // server, notifier, and its set of background loops —
            // all bundled into a ProfileHandle by the registry's
            // builder.  Done here (not before the builder) because
            // the `TauriNotifier` inside needs an `AppHandle`.
            //
            // The "main" window maps to the startup profile BEFORE
            // the handle is built, so anything the freshly-spawned
            // loops emit already resolves to a window; chunk 4
            // generalises window creation to `profile-<id>` labels
            // registered the same way.
            //
            // A cache-open failure is fatal: without the cache the
            // write-through path is broken, and the user would
            // silently lose offline capability.
            let profile_handle = {
                let reg = app.state::<ProfileRegistry>();
                let startup_id = reg.startup_profile_id().to_string();
                reg.map_window("main", &startup_id);
                // Seed the focus bookmark so tray clicks / second
                // launches have a target even when the app boots
                // straight into the tray and no focus event ever
                // fires (#535).
                reg.note_focused("main", &startup_id);
                let handle = registry::build_profile_handle(
                    app.handle(),
                    &startup_id,
                    reg.paths(),
                    reg.shared(),
                )
                .map_err(|e| format!("failed to open the startup profile: {e}"))?;
                reg.insert_profile(&startup_id, handle.clone());
                handle
            };
            let ctx = profile_handle.ctx.clone();

            std::thread::spawn(cmds::system::sweep_opened_attachments);

            startup::warm_font_cache(app.state::<SystemFontsCache>().inner().clone());

            // Honour the startup profile's saved logo style at boot.
            let logo_style = ctx.settings.blocking_read().logo_style.clone();
            tray::build(app, &logo_style)?;

            // ── First show ──────────────────────────────────────
            //
            // Close-to-tray lives in the builder-level
            // `.on_window_event` handler since #535 — resolved per
            // window through the registry, so `profile-*` windows
            // and switched-in-place windows behave by their own
            // profile's preference.
            //
            // The main window starts hidden (`visible: false` in
            // tauri.conf.json) so we don't paint it with the
            // bundled icon for a frame before the user's
            // chosen logo style is applied above.  Now that the
            // icon is in place, decide whether to show it:
            //   - `start_minimized` true → leave it hidden, app
            //     boots straight into the tray.
            //   - otherwise → show the window with the correct
            //     icon already painted in the titlebar / taskbar.
            // ── Login-item self-heal (#577) ─────────────────────
            //
            // Done before the first show so a stale entry pointing at
            // a dev console binary is corrected on the very first
            // release launch, not after the user re-toggles the switch.
            {
                let autostart_enabled = ctx.settings.blocking_read().autostart_enabled;
                autostart::reconcile_autostart_entry(app.handle(), autostart_enabled);
            }

            if let Some(main_window) = app.get_webview_window("main") {
                windows::use_own_frame(&main_window);
                let should_hide_on_start = ctx.settings.blocking_read().start_minimized;
                if !should_hide_on_start {
                    let _ = main_window.show();
                    // #470 — this `visible: false` → `show()` transition
                    // is where the Linux titlebar loses its buttons, so
                    // the decoration gets rebuilt right after the map.
                    windows::rebuild_decoration_input_region(&main_window);
                }
            } else {
                tracing::warn!("main window not found at setup time");
            }

            startup::open_windows(app.handle(), fan_out_profile_ids);

            // Paint the initial badge from whatever's already in the
            // cache so the tray + taskbar reflect unread count from
            // the moment the app finishes booting (not only after the
            // first sync tick).
            refresh_unread_badge(&ctx.cache, ctx.ui.as_ref());

            // The startup profile's background loops (sync, reminders,
            // prerender, settings sync) and its MCP boot reconcile
            // were spawned by `build_profile_handle` above — one set
            // per profile context (#533).

            // The URLhaus refresh worker is the exception since
            // #532: ONE per process, running against the machine-
            // level shared cache, so N profiles no longer download
            // the hourly abuse.ch snapshot N times.  It polls the
            // registry for every open profile's link-check toggle —
            // enabled anywhere keeps the snapshot warm; the closure
            // re-reads the registry each time so profiles opened or
            // deleted later are picked up.  Deliberately not in any
            // ProfileHandle's task list: no profile owns it, and
            // `shutdown_profile_context` must never abort it.
            let urlhaus_app = app.handle().clone();
            let urlhaus_shared = app.state::<ProfileRegistry>().shared().clone();
            tauri::async_runtime::spawn(async move {
                cmds::background::urlhaus_refresh_worker(
                    urlhaus_shared,
                    Arc::new(move || urlhaus_app.state::<ProfileRegistry>().profile_settings()),
                )
                .await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::system::get_notification_icon_path,
            commands::system::send_native_notification,
            commands::archives::list_archives,
            commands::archives::rename_archive,
            commands::archives::remove_archive,
            commands::calendar::pick_calendar_file,
            commands::contacts::pick_contact_photo,
            commands::contacts::pick_contacts_file,
            commands::archives::pick_mail_file,
            commands::archives::inspect_mail_file,
            commands::archives::list_import_accounts,
            commands::archives::start_mail_import,
            commands::archives::list_mail_imports,
            commands::archives::resume_mail_import,
            commands::archives::dismiss_mail_import,
            commands::archives::cancel_mail_import,
            commands::accounts::get_accounts,
            commands::accounts::add_account,
            commands::accounts::remove_account,
            commands::accounts::update_account,
            commands::accounts::set_account_password,
            commands::mail::set_folder_icon,
            commands::accounts::discover_account_settings,
            commands::accounts::discover_jmap_server,
            commands::accounts::list_provider_presets,
            commands::nextcloud::add_dav_account,
            commands::nextcloud::add_local_dav_account,
            commands::accounts::probe_server_certificate,
            commands::accounts::probe_mail_certificates,
            commands::accounts::test_connection,
            commands::mail::fetch_envelopes,
            commands::mail::fetch_unified_envelopes,
            commands::mail::fetch_unified_special_envelopes,
            commands::mail::get_unified_special_cached_envelopes,
            commands::mail::fetch_older_envelopes,
            commands::mail::fetch_older_unified_envelopes,
            commands::mail::fetch_message,
            commands::mail::download_email_attachment,
            commands::crypto::download_decrypted_attachment,
            commands::mail::fetch_inline_images,
            commands::mail::put_attachment_preview,
            commands::mail::get_attachment_previews,
            commands::calendar::download_calendar_from_message,
            commands::mail::fetch_folders,
            commands::mail::create_folder,
            commands::mail::delete_folder,
            commands::mail::rename_folder,
            commands::mail::clear_folder,
            commands::mail::mark_folder_read,
            commands::mail::mark_as_read,
            commands::mail::set_message_read,
            commands::mail::set_message_flagged,
            commands::mail::set_message_pinned,
            commands::mail::set_message_priority,
            commands::mail::set_message_reminders,
            commands::mail::list_message_reminders,
            commands::mail::respond_mdn_request,
            commands::mail::get_receipt_status,
            commands::compose::send_email,
            commands::compose::list_outbox,
            commands::compose::list_all_outbox,
            commands::compose::count_outbox,
            commands::compose::count_outbox_by_account,
            commands::compose::retry_outbox_entry,
            commands::compose::retry_outbox_entry_with_passphrase,
            commands::compose::delete_outbox_entry,
            commands::compose::hold_outbox_entry,
            commands::compose::save_draft,
            commands::compose::tombstone_draft_for_expunge,
            commands::compose::expunge_draft_after_send,
            commands::mail::delete_message,
            commands::mail::archive_message,
            commands::mail::archive_messages,
            commands::mail::move_message,
            commands::mail::move_messages,
            commands::mail::get_cached_envelopes,
            commands::mail::get_unified_cached_envelopes,
            commands::mail::get_envelopes_by_thread,
            commands::mail::get_cached_message,
            commands::mail::get_cached_folders,
            commands::accounts::test_jmap_connection,
            commands::mail::search_emails,
            commands::mail::search_server,
            commands::nextcloud::start_nextcloud_login,
            commands::nextcloud::poll_nextcloud_login,
            commands::nextcloud::get_nextcloud_accounts,
            commands::nextcloud::refresh_nextcloud_capabilities,
            commands::nextcloud::get_nextcloud_user_email,
            commands::nextcloud::remove_nextcloud_account,
            commands::nextcloud::update_nextcloud_account_trusted_certs,
            commands::system::open_url,
            commands::nextcloud::list_nextcloud_files,
            commands::nextcloud::download_nextcloud_file,
            commands::nextcloud::nextcloud_file_preview,
            commands::nextcloud::create_nextcloud_share,
            commands::nextcloud::update_nextcloud_share_label,
            commands::nextcloud::update_nextcloud_share,
            commands::nextcloud::list_nextcloud_shares,
            commands::nextcloud::delete_nextcloud_share,
            commands::nextcloud::list_nextcloud_forms,
            commands::nextcloud::create_nextcloud_form,
            commands::nextcloud::ensure_nextcloud_form_link,
            commands::nextcloud::delete_nextcloud_form,
            commands::nextcloud::create_nextcloud_directory,
            commands::talk::list_talk_rooms,
            commands::talk::create_talk_room,
            commands::talk::set_talk_room_public,
            commands::nextcloud::find_nextcloud_user_by_email,
            commands::talk::add_talk_participants,
            commands::talk::delete_talk_room,
            commands::talk::add_talk_participant,
            commands::talk::rename_talk_room,
            commands::notes::list_nextcloud_notes,
            commands::notes::sync_nextcloud_notes,
            commands::notes::get_nextcloud_note,
            commands::notes::create_nextcloud_note,
            commands::notes::update_nextcloud_note,
            commands::notes::delete_nextcloud_note,
            commands::tasks::list_nextcloud_task_lists,
            commands::tasks::sync_nextcloud_task_lists,
            commands::tasks::list_nextcloud_tasks,
            commands::tasks::sync_nextcloud_tasks,
            commands::tasks::create_nextcloud_task,
            commands::tasks::update_nextcloud_task,
            commands::tasks::delete_nextcloud_task,
            commands::tasks::create_nextcloud_task_from_mail,
            commands::tasks::set_nextcloud_task_list_hidden,
            commands::tasks::set_nextcloud_task_list_muted,
            commands::tasks::get_tasks_sync_status,
            commands::nextcloud::upload_to_nextcloud,
            commands::system::viewer_open_attachment,
            commands::system::viewer_close_attachment,
            commands::system::viewer_sweep_temp,
            commands::system::print_attachment,
            commands::system::open_nextcloud_file_in_desktop_app,
            commands::system::save_attachment_as,
            commands::contacts::sync_nextcloud_contacts,
            commands::contacts::get_contacts_sync_status,
            commands::calendar::get_calendars_sync_status,
            commands::contacts::get_contacts,
            commands::contacts::search_contacts,
            commands::contacts::get_contact_photo,
            commands::contacts::create_contact,
            commands::contacts::update_contact,
            commands::contacts::delete_contact,
            commands::calendar::import_calendar_file,
            commands::contacts::import_contacts_file,
            commands::contacts::list_contact_groups,
            commands::contacts::create_contact_group,
            commands::contacts::update_contact_group,
            commands::contacts::delete_contact_group,
            commands::contacts::set_contact_group_hidden,
            commands::contacts::set_contact_group_emoji,
            commands::nextcloud::list_nextcloud_groups,
            commands::contacts::list_contact_categories,
            commands::contacts::set_category_use_as_mailing_list,
            commands::contacts::add_contact_to_category,
            commands::contacts::remove_contact_from_category,
            commands::contacts::rename_contact_category,
            commands::contacts::delete_contact_category,
            commands::contacts::list_mailing_lists,
            commands::contacts::set_mailing_list_hidden,
            commands::contacts::set_mailing_list_emoji,
            commands::contacts::rename_mailing_list,
            commands::contacts::list_nextcloud_addressbooks,
            commands::calendar::list_nextcloud_calendars,
            commands::calendar::sync_nextcloud_calendars,
            commands::calendar::sync_calendar_by_id,
            commands::calendar::get_cached_calendars,
            commands::calendar::create_nextcloud_calendar,
            commands::calendar::update_nextcloud_calendar,
            commands::calendar::delete_nextcloud_calendar,
            commands::calendar::set_nextcloud_calendar_hidden,
            commands::calendar::set_nextcloud_calendar_muted,
            commands::calendar::get_cached_events,
            commands::calendar::create_calendar_event,
            commands::calendar::parse_event_invite,
            commands::calendar::respond_to_invite,
            commands::calendar::rsvp_existing_event,
            commands::calendar::get_rsvp_response,
            commands::calendar::get_event_partstat_for_user,
            commands::calendar::update_calendar_event,
            commands::calendar::delete_calendar_event,
            commands::calendar::get_attendee_availability,
            commands::calendar::geocode_search,
            commands::calendar::detect_nc_maps,
            commands::calendar::dismiss_cancelled_event,
            commands::calendar::is_event_in_calendar,
            commands::calendar::record_cancelled_invite,
            commands::calendar::is_invite_cancelled,
            // Issue #16: tray + notifications + preferences
            commands::settings::get_app_settings,
            commands::system::list_system_fonts,
            commands::settings::fido_status,
            commands::settings::fido_generate_salt,
            commands::settings::fido_enroll,
            commands::settings::fido_enroll_passphrase,
            commands::settings::fido_verify_passphrase,
            commands::settings::fido_verify_prf,
            commands::settings::fido_remove,
            commands::settings::database_status,
            commands::settings::unlock_with_passphrase,
            commands::settings::unlock_with_prf,
            commands::settings::enable_fido_only_mode,
            commands::settings::disable_fido_only_mode,
            commands::settings::get_wipe_policy,
            commands::settings::set_wipe_policy,
            commands::settings::update_app_settings,
            // Issue #168: settings backup & sync (#477: dialog-paired).
            commands::settings::export_settings_bundle,
            commands::settings::import_settings_bundle,
            commands::settings::mcp_generate_token,
            commands::settings::mcp_revoke_token,
            commands::settings::mcp_token_status,
            commands::settings::mcp_server_status,
            commands::settings::mcp_list_tools,
            commands::settings::get_settings_sync_state,
            commands::settings::set_settings_sync_target,
            commands::settings::notify_settings_changed,
            commands::settings::nc_probe_settings_bundle,
            commands::settings::nc_restore_settings_bundle,
            // Issue #165: URLhaus link safety.
            commands::mail::check_urls,
            commands::mail::debug_link_check,
            commands::mail::get_link_check_status,
            commands::mail::refresh_urlhaus_now,
            commands::mail::set_urlhaus_auth_key,
            commands::mail::delete_urlhaus_auth_key,
            commands::settings::set_logo_style,
            commands::settings::import_custom_theme,
            commands::settings::get_custom_theme_css,
            commands::settings::remove_custom_theme,
            commands::mail::check_mail_now,
            commands::calendar::dismiss_event_reminder,
            commands::calendar::snooze_event_reminder,
            commands::mail::get_total_unread,
            commands::mail::get_unread_counts_by_account,
            commands::system::quit_app,
            commands::system::answer_farewell,
            commands::settings::list_files_set_aside,
            commands::system::restart_app,
            // #229 — in-app updater
            commands::system::get_app_version,
            commands::updates::get_install_kind,
            commands::updates::check_app_update,
            commands::updates::download_app_update,
            commands::updates::install_app_update,
            // #254 — file-association entry points
            commands::system::take_pending_files_to_open,
            commands::mail::parse_eml_file,
            commands::mail::parse_eml_file_inline_images,
            commands::calendar::parse_ics_file,
            commands::system::open_default_apps_settings,
            autostart::set_autostart,
            autostart::is_autostart_enabled,
            // #294 — OS-level mailto handler cold-start drain
            commands::system::take_pending_mailto_urls,
            // #536 — per-window profile identity (title + icon)
            commands::system::set_window_identity,
            commands::system::start_window_drag,
            // #57 — end-to-end mail encryption: key management
            commands::crypto::pgp_import_private_key,
            commands::crypto::pgp_remove_private_key,
            commands::crypto::pgp_get_account_key_status,
            commands::crypto::pgp_import_public_key,
            commands::crypto::pgp_remove_public_key,
            commands::crypto::pgp_list_public_keys,
            commands::crypto::pgp_get_keys_for_email,
            // #341 — per-account "Unlock automatically" opt-in
            commands::crypto::pgp_enable_unlock_automatically,
            commands::crypto::pgp_disable_unlock_automatically,
            commands::crypto::pgp_has_unlock_automatically,
            // #338 — S/MIME (X.509) certificate storage + identity
            commands::crypto::smime_import_pkcs12,
            commands::crypto::smime_remove_private_cert,
            commands::crypto::smime_get_account_cert_status,
            commands::crypto::smime_enable_unlock_automatically,
            commands::crypto::smime_disable_unlock_automatically,
            commands::crypto::smime_has_unlock_automatically,
            commands::crypto::smime_import_public_cert,
            commands::crypto::smime_remove_public_cert,
            commands::crypto::smime_list_public_certs,
            commands::crypto::smime_get_certs_for_email,
            // #57 — on-demand decrypt for inbound PGP/MIME messages
            commands::crypto::decrypt_message,
            commands::crypto::try_auto_decrypt_message,
            commands::crypto::unlocks_automatically,
            // #534 — profile management
            commands::profiles::list_profiles,
            commands::profiles::get_current_profile,
            commands::profiles::create_profile,
            commands::profiles::update_profile,
            commands::profiles::delete_profile,
            commands::profiles::get_startup_mode,
            commands::profiles::set_startup_mode,
            // #535 — profile windows
            commands::profiles::open_profile_window,
            commands::profiles::switch_window_profile,
            commands::system::register_popout_window,
            commands::system::put_popout_payload,
            commands::system::take_popout_payload,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Unkai");
}
