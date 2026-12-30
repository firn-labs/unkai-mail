<script lang="ts">
  /**
   * StandaloneReminder — the *whole* contents of the popped-out
   * reminder window (#203 follow-up).  Mounted by `main.ts` when
   * the URL carries `?view=reminder`.
   *
   * Takes the payload the spawning window left for it, and closes
   * itself if there is none; otherwise shows
   * title / time / location / attendees and three action paths:
   *
   *   * Show event — emit a `reminder-show-event` Tauri event so
   *     the main window flips to the calendar view and opens
   *     this event's editor, then close ourselves.
   *   * Join meeting — open the meeting URL via `open_url`,
   *     dismiss + close.
   *   * Snooze — pick a "Remind me…" option from the
   *     dropdown; calls `snooze_event_reminder` with a UTC
   *     deadline computed from the choice and the event's
   *     start, then closes the window.  The next scan tick
   *     re-fires a synthetic reminder once that moment passes.
   *   * Dismiss — call `dismiss_event_reminder`, close.
   */

  import * as api from './api'
  import { onMount, onDestroy } from 'svelte'
  import Icon from './Icon.svelte'
  import Select from './Select.svelte'
  import { applyTheme, installSystemModeListener } from './theme'
  import {
    takeReminderPopoutPayload,
    type EventReminderPayload,
  } from './reminderPopupWindow'
  import { formatAttendees, formatLeadTime, formatReminderClock } from './reminderText'
  import { m } from '../paraglide/messages'

  let reminder = $state<EventReminderPayload | null>(null)
  let snoozeChoice = $state<SnoozeChoice>('')
  let unlistenSystemMode: (() => void) | null = null
  // Snooze options.  Each label maps to a callback that returns
  // the `snooze_until` UTC date (computed when the user clicks
  // Snooze, not at render time, so a long-open popup doesn't
  // schedule a stale moment).  An option is offered only when
  // its target moment is in the future for *this* event — e.g.
  // "15 min before" is hidden once the event starts in less
  // than 15 minutes.
  type SnoozeChoice =
    | ''
    | 'before-15'
    | 'before-10'
    | 'before-5'
    | 'at-start'

  function snoozeTargetUtc(choice: SnoozeChoice, eventStartIso: string): Date | null {
    if (!choice) return null
    const start = new Date(eventStartIso)
    switch (choice) {
      case 'before-15': return new Date(start.getTime() - 15 * 60_000)
      case 'before-10': return new Date(start.getTime() - 10 * 60_000)
      case 'before-5':  return new Date(start.getTime() - 5 * 60_000)
      case 'at-start':  return start
    }
  }

  function isSnoozeOptionAvailable(choice: SnoozeChoice, eventStartIso: string): boolean {
    if (!choice) return true
    const target = snoozeTargetUtc(choice, eventStartIso)
    if (!target) return false
    // Need a meaningful gap (>30 s) between now and the target,
    // otherwise the snooze would fire on the very next tick and
    // the option is just noise.
    return target.getTime() - Date.now() > 30_000
  }

  const SNOOZE_LABELS: { value: SnoozeChoice; label: string }[] = [
    { value: 'before-15', label: m.reminder_before({ minutes: 15 }) },
    { value: 'before-10', label: m.reminder_before({ minutes: 10 }) },
    { value: 'before-5', label: m.reminder_before({ minutes: 5 }) },
    { value: 'at-start', label: m.reminder_at_start() },
  ]
  const snoozeOptions = $derived.by(() => {
    const start = reminder?.start
    return start ? SNOOZE_LABELS.filter((o) => isSnoozeOptionAvailable(o.value, start)) : []
  })

  async function closeSelf() {
    const { getCurrentWebviewWindow } = await import(
      '@tauri-apps/api/webviewWindow'
    )
    void getCurrentWebviewWindow().close()
  }

  async function dismiss() {
    if (reminder) {
      void api.calendar.dismissEventReminder({ key: reminder.key }).catch(
        () => {},
      )
    }
    await closeSelf()
  }

  async function showEvent() {
    if (!reminder) return await closeSelf()
    // Two steps:
    //   1. Raise the OWNING profile's window (#535) — the popup
    //      resolves to its parent's profile via the registry, so
    //      `open_profile_window` focuses (or re-creates) the right
    //      shell even when another profile's window was used more
    //      recently.  Raising happens on the Rust side because
    //      JS-side `setFocus()` from a non-foreground window is
    //      unreliable on Windows (`SetForegroundWindow` lock).
    //   2. Emit the cross-window `reminder-show-event` so the
    //      shell's listener flips to the calendar view and threads
    //      the event id through to CalendarView.
    try {
      const profileId = await api.profiles.getCurrentProfile()
      await api.profiles.openProfileWindow({ id: profileId })
    } catch (err) {
      console.warn('raising the profile window failed', err)
    }
    await api.emitAppEventToParent('reminder-show-event', { eventId: reminder.eventId })
    void api.calendar.dismissEventReminder({ key: reminder.key }).catch(
      () => {},
    )
    await closeSelf()
  }

  async function joinMeeting() {
    if (!reminder?.meetingUrl) return await closeSelf()
    void api.system.openUrl({ url: reminder.meetingUrl }).catch((err) =>
      console.warn('open_url for reminder popup failed', err),
    )
    void api.calendar.dismissEventReminder({ key: reminder.key }).catch(
      () => {},
    )
    await closeSelf()
  }

  async function snooze() {
    if (!reminder || !snoozeChoice) return
    const target = snoozeTargetUtc(snoozeChoice, reminder.start)
    if (!target) return
    void api.calendar.snoozeEventReminder({
      key: reminder.key,
      snoozeUntilIso: target.toISOString(),
    }).catch((err) => console.warn('snooze_event_reminder failed', err))
    await closeSelf()
  }

  onMount(() => {
    // Theme bootstrap so the popout matches the user's chosen
    // Skeleton theme + light/dark mode.  Same shape as
    // StandaloneCompose / StandaloneMail — pull the prefs from
    // the backend, set the `data-theme` + `data-mode`
    // attributes on `<html>`, then install the system-mode
    // listener so a runtime theme switch in the main app also
    // ripples to this window.
    void (async () => {
      try {
        const prefs = await api.settings.getAppSettings()
        applyTheme(prefs.theme_name, prefs.theme_mode)
        unlistenSystemMode = installSystemModeListener(
          prefs.theme_mode,
          prefs.theme_name,
        )
      } catch (e) {
        console.warn('get_app_settings failed in standalone reminder', e)
      }
    })()

    void takeReminderPopoutPayload().then((payload) => {
      // Nothing to show: don't leave an empty popup on screen.
      if (payload) reminder = payload
      else void closeSelf()
    })
  })

  /**
   * Esc handler for the popup (#192).  Wired via
   * `<svelte:window onkeydown>` in the template.  Routes
   * through `dismiss()` so the backend
   * `dismiss_event_reminder` IPC fires — pressing Esc is
   * treated the same as clicking the X in the header, not as
   * "I want to be reminded again".
   */
  function onReminderKeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape') return
    e.preventDefault()
    void dismiss()
  }

  onDestroy(() => {
    unlistenSystemMode?.()
  })
