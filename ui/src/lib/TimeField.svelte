<script lang="ts">
  /**
   * TimeField — split hour / minute dropdown time picker (#126).
   *
   * Replaces the native `<input type="time">` for consistency
   * with `DateField` (calendar-grid popover).  Click / focus
   * opens a popover with TWO scrollable columns side by side:
   * hours `00 … 23` on the left, minutes `00 … 59` on the
   * right.  Picking from one column updates the matching half
   * of the value and leaves the popover open so the user can
   * dial in the other half.  Clicking outside, hitting Escape,
   * or pressing Enter closes the popover.  The text input
   * itself stays editable for power users who'd rather type
   * "08:45" directly.
   *
   * Value is `HH:MM` so it round-trips through the existing
   * `fromLocalSplit` helper in EventEditor unchanged and slots
   * straight into TasksView's reminder serialiser.
   */

  import Icon from './Icon.svelte'
  import { onMount, tick } from 'svelte'
  import { m } from '../paraglide/messages'

  let {
    value = $bindable(''),
    id,
    ariaLabel,
  }: {
    value?: string
    id?: string
    ariaLabel?: string
  } = $props()

  let open = $state(false)
  let anchor: HTMLDivElement | undefined = $state()
  let hourListEl: HTMLUListElement | undefined = $state()
  let minuteListEl: HTMLUListElement | undefined = $state()
  // Stable id for the combobox / popover `aria-controls` link.
  const popoverId = `timefield-popover-${crypto.randomUUID()}`

  /** 24 entries — `'00'` … `'23'`.  Pre-computed once at module
   *  init so the popover render is just a string-list iteration. */
  const HOURS: string[] = (() => {
    const out: string[] = []
    for (let h = 0; h < 24; h++) out.push(String(h).padStart(2, '0'))
    return out
  })()

  /** 60 entries — `'00'` … `'59'`.  Same shape as `HOURS` so the
   *  two columns render with identical row geometry. */
  const MINUTES: string[] = (() => {
    const out: string[] = []
    for (let m = 0; m < 60; m++) out.push(String(m).padStart(2, '0'))
    return out
  })()

  /** Split the bound `value` into its two halves, defaulting
   *  unset / malformed input to `'00'` so the popover always has
   *  *something* highlighted as selected.  The empty-value case
   *  treats both halves as unset (we render no row as selected
   *  but still default-scroll to 00 on open). */
  function splitValue(v: string): { h: string; m: string } {
    if (!v) return { h: '00', m: '00' }
    const [rawH = '', rawM = ''] = v.split(':')
    const h = rawH.padStart(2, '0').slice(0, 2)
    const m = rawM.padStart(2, '0').slice(0, 2)
    return {
      h: /^\d{2}$/.test(h) ? h : '00',
      m: /^\d{2}$/.test(m) ? m : '00',
    }
  }

  /** `true` iff the input is truly empty — drives the "no row
   *  selected" highlight state so an opening popover doesn't
   *  visually pre-commit the user to 00:00. */
  const isUnset = $derived(value === '')
  const selectedH = $derived(splitValue(value).h)
  const selectedM = $derived(splitValue(value).m)

  function pickHour(h: string) {
    // Pulling from the *current* value (not the `selectedM`
    // derived) keeps the write atomic — `value = ...` triggers
    // exactly one bound-state assignment.  Default the minute
    // half to '00' the first time the user touches the picker
    // on a previously-empty field.
    const { m } = splitValue(value)
    value = `${h}:${m}`
  }
  function pickMinute(m: string) {
    const { h } = splitValue(value)
    value = `${h}:${m}`
  }

  function onInputKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      open = false
    } else if (e.key === 'Enter') {
      open = false
    } else if (e.key === 'ArrowDown' && !open) {
      open = true
    }
  }

  // Auto-scroll both columns to the currently-selected row when
  // the popover opens, so the user lands on something familiar
  // instead of always at 00.  Runs after `tick()` so the
  // `bind:this` refs are settled.
  $effect(() => {
    if (!open) return
    void tick().then(() => {
      const hEl = hourListEl?.querySelector(`[data-slot="${selectedH}"]`)
      if (hEl instanceof HTMLElement) hEl.scrollIntoView({ block: 'center' })
      const mEl = minuteListEl?.querySelector(`[data-slot="${selectedM}"]`)
      if (mEl instanceof HTMLElement) mEl.scrollIntoView({ block: 'center' })
    })
  })

  // Outside-click closes.  Same idiom as DateField / the broader
  // popover-dismissal convention from CLAUDE.md.
  onMount(() => {
    function onClick(e: MouseEvent) {
      if (!open || !anchor) return
      if (!anchor.contains(e.target as Node)) open = false
    }
    document.addEventListener('mousedown', onClick)
    return () => document.removeEventListener('mousedown', onClick)
  })
</script>

{#snippet column(label: string, values: string[], chosen: string, pick: (value: string) => void, bind: (el: HTMLUListElement | undefined) => void)}
  <div class="flex flex-col">
    <div class="uk-m pb-1 text-center text-xs">{label}</div>
    <ul class="max-h-56 w-16 overflow-y-auto" role="listbox" aria-label={label} {@attach (el) => { bind(el as HTMLUListElement); return () => bind(undefined) }}>
      {#each values as value (value)}
        {const on = $derived(!isUnset && value === chosen)}
        <li
          role="option"
          aria-selected={on}
          data-slot={value}
          class={[
            'cursor-pointer rounded-lg px-3 py-1 text-center text-sm',
            on ? 'bg-(--uk-acc) font-semibold text-(--uk-acc-ink)' : 'hover:bg-(--uk-hover)',
          ]}
          onmousedown={(e) => {
            e.preventDefault()
            pick(value)
          }}
        >
          {value}
        </li>
      {/each}
    </ul>
  </div>
{/snippet}

<div class="relative" bind:this={anchor}>
  <input
    {id}
    type="text"
    inputmode="numeric"
    pattern="[0-9]{'{1,2}'}:[0-9]{'{2}'}"
    placeholder={m.time_field_placeholder()}
    aria-label={ariaLabel}
    role="combobox"
    aria-haspopup="dialog"
    aria-expanded={open}
    aria-controls={popoverId}
    autocomplete="off"
    class="uk-fld pr-9!"
    bind:value
    onfocus={() => (open = true)}
    onclick={() => (open = true)}
    onkeydown={onInputKey}
  />
  <span class="uk-m pointer-events-none absolute top-1/2 right-3 -translate-y-1/2"><Icon name="time" size={16} /></span>

  {#if open}
    <div id={popoverId} class="uk-menu z-50! mt-1 flex! min-w-0! flex-row! gap-1 p-2!" role="dialog" data-picker aria-label={m.time_field_pick()}>
      {@render column(m.time_field_hours(), HOURS, selectedH, pickHour, (el) => (hourListEl = el))}
      {@render column(m.time_field_minutes_short(), MINUTES, selectedM, pickMinute, (el) => (minuteListEl = el))}
    </div>
  {/if}
</div>
