<script lang="ts">
  /**
   * EmojiPicker — the app's one way to pick an emoji (#176): groups, search,
   * skin colours, and first the ones the user picks most.  Names, search
   * words and everything else come with the app, see `emoji/emojis.ts`.
   *
   * Keyboard: the arrow down goes from the search into the emojis, the
   * arrows move there, Enter picks.
   */

  import { tick, untrack } from 'svelte'
  import type { Attachment } from 'svelte/attachments'
  import Icon, { type IconName } from './Icon.svelte'
  import SearchInput from './SearchInput.svelte'
  import {
    countPick, inTone, loadEmojis, mostPicked, opensWithUsed, parseHabits, searchEmojis, SKIN_TONES,
    type Emoji, type EmojiGroup, type EmojiHabits, type SkinTone,
  } from './emoji/emojis'
  import { closePickerOnEscape } from './dialogs'
  import { CELL, columnsIn, numbersInPage } from './emoji/emojiGrid'
  import { canDraw, prepareEmojis } from './emoji/emojiSupport'
  import { profileScopedKey } from './profileLocalStorage'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Props {
    /** The emoji that is set now. */
    value?: string | null
    widthClass?: string
    /** Offers "No emoji". */
    allowClear?: boolean
    /** Puts the cursor into the search.  Not where the picker is only a part
     *  of a form. */
    autofocus?: boolean
    onpick: (emoji: string | null) => void
    /** For a picker that can be closed: Escape closes it, and not the dialog
     *  around it. */
    onclose?: () => void
  }
  let { value = null, widthClass = 'w-80', allowClear = true, autofocus = true, onpick, onclose }: Props = $props()

  type Tab = 'used' | EmojiGroup
  const TABS: { id: Tab; icon: IconName; label: () => string }[] = [
    { id: 'used', icon: 'time', label: m.emoji_picker_group_used },
    { id: 'smileys', icon: 'emoji', label: m.emoji_picker_group_smileys },
    { id: 'people', icon: 'contacts', label: m.emoji_picker_group_people },
    { id: 'nature', icon: 'leaf', label: m.emoji_picker_group_nature },
    { id: 'food', icon: 'cup', label: m.emoji_picker_group_food },
    { id: 'travel', icon: 'plane', label: m.emoji_picker_group_travel },
    { id: 'activities', icon: 'gamepad', label: m.emoji_picker_group_activities },
    { id: 'objects', icon: 'light-bulb', label: m.emoji_picker_group_objects },
    { id: 'symbols', icon: 'heart', label: m.emoji_picker_group_symbols },
    { id: 'flags', icon: 'flag', label: m.emoji_picker_group_flags },
  ]
  const TONE_NAMES = [
    m.emoji_picker_tone_0, m.emoji_picker_tone_1, m.emoji_picker_tone_2,
    m.emoji_picker_tone_3, m.emoji_picker_tone_4, m.emoji_picker_tone_5,
  ]
  const HAND = { char: '✋', tones: 1 as const }

  const habitsKey = () => profileScopedKey('emojis')
  function readHabits(): EmojiHabits {
    const key = habitsKey()
    return parseHabits(key && localStorage.getItem(key))
  }
  function saveHabits(next: EmojiHabits) {
    habits = next
    const key = habitsKey()
    if (key) localStorage.setItem(key, JSON.stringify(next))
  }

  let habits = $state.raw(readHabits())
  const emojis = loadEmojis(getLocale())
  // The other groups, while the user looks at the first one.
  void prepareEmojis(getLocale())
  let tab = $state<Tab>(untrack(() => (opensWithUsed(habits) ? 'used' : 'smileys')))
  let query = $state('')
  let tonesOpen = $state(false)
  let searchEl = $state<HTMLInputElement | null>(null)
  let grid: HTMLDivElement | undefined = $state()
  /** The emoji the keyboard is on. */
  let at = $state(0)
  let width = $state(0)
  let height = $state(0)
  let scrollTop = $state(0)
  const columns = $derived(columnsIn(width))
  const firstRow = $derived(Math.floor(scrollTop / CELL))
  $effect(() => {
    void [query, tab]
    at = 0
    if (grid) grid.scrollTop = 0
  })
  $effect(() => {
    if (untrack(() => autofocus)) searchEl?.focus()
  })

  function shownOf(all: Emoji[]): Emoji[] {
    const found = query.trim()
      ? searchEmojis(all, query)
      : tab === 'used' ? mostPicked(all, habits) : all.filter((e) => e.group === tab)
    return found.filter(canDraw)
  }

  function pick(emoji: Emoji) {
    // Read again: another picker could have counted in between.
    saveHabits(countPick(readHabits(), emoji.char))
    onpick(inTone(emoji, habits.tone))
  }

  function pickTone(tone: SkinTone) {
    saveHabits({ ...readHabits(), tone })
    tonesOpen = false
    searchEl?.focus()
  }

  async function focusAt(index: number) {
    at = index
    await tick()
    grid?.querySelector<HTMLElement>(`[data-i="${index}"]`)?.focus()
  }

  function onGridKey(e: KeyboardEvent, count: number) {
    const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -columns, ArrowDown: columns }[e.key]
    const to = e.key === 'Home' ? 0 : e.key === 'End' ? count - 1 : step && at + step
    if (to === undefined) return
    e.preventDefault()
    if (to < 0 && e.key === 'ArrowUp') searchEl?.focus()
    else if (to >= 0 && to < count) void focusAt(to)
  }

  function onSearchKey(e: KeyboardEvent, shown: Emoji[]) {
    if (e.key === 'ArrowDown' && shown.length) {
      e.preventDefault()
      void focusAt(0)
    } else if (e.key === 'Enter') {
      // Never the form around it.
      e.preventDefault()
      if (query.trim() && shown.length) pick(shown[0])
    }
  }

  /** The size of the grid, already before it is drawn for the first time. */
  const measured: Attachment<HTMLElement> = (el) => {
    const measure = () => {
      width = el.clientWidth
      height = el.clientHeight
    }
    measure()
    scrollTop = el.scrollTop
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }

  /** One listener for all emojis. */
  const picks = (shown: Emoji[]): Attachment<HTMLElement> => (el) => {
    const onClick = (e: MouseEvent) => {
      const button = (e.target as Element).closest<HTMLElement>('[data-i]')
      if (button) pick(shown[Number(button.dataset.i)])
    }
    el.addEventListener('click', onClick)
    return () => el.removeEventListener('click', onClick)
  }
