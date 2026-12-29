<script lang="ts">
  /**
   * StandaloneMail — entry component for a popped-out mail window
   * (Issue #104).  Wraps `MailView` with no sidebar / mail-list
   * chrome so the message gets the entire window, and routes
   * Reply / Reply All / Forward through Tauri events so the
   * existing Compose flow runs in the *main* window (where
   * autocomplete state, signatures, draft folder lookup all live)
   * without us having to re-implement Compose here.
   *
   * Archive / Delete / Edit-draft close this window after
   * completing — once the message is gone there's nothing left
   * for the standalone reader to show.
   *
   * URL contract: `?view=mail&account=<id>&folder=<name>&uid=<n>`
   * is set by `openMailInStandaloneWindow` in the helper module.
   * `main.ts` routes the query into our props.
   */

  import * as api from './api'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import MailView from './MailView.svelte'
  import { type DecryptableMail, DecryptPrompt } from './decryptPrompt.svelte'
  import DecryptPromptDialog from './DecryptPromptDialog.svelte'
  import ForwardAttachmentsDialog from './ForwardAttachmentsDialog.svelte'
  import { applyTheme, installSystemModeListener } from './theme'

  // The rest of the mail is only passed on to the main window.
  type EmailPayload = DecryptableMail

  let {
    accountId,
    folder = 'INBOX',
    uid,
  }: {
    accountId: string
    folder?: string
    uid: number
  } = $props()

  // Mirror the main app's preferences so the standalone reader picks
  // up the user's chosen Skeleton theme + light/dark mode + the
  // white-canvas preference instead of falling back to defaults.
  // Best-effort — if `get_app_settings` fails (race on first launch,
  // backend hiccup) we keep the defaults already on `<html>`.
  let forceWhiteBackground = $state(true)
  let autoLoadRemoteImages = $state(false)
  $effect(() => {
    let unlistenSystem: (() => void) | null = null
    void (async () => {
      try {
        const prefs = await api.settings.getAppSettings()
        forceWhiteBackground = prefs.mail_html_white_background ?? true
        autoLoadRemoteImages = prefs.auto_load_remote_images ?? false
        applyTheme(prefs.theme_name, prefs.theme_mode)
        unlistenSystem = installSystemModeListener(
          prefs.theme_mode,
          prefs.theme_name,
        )
      } catch (e) {
        console.warn('get_app_settings failed in standalone window', e)
      }
    })()
    return () => {
      unlistenSystem?.()
    }
  })

  // Replying to an encrypted mail may need the passphrase.  Asking here
  // instead of in the main window keeps the question on the screen where
  // the user clicked (#341).
  type ComposeKind = 'reply' | 'reply-all' | 'forward'
  const decryptPrompt = new DecryptPrompt()

  // #341 — same window-locality rule for the "include original
  // attachments?" prompt (#329).  Previously this fired from the
  // main window's `buildForwardInitialForPopout`, so the user
  // clicked Forward in the popout, answered a passphrase prompt
  // here, then had to switch monitors to find the include-or-not
  // modal in the main window.  Owning it locally too means a
  // popped-out forward never bounces focus until the resulting
  // Compose actually opens.
  let pendingIncludeAttachmentsPrompt = $state<{
    count: number
    resolve: (include: boolean) => void
  } | null>(null)

  function resolveIncludeAttachmentsPrompt(include: boolean) {
    if (!pendingIncludeAttachmentsPrompt) return
    const { resolve } = pendingIncludeAttachmentsPrompt
    pendingIncludeAttachmentsPrompt = null
    resolve(include)
  }

  function promptIncludeAttachments(count: number): Promise<boolean> {
    return new Promise((resolve) => {
      pendingIncludeAttachmentsPrompt = { count, resolve }
    })
  }

  // Compose actions: emit a Tauri event the main window listens for.
  // The event payload mirrors the `Email` shape Compose's reply /
  // forward init expects, so the main window can splat it straight
  // into `openCompose`.  We don't focus the main window here — the
  // user just clicked a button in *this* window, so they know it
  // popped a Compose somewhere; jumping focus would be jarring.
  async function emitCompose(kind: ComposeKind, mail: EmailPayload) {
    try {
      const ready = await decryptPrompt.decrypt(mail, kind)
      if (!ready) return
      // #341 — for a forward that carries attachments, ask the
      // include/skip question *here* so the modal sits next to the
      // popout the user just clicked Forward on.  Default
      // ("Forward without" on backdrop / Escape dismiss) matches
      // the in-window flow.  Reply / Reply All never propagate the
      // source attachments, so we skip the prompt for those kinds.
      // `null` for `includeAttachments` is the "no question
      // needed" signal so the main window can route accordingly
      // without re-prompting.
      let includeAttachments: boolean | null = null
      if (kind === 'forward') {
        const count = ready.mail.attachments?.length ?? 0
        if (count > 0) {
          includeAttachments = await promptIncludeAttachments(count)
        }
      }
      await api.emitAppEventToParent('compose-from-mail', {
        kind,
        mail: ready.mail,
        pgpPassphrase: ready.passphrase,
        includeAttachments,
      })
    } catch (e) {
      console.warn(`compose-from-mail (${kind}) emit failed`, e)
    }
  }

  function onReply(mail: EmailPayload) {
    void emitCompose('reply', mail)
  }
  function onReplyAll(mail: EmailPayload) {
    void emitCompose('reply-all', mail)
  }
  function onForward(mail: EmailPayload) {
    void emitCompose('forward', mail)
  }
  // #304 — "Respond with meeting" from a popped-out mail.  The
  // EventEditor lives in the main window (app-level surface), so
  // we just forward the message and let App.svelte open the
  // editor and remember that the trigger came from a popout —
  // the resulting Compose ends up as its own popped-out window.
  function onRespondWithMeeting(mail: EmailPayload) {
    void api.emitAppEventToParent('respond-with-meeting-from-mail', { mail }).catch((e) => {
      console.warn('respond-with-meeting-from-mail emit failed', e)
    })
  }
  function onEditDraft(mail: EmailPayload) {
    void api.emitAppEventToParent('edit-draft-from-mail', { mail }).catch((e) => {
      console.warn('edit-draft-from-mail emit failed', e)
    })
  }
  function closeWindow() {
    void getCurrentWindow().close()
  }
</script>

<div class="h-screen flex flex-col bg-surface-50 dark:bg-surface-900">
  <MailView
    {accountId}
    {folder}
    {uid}
    {forceWhiteBackground}
    {autoLoadRemoteImages}
    inStandaloneWindow={true}
    onreply={onReply}
    onreplyall={onReplyAll}
    onforward={onForward}
    onrespondwithmeeting={onRespondWithMeeting}
    oneditdraft={onEditDraft}
    onmessageremoved={closeWindow}
  />
</div>

{#if pendingIncludeAttachmentsPrompt}
  <ForwardAttachmentsDialog
    count={pendingIncludeAttachmentsPrompt.count}
    onanswer={resolveIncludeAttachmentsPrompt}
  />
{/if}
<DecryptPromptDialog prompt={decryptPrompt} />