</script>

<svelte:window onkeydown={onReminderKeydown} />

<svelte:head>
  <title>{reminder?.summary || m.reminder_window_title()}</title>
</svelte:head>

<!-- The window is the card.  It has no frame, so the whole of it can be
     dragged. -->
<div class="flex h-screen w-screen flex-col gap-3.5 overflow-hidden bg-sheet p-5 text-ink select-none" data-tauri-drag-region>
  {#if !reminder}
    <p class="uk-m m-auto">{m.shell_loading()}</p>
  {:else}
    <div class="flex min-h-0 flex-1 items-start gap-3.5" data-tauri-drag-region>
      <span class="grid size-10 flex-none place-items-center rounded-full bg-warn-bg text-warn"><Icon name="calendar" size={20} /></span>
      <div class="uk-col min-w-0 flex-1 gap-0.5" data-tauri-drag-region>
        <h1 class="line-clamp-2 text-base leading-[22px] font-semibold wrap-break-word">{reminder.summary || m.reminder_untitled()}</h1>
        <p class="uk-s2">
          {m.reminder_heading({ when: formatLeadTime(reminder.minutesBefore) })}<br />
          {formatReminderClock(reminder.start)}–{formatReminderClock(reminder.end)}
        </p>
        {#if reminder.location}<p class="uk-sm uk-m uk-el" title={reminder.location}>{reminder.location}</p>{/if}
        {#if reminder.attendees.length > 0}<p class="uk-sm uk-m line-clamp-2">{formatAttendees(reminder.attendees)}</p>{/if}
      </div>
      <button type="button" class="uk-ib t -mt-1 -mr-1.5" onclick={dismiss} aria-label={m.reminder_dismiss_label()} title={m.reminder_dismiss()}>
        <Icon name="close" size={16} />
      </button>
    </div>
    <div class="uk-r flex-none">
      <Select
        size="sm"
        class="min-w-0 flex-1"
        ariaLabel={m.reminder_snooze_label()}
        placeholder={m.reminder_snooze_placeholder()}
        bind:value={snoozeChoice}
        options={snoozeOptions}
      />
      <button type="button" class="uk-btn sml" disabled={!snoozeChoice} onclick={snooze}>{m.reminder_snooze()}</button>
    </div>
    <div class="uk-r flex-none">
      {#if reminder.meetingUrl}
        <button type="button" class="uk-btn sml pri" onclick={joinMeeting}>{m.reminder_join()}</button>
      {/if}
      <button type="button" class="uk-btn sml" onclick={showEvent}>{m.reminder_show_event()}</button>
    </div>
  {/if}
</div>
