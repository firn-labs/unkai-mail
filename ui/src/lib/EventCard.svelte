<script lang="ts">
  /**
   * EventCard — what opens on a click on an event of the day: when and where
   * it is, joining the meeting, and the way to the calendar.  The line of the
   * day and the bar at the right place it next to the event.
   */

  import type { Attachment } from 'svelte/attachments'
  import * as api from './api'
  import type { EventCardData } from './calendarEvents'
  import { closeOnEscape } from './dialogs'
  import { m } from '../paraglide/messages'

  interface Props {
    event: EventCardData
    /** Where the card goes. */
    class: string
    style: string
    /** Runs on the card, for what the place needs. */
    place?: Attachment<HTMLElement>
    onclose: () => void
    onopencalendar: () => void
  }
  let { event, class: className, style, place, onclose, onopencalendar }: Props = $props()

  // One tick later, or the click that opened the card closes it.
  $effect(() => {
    const close = () => onclose()
    const timer = setTimeout(() => document.addEventListener('mousedown', close), 0)
    return () => {
      clearTimeout(timer)
      document.removeEventListener('mousedown', close)
    }
  })

  /** The keyboard goes on in the card, and afterwards where it was. */
  function takeFocus(el: HTMLElement) {
    const before = document.activeElement
    el.focus({ preventScroll: true })
    return () => {
      if (document.activeElement === document.body && before instanceof HTMLElement) before.focus({ preventScroll: true })
    }
  }

  function join(url: string) {
    onclose()
    void api.system.openUrl({ url }).catch((e) => console.warn('open_url for a meeting failed', e))
  }
</script>

<div
  class={['uk-menu w-[340px] gap-3 p-4 outline-none', className]}
  {style}
  role="dialog"
  tabindex="-1"
  aria-label={event.title}
  onmousedown={(e) => e.stopPropagation()}
  {@attach closeOnEscape(() => onclose())}
  {@attach place}
  {@attach takeFocus}
>
  <div class="uk-col gap-0.5">
    <b class="text-base font-semibold leading-[22px] wrap-anywhere">{event.title}</b>
    <span class="uk-s2">{event.time}</span>
    {#if event.place}<span class="uk-sm uk-m wrap-anywhere">{event.place}</span>{/if}
  </div>
  <div class="uk-r">
    {#if event.url}
      {const url = $derived(event.url)}
      <button class="uk-btn pri sml" onclick={() => join(url)}>{m.horizon_join()}</button>
    {/if}
    <button
      class="uk-btn sml"
      onclick={() => {
        onclose()
        onopencalendar()
      }}
    >
      {m.horizon_open_calendar()}
    </button>
  </div>
</div>