</script>

{#snippet search(shown: Emoji[])}
  <div class="uk-r gap-1!">
    <SearchInput bind:value={query} bind:inputEl={searchEl} placeholder={m.emoji_picker_search()} onkeydown={(e) => onSearchKey(e, shown)} />
    <button
      type="button"
      class={['uk-ib text-lg', tonesOpen && 'on']}
      title={m.emoji_picker_tone()}
      aria-label={m.emoji_picker_tone()}
      aria-expanded={tonesOpen}
      onclick={() => (tonesOpen = !tonesOpen)}
    >
      {inTone(HAND, habits.tone)}
    </button>
  </div>
  {#if tonesOpen}
    <div class="uk-r justify-between gap-0!" role="group" aria-label={m.emoji_picker_tone()}>
      {#each SKIN_TONES as tone (tone)}
        <button
          type="button"
          class={['uk-ib text-lg', tone === habits.tone && 'on']}
          title={TONE_NAMES[tone]()}
          aria-label={TONE_NAMES[tone]()}
          aria-pressed={tone === habits.tone}
          onclick={() => pickTone(tone)}
        >
          {inTone(HAND, tone)}
        </button>
      {/each}
    </div>
  {:else}
    <div class="uk-r justify-between gap-0!" role="group" aria-label={m.emoji_picker_groups()}>
      {#each TABS as { id, icon, label } (id)}
        {const on = $derived(id === tab && !query.trim())}
        {#if id !== 'used' || Object.keys(habits.picked).length}
          <button
            type="button"
            class={['uk-ib t', on && 'on']}
            title={label()}
            aria-label={label()}
            aria-pressed={on}
            onclick={() => {
              tab = id
              query = ''
            }}
          >
            <Icon name={icon} size={16} />
          </button>
        {/if}
      {/each}
    </div>
  {/if}
{/snippet}

<div
  class={[widthClass, 'uk-col gap-2 rounded-xl bg-(--uk-sheet) p-2 shadow-[inset_0_0_0_1px_var(--uk-line2)]']}
  {@attach onclose && closePickerOnEscape(() => onclose())}
>
  {#if allowClear}
    <button type="button" class="uk-btn sml" onclick={() => onpick(null)} disabled={value === null}>
      {m.emoji_picker_none()}
    </button>
  {/if}
  {#await emojis}
    <div class="grid h-[320px] place-items-center"><Icon name="loading" class="uk-m" /></div>
  {:then all}
    {const shown = $derived(shownOf(all))}
    {@render search(shown)}
    {#if shown.length}
      {const rows = $derived(Math.ceil(shown.length / Math.max(columns, 1)))}
      <div
        bind:this={grid}
        class="uk-emo h-[240px] content-start overflow-y-auto"
        style:grid-template-rows="repeat({rows}, {CELL}px)"
        role="listbox"
        tabindex="-1"
        aria-label={query.trim() ? m.emoji_picker_search() : TABS.find((t) => t.id === tab)?.label()}
        onkeydown={(e) => onGridKey(e, shown.length)}
        onscroll={(e) => (scrollTop = e.currentTarget.scrollTop)}
        {@attach measured}
        {@attach picks(shown)}
      >
        {#each numbersInPage({ count: shown.length, columns, firstRow, rows: Math.ceil(height / CELL), at }) as i (shown[i].char)}
          {const emoji = $derived(shown[i])}
          {const char = $derived(inTone(emoji, habits.tone))}
          {const on = $derived(value === char || value === emoji.char)}
          <button
            type="button"
            role="option"
            aria-selected={on}
            aria-setsize={shown.length}
            aria-posinset={i + 1}
            class={[on && 'on']}
            style:grid-area="{Math.floor(i / columns) + 1} / {(i % columns) + 1}"
            data-i={i}
            tabindex={i === at ? 0 : -1}
            title={emoji.name}
            aria-label={emoji.name}
          >
            {char}
          </button>
        {/each}
      </div>
    {:else}
      <p class="uk-sm uk-m grid h-[240px] place-items-center text-center">{m.emoji_picker_no_match()}</p>
    {/if}
  {:catch}
    <p class="uk-sm uk-m grid h-[320px] place-items-center text-center">{m.emoji_picker_failed()}</p>
  {/await}
</div>
