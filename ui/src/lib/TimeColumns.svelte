<script lang="ts">
  /**
   * TimeColumns — hours and minutes next to each other to pick a time from.
   * Picking one keeps the other, and the first pick of an empty field starts
   * at the full hour.
   *
   * Keyboard: up and down change the number, left and right the column.
   */

  import type { Attachment } from 'svelte/attachments'
  import { m } from '../paraglide/messages'

  interface Props {
    /** `HH:MM`, empty if there is none. */
    value: string
    /** Gets the focus when the panel opens. */
    start?: boolean
    onpick: (time: string) => void
    onclose: () => void
  }
  let { value, start = false, onpick, onclose }: Props = $props()

  const uid = $props.id()
  const upTo = (n: number) => Array.from({ length: n }, (_, i) => String(i).padStart(2, '0'))
  const columns = [
    { label: m.time_field_hours(), values: upTo(24) },
    { label: m.time_field_minutes_short(), values: upTo(60) },
  ]
  const picked = $derived(/^\d{2}:\d{2}$/.test(value) ? value.split(':') : [])

  function pick(column: number, number: string) {
    const [hour = '00', minute = '00'] = picked
    onpick(column === 0 ? `${number}:${minute}` : `${hour}:${number}`)
  }

  function onkeydown(e: KeyboardEvent & { currentTarget: HTMLElement }, column: number) {
    const { values } = columns[column]
    const at = values.indexOf(picked[column])
    const last = values.length - 1
    const to = {
      ArrowDown: at === last ? 0 : at + 1,
      ArrowUp: at <= 0 ? last : at - 1,
      Home: 0,
      End: last,
      PageDown: Math.min(last, at + 5),
      PageUp: Math.max(0, at - 5),
    }[e.key]
    if (to !== undefined) pick(column, values[to])
    else if (e.key === 'Enter' || e.key === ' ') onclose()
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      const lists = e.currentTarget.closest('[data-columns]')?.querySelectorAll<HTMLElement>('[role="listbox"]')
      lists?.[1 - column]?.focus()
    } else return
    e.preventDefault()
  }

  /** Keeps the picked number in view, at first in the middle. */
  const inView = (number: string | undefined): Attachment<HTMLElement> => {
    return (list) => {
      const option = list.querySelector<HTMLElement>(`[data-n="${number ?? '08'}"]`)
      if (!option) return
      // Not `scrollIntoView`, which would also move what is around the panel.
      const top = option.offsetTop - list.offsetTop
      const hidden = top < list.scrollTop || top + option.offsetHeight > list.scrollTop + list.clientHeight
      if (hidden) list.scrollTop = top - (list.clientHeight - option.offsetHeight) / 2
    }
  }
</script>

<div class="flex gap-1" data-columns>
  {#each columns as { label, values }, column (label)}
    <div>
      <div class="uk-m pb-1 text-center text-xs">{label}</div>
      <div
        class="uk-mm l h-[224px] w-14 grid-cols-1 content-start gap-0! overflow-y-auto"
        role="listbox"
        tabindex="0"
        aria-label={label}
        aria-activedescendant={picked[column] && `${uid}-${column}-${picked[column]}`}
        data-start={(start && column === 0) || undefined}
        onkeydown={(e) => onkeydown(e, column)}
        {@attach inView(column === 0 ? picked[0] : (picked[1] ?? '00'))}
      >
        {#each values as number (number)}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <div
            id="{uid}-{column}-{number}"
            role="option"
            tabindex="-1"
            aria-selected={number === picked[column]}
            data-n={number}
            class={['flex-none cursor-pointer tabular-nums', number === picked[column] && 'on']}
            onclick={() => pick(column, number)}
          >
            {number}
          </div>
        {/each}
      </div>
    </div>
  {/each}
</div>
