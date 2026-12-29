<script lang="ts">
  /**
   * AddressSearchInput — a text input that suggests addresses while the
   * user types (#259, #280).  `LocationField` and `AddressSuggestField`
   * decide what becomes of the picked one.
   *
   * Typing always works, also without a network.  The search starts 350 ms
   * after the last keystroke, because Nominatim allows one request per
   * second and every request tells it what the user typed.
   */
  import * as api from './api'
  import Icon from './Icon.svelte'
  import type { AddressHit } from './addressHit'
  import { m } from '../paraglide/messages'

  interface Props {
    value: string
    id?: string
    /** Classes of the input. */
    inputClass?: string
    placeholder?: string
    /** For screen readers, if there is no placeholder. */
    label: string
    /** IETF tag for Nominatim's Accept-Language header.  Empty
     *  string keeps the server-default (local-language names). */
    lang?: string
    /** The user's consent (#280).  Without it this is a plain input and
     *  nothing leaves the device. */
    enabled?: boolean
    /** Keep the last suggestions when a longer text finds nothing.
     *  Nominatim often doesn't know a house number, and the street found
     *  before is still the right pick then. */
    keepOnMiss?: boolean
    /** A second line below a suggestion. */
    detail?: (hit: AddressHit) => string | null | undefined
    oninput: (value: string) => void
    onpick: (hit: AddressHit) => void
  }

  let {
    value,
    id,
    inputClass = 'input w-full rounded-lg',
    placeholder = '',
    label,
    lang = '',
    enabled = false,
    keepOnMiss = false,
    detail,
    oninput,
    onpick,
  }: Props = $props()

  let suggestions = $state<AddressHit[]>([])
  let open = $state(false)
  let activeIndex = $state(-1)
  let inputEl = $state<HTMLInputElement | null>(null)
  let listEl = $state<HTMLDivElement | null>(null)

  let debounceTimer: ReturnType<typeof setTimeout> | null = null
  /** Typing on, picking or leaving makes the answer to the last search
   *  useless. */
  let search = 0
  function stopSearch() {
    search += 1
    if (debounceTimer) clearTimeout(debounceTimer)
  }
  $effect(() => stopSearch)

  function clear() {
    suggestions = []
    open = false
    activeIndex = -1
  }

  function scheduleFetch(text: string) {
    stopSearch()
    const query = text.trim()
    // The setting can change while the field is open.
    if (!enabled || query.length === 0) return clear()
    if (query.length < 2) {
      if (!keepOnMiss) clear()
      return
    }
    debounceTimer = setTimeout(() => void runFetch(query), 350)
  }

  async function runFetch(query: string) {
    const mine = ++search
    let hits: AddressHit[] = []
    try {
      hits = await api.calendar.geocodeSearch({ query, lang })
    } catch (e) {
      console.warn('geocode_search failed', e)
    }
    if (mine !== search) return
    if (hits.length > 0) {
      suggestions = hits
      open = true
      activeIndex = 0
    } else if (!keepOnMiss) {
      clear()
    }
  }

  function onInput(e: Event) {
    const next = (e.target as HTMLInputElement).value
    oninput(next)
    scheduleFetch(next)
  }

  function pick(hit: AddressHit) {
    stopSearch()
    clear()
    onpick(hit)
    // So that the next Tab goes on from here.
    inputEl?.focus()
  }

  function onKeyDown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      open = false
      return
    }
    if (!open || suggestions.length === 0) return
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      activeIndex = Math.min(activeIndex + 1, suggestions.length - 1)
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      activeIndex = Math.max(activeIndex - 1, 0)
    } else if (e.key === 'Enter' && suggestions[activeIndex]) {
      e.preventDefault()
      pick(suggestions[activeIndex])
    }
  }

  $effect(() => {
    if (!open) return
    const handler = (e: MouseEvent) => {
      const target = e.target as Node | null
      if (target && (inputEl?.contains(target) || listEl?.contains(target))) return
      open = false
    }
    // One tick later, so that the click that opened the list doesn't
    // close it.
    const timer = setTimeout(() => document.addEventListener('mousedown', handler), 0)
    return () => {
      clearTimeout(timer)
      document.removeEventListener('mousedown', handler)
    }
  })
</script>

<div class="relative flex-1">
  <input
    bind:this={inputEl}
    {id}
    class={inputClass}
    {value}
    {placeholder}
    aria-label={placeholder || label}
    aria-autocomplete="list"
    aria-expanded={open}
    autocomplete="off"
    oninput={onInput}
    onkeydown={onKeyDown}
    onblur={stopSearch}
    onfocus={() => {
      if (suggestions.length > 0) open = true
    }}
  />

  {#if open}
    <div
      bind:this={listEl}
      class="absolute left-0 right-0 top-full mt-1 z-50 max-h-72 overflow-y-auto popover-opaque rounded-xl"
      role="listbox"
    >
      {#each suggestions as hit, i (hit.placeId)}
        <button
          type="button"
          role="option"
          aria-selected={i === activeIndex}
          class="w-full text-left flex items-start gap-2 px-3 py-2 text-sm cursor-pointer {i === activeIndex
            ? 'bg-primary-500/15'
            : 'hover:bg-primary-500/10'}"
          onmousedown={(e) => {
            // Keeps the focus in the input, and the list open until here.
            e.preventDefault()
            e.stopPropagation()
            pick(hit)
          }}
          onmouseenter={() => {
            activeIndex = i
          }}
        >
          <Icon name="search" size={14} class="mt-0.5 shrink-0 text-surface-500" />
          <span class="flex-1 min-w-0">
            <span class="block truncate">{hit.displayName}</span>
            {#if detail?.(hit)}
              <span class="block text-[10px] text-surface-500 truncate">{detail(hit)}</span>
            {/if}
          </span>
        </button>
      {/each}
      <!-- OpenStreetMap asks for this wherever its data is shown (#259). -->
      <div class="px-3 py-1 text-[10px] text-surface-500 border-t border-surface-200 dark:border-surface-700">
        {m.address_suggest_attribution()}
      </div>
    </div>
  {/if}
</div>
