<script lang="ts">
  /**
   * DatePicker — the one panel to pick a day, a time or both from.  Fields
   * show it through `DateField`, `TimeField` and `DateTimeField`; a button
   * can open it on its own:
   *
   *   {#if open}
   *     <DatePicker
   *       kind="datetime"
   *       anchor={button}
   *       suggestions={REMINDER_TIMES}
   *       confirm={m.mail_reminder_set_custom()}
   *       onchoose={(at) => remind(at)}
   *       onclose={() => (open = false)}
   *     />
   *   {/if}
   *
   * It opens below the anchor, or above it if there is more room.  It lies
   * in the browser's top layer, so a dialog, a menu or the edge of the window
   * can't cut it off.  It stays a DOM child of where it is written, which
   * keeps "click outside closes" of a menu around it working.
   */

  import { tick, untrack, type Snippet } from 'svelte'
  import type { Attachment } from 'svelte/attachments'
  import CalendarSheet from './CalendarSheet.svelte'
  import TimeColumns from './TimeColumns.svelte'
  import { anchorRect, layoutViewport } from './coords'
  import { localDate, splitDateTime, timeFor } from './dateInput'
  import { suggestionsWithin, type Suggestion } from './dateSuggestions'
  import { closePickerOnEscape } from './dialogs'
  import { placePanel } from './dropdown'
  import { PICKER_KINDS, type PickerKind } from './pickerKinds'
  import { m } from '../paraglide/messages'

  interface Props {
    kind: PickerKind
    /** Where it opens.  A click on it doesn't close the picker, and the focus
     *  goes back to it, or to the input in it. */
    anchor: HTMLElement
    id?: string
    /** Says what it is for; the kind has a text of its own. */
    label?: string
    /** Changes with every pick.  Leave it out if only the choice counts. */
    value?: string
    suggestions?: Suggestion[]
    /** Suggestions before or after these values aren't offered. */
    min?: string
    max?: string
    /** Offers to empty the value. */
    clearable?: boolean
    /** Text of a button that chooses what was picked. */
    confirm?: string
    /** The focus goes into the picker.  A field keeps it. */
    autofocus?: boolean
    /** The user is done: clicked a suggestion, or `confirm`. */
    onchoose?: (at: Date) => void
    onclose: () => void
    /** A line above the buttons. */
    note?: Snippet
    /** Another button at the end, such as "Remove". */
    action?: Snippet
  }

  let {
    kind,
    anchor,
    id,
    label,
    value = $bindable(''),
    suggestions = [],
    min,
    max,
    clearable = false,
    confirm,
    autofocus = true,
    onchoose,
    onclose,
    note,
    action,
  }: Props = $props()

  const rules = $derived(PICKER_KINDS[kind])
  const offered = $derived(suggestionsWithin(suggestions, rules.valueOf, { min, max }))
  const parts = $derived(splitDateTime(value))
  let panel: HTMLDivElement | undefined = $state()

  $effect(() => {
    if (untrack(() => autofocus)) {
      void tick().then(() => panel?.querySelector<HTMLElement>('[data-start]')?.focus())
    }
  })

  function close() {
    // First, as the picker is gone afterwards.
    const input = anchor.querySelector('input')
    ;(input ?? anchor).focus()
    onclose()
  }

  /** The day is the end of it, except if a time belongs to it. */
  function pickDay(day: string) {
    if (kind === 'datetime') {
      value = `${day}T${parts.time || timeFor(day)}`
    } else {
      value = day
      close()
    }
  }

  function pickTime(time: string) {
    value = kind === 'datetime' ? `${parts.date || localDate(new Date())}T${time}` : time
  }

  function choose(at: Date | null) {
    if (!at) return
    value = rules.valueOf(at)
    close()
    onchoose?.(at)
  }

  /** Shows it at the anchor, for as long as it is there. */
  const atAnchor: Attachment<HTMLElement> = (el) => {
    const isOurs = (target: Node) => el.contains(target) || anchor.contains(target)
    const place = () => {
      const viewport = layoutViewport()
      el.style.maxWidth = `${viewport.width - 16}px`
      el.style.maxHeight = `${viewport.height - 16}px`
      const { left, top } = placePanel(
        anchorRect(anchor),
        { width: el.offsetWidth, height: el.offsetHeight },
        viewport,
      )
      el.style.left = `${left}px`
      el.style.top = `${top}px`
    }
    const onScroll = (e: Event) => {
      if (!(e.target instanceof Node && el.contains(e.target))) place()
    }
    const onDown = (e: MouseEvent) => {
      // Not at once: what lies below asks whether a picker is open, to not
      // close itself with the same click.
      if (e.target instanceof Node && !isOurs(e.target)) setTimeout(onclose)
    }
    const onFocusOut = (e: FocusEvent) => {
      // Without a target the window lost the focus, or the click hit nothing.
      if (e.relatedTarget instanceof Node && !isOurs(e.relatedTarget)) onclose()
    }
    // Webviews without the popover API get a plain fixed panel.
    el.showPopover?.()
    place()
    const resized = new ResizeObserver(place)
    resized.observe(el)
    window.addEventListener('resize', place)
    window.addEventListener('scroll', onScroll, true)
    window.addEventListener('mousedown', onDown, true)
    for (const part of [el, anchor]) part.addEventListener('focusout', onFocusOut)
    return () => {
      resized.disconnect()
      window.removeEventListener('resize', place)
      window.removeEventListener('scroll', onScroll, true)
      window.removeEventListener('mousedown', onDown, true)
      for (const part of [el, anchor]) part.removeEventListener('focusout', onFocusOut)
    }
  }
</script>

<!-- `text-ink` is required: the browser gives popover elements their own text
     colour, which ignores the theme. -->
<div
  bind:this={panel}
  {id}
  popover="manual"
  style="inset: auto"
  class="uk-menu fixed! m-0! min-w-0! overflow-auto border-0! p-2.5! text-ink"
  role="dialog"
  tabindex="-1"
  data-picker
  aria-label={label ?? rules.label()}
  {@attach atAnchor}
  {@attach closePickerOnEscape(close)}
>
  <div class="flex gap-3">
    {#if kind !== 'time'}
      <CalendarSheet value={parts.date} onpick={pickDay} />
    {/if}
    {#if kind !== 'date'}
      <TimeColumns value={kind === 'time' ? value : parts.time} start={kind === 'time'} onpick={pickTime} onclose={close} />
    {/if}
  </div>
  <!-- As wide as what is above, and not wider because of a long text. -->
  <div class="uk-col w-0 min-w-full gap-2">
    {#if note}
      <div class="uk-sm uk-m mt-2">{@render note()}</div>
    {/if}
    {#if offered.length || clearable || confirm || action}
      <div class="uk-r mt-2 flex-wrap gap-1.5!">
        {#each offered as { label, at } (label)}
          <button type="button" class="uk-btn sml px-2.5!" onclick={() => choose(at(new Date()))}>{label()}</button>
        {/each}
        <!-- To the right, also in a line of their own. -->
        <div class="uk-r ml-auto flex-wrap justify-end gap-1.5!">
          {@render action?.()}
          {#if clearable && value}
            <button
              type="button"
              class="uk-btn q sml px-2.5!"
              onclick={() => {
                value = ''
                close()
              }}
            >
              {m.date_field_clear()}
            </button>
          {/if}
          {#if confirm}
            <button type="button" class="uk-btn pri sml" disabled={!value} onclick={() => choose(rules.momentOf(value))}>{confirm}</button>
          {/if}
        </div>
      </div>
    {/if}
  </div>
</div>
