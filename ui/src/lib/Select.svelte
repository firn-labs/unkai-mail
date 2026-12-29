<script lang="ts" generics="T extends string | number | null">
  /**
   * Select — the app's one dropdown (#128).
   *
   * Use it instead of the native `<select>`: the native option list is
   * drawn by the OS and follows the theme only partly, which made some
   * lists unreadable.  This one matches `DateField` and `TimeField`: a
   * button face, a themed list, and keyboard navigation (arrows,
   * Home/End, Enter, Escape, and typing the first letters).
   *
   * The list opens in the browser's top layer, so a scrolling panel or
   * a modal can't cut it off.  It stays a DOM child of the component,
   * which keeps "click outside closes" logic in parent popovers working.
   *
   * Generic over the option `value` so the same component can
   * back string-keyed selects (calendar id, RSVP partstat,
   * show-as) and number-keyed ones (reminder minutes-before)
   * without coercing through `string`.
   */

  import { onMount, tick } from 'svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import { anchorRect, layoutViewport } from './coords'
  import { placeDropdown, typeaheadMatch } from './dropdown'

  /** Optional icon adornment for an option.  Renders before the
   *  label both in the trigger face and in the dropdown rows.
   *  `colorClass` is a Tailwind color token (e.g.
   *  `text-success-500`) applied to the icon wrapper so callers
   *  can colour-code semantic options like RSVP states. */
  type Option<V> = {
    value: V
    label: string
    iconName?: IconName
    iconColorClass?: string
  }

  let {
    value = $bindable(),
    options,
    placeholder = '',
    id,
    ariaLabel,
    title,
    size = 'md',
    class: className = '',
    disabled = false,
    onchange,
  }: {
    value: T
    options: Option<T>[]
    /** Shown while `value` matches no option. */
    placeholder?: string
    id?: string
    ariaLabel?: string
    title?: string
    /** `md` for forms, `sm` for settings rows, `xs` for sidebars. */
    size?: 'md' | 'sm' | 'xs'
    /** Layout classes for the outer element (width, flex, margin). */
    class?: string
    disabled?: boolean
    /** Optional callback fired when the user picks an option.
     *  Useful when the parent doesn't want to use `bind:value`
     *  (e.g. the value is a derived view of some other state
     *  and needs custom write-back logic). */
    onchange?: (v: T) => void
  } = $props()

  const SIZE_CLASS = {
    md: 'px-3 py-2 text-sm',
    sm: 'px-2 py-1 text-sm',
    xs: 'px-2 py-1 text-xs',
  }
  const uid = $props.id()
  /** Webviews without the popover API get a plain anchored list. */
  const hasTopLayer = 'popover' in HTMLElement.prototype

  let open = $state(false)
  let anchor: HTMLDivElement | undefined = $state()
  let trigger: HTMLButtonElement | undefined = $state()
  let listEl: HTMLUListElement | undefined = $state()
  let listStyle = $state('')
  /** Index of the option highlighted by keyboard nav.  Resets
   *  to the currently-selected value on open so the cursor
   *  starts on something familiar. */
  let activeIndex = $state(0)

  let selectedOption = $derived(options.find((o) => o.value === value))
  let displayLabel = $derived(selectedOption?.label ?? placeholder)

  function pick(opt: Option<T>) {
    open = false
    // Like the native element: picking the current value is no change.
    if (opt.value === value) return
    value = opt.value
    onchange?.(opt.value)
  }

  async function toggle() {
    if (disabled) return
    if (open) {
      open = false
      return
    }
    activeIndex = Math.max(
      0,
      options.findIndex((o) => o.value === value),
    )
    // WebKit does not focus a button on click, and the keys go to it.
    trigger?.focus()
    if (hasTopLayer && trigger) {
      const p = placeDropdown(anchorRect(trigger), layoutViewport())
      listStyle =
        `position:fixed;margin:0;padding:0;inset:auto;left:${p.left}px;` +
        (p.top !== undefined ? `top:${p.top}px;` : `bottom:${p.bottom}px;`) +
        `min-width:${p.minWidth}px;max-width:${p.maxWidth}px;max-height:${p.maxHeight}px`
    }
    open = true
    await tick()
    if (hasTopLayer) listEl?.showPopover()
    ensureVisible()
  }

  let typed = ''
  let typedAt = 0
  function typeahead(key: string) {
    const now = Date.now()
    typed = now - typedAt > 700 ? key : typed + key
    typedAt = now
    const hit = typeaheadMatch(
      options.map((o) => o.label),
      typed,
      activeIndex,
    )
    if (hit >= 0) {
      activeIndex = hit
      ensureVisible()
    }
  }

  function onKey(e: KeyboardEvent) {
    if (disabled) return
    if (!open) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'Enter' || e.key === ' ') {
        e.preventDefault()
        void toggle()
      }
      return
    }
    if (e.key === 'Escape') {
      e.preventDefault()
      // Only the list closes, not the modal around it.
      e.stopPropagation()
      open = false
    } else if (e.key === 'Tab') {
      open = false
    } else if (e.key === 'ArrowDown') {
      e.preventDefault()
      if (options.length) activeIndex = (activeIndex + 1) % options.length
      ensureVisible()
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      if (options.length) activeIndex = (activeIndex - 1 + options.length) % options.length
      ensureVisible()
    } else if (e.key === 'Enter') {
      e.preventDefault()
      const opt = options[activeIndex]
      if (opt) pick(opt)
    } else if (e.key === 'Home') {
      e.preventDefault()
      activeIndex = 0
      ensureVisible()
    } else if (e.key === 'End') {
      e.preventDefault()
      activeIndex = options.length - 1
      ensureVisible()
    } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault()
      typeahead(e.key)
    }
  }

  /** Scroll the active option into the popover viewport so the
   *  keyboard cursor doesn't disappear off the bottom on long
   *  lists (calendar pickers, reminder presets). */
  function ensureVisible() {
    queueMicrotask(() => {
      const li = listEl?.querySelector(`[data-idx="${activeIndex}"]`)
      if (li instanceof HTMLElement) li.scrollIntoView({ block: 'nearest' })
    })
  }

  onMount(() => {
    function onClick(e: MouseEvent) {
      if (!open || !anchor) return
      if (!anchor.contains(e.target as Node)) open = false
    }
    // The list is placed once, when it opens.  If the page moves
    // underneath it, close it rather than let it float off its button.
    function onMove(e: Event) {
      if (open && !(e.target instanceof Node && listEl?.contains(e.target))) open = false
    }
    document.addEventListener('mousedown', onClick)
    window.addEventListener('resize', onMove)
    window.addEventListener('scroll', onMove, true)
    return () => {
      document.removeEventListener('mousedown', onClick)
      window.removeEventListener('resize', onMove)
      window.removeEventListener('scroll', onMove, true)
    }
  })
</script>

<div class="relative min-w-0 {className}" bind:this={anchor}>
  <button
    bind:this={trigger}
    type="button"
    {id}
    {title}
    role="combobox"
    aria-label={ariaLabel}
    aria-haspopup="listbox"
    aria-expanded={open}
    aria-controls="{uid}-list"
    aria-activedescendant={open ? `${uid}-${activeIndex}` : undefined}
    {disabled}
    class="input w-full {SIZE_CLASS[
      size
    ]} rounded-lg text-left flex items-center justify-between gap-2 disabled:opacity-50 disabled:cursor-not-allowed"
    onclick={() => void toggle()}
    onkeydown={onKey}
  >
    <span class="truncate flex items-center gap-1.5 {selectedOption ? '' : 'text-on-glass-muted'}">
      {#if selectedOption?.iconName}
        <span class={selectedOption.iconColorClass ?? ''}>
          <Icon name={selectedOption.iconName} size={14} />
        </span>
      {/if}
      <span class="truncate">{displayLabel}</span>
    </span>
    <svg
      xmlns="http://www.w3.org/2000/svg"
      class="w-4 h-4 text-on-glass-muted shrink-0 transition-transform {open
        ? 'rotate-180'
        : ''}"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="2"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <polyline points="6 9 12 15 18 9" />
    </svg>
  </button>

  {#if open}
    <!-- `text-on-glass` is required: the browser gives popover elements
         their own default text colour, which ignores the theme. -->
    <ul
      bind:this={listEl}
      id="{uid}-list"
      popover={hasTopLayer ? 'manual' : undefined}
      style={listStyle}
      class="overflow-y-auto popover-opaque text-on-glass rounded-xl {hasTopLayer
        ? ''
        : 'absolute z-50 mt-1 w-full max-h-72'}"
      role="listbox"
    >
      {#each options as opt, i (`${i}-${String(opt.value)}`)}
        {const isSelected = $derived(opt.value === value)}
        {const isActive = $derived(i === activeIndex)}
        <li
          id="{uid}-{i}"
          role="option"
          aria-selected={isSelected}
          data-idx={i}
          class="{size === 'xs'
            ? 'px-2 py-1.5 text-xs'
            : 'px-3 py-2 text-sm'} cursor-pointer flex items-center justify-between gap-2 {isSelected
            ? 'bg-primary-500 text-primary-contrast-500'
            : isActive
              ? 'bg-primary-500/15'
              : ''} {isSelected && isActive ? 'ring-2 ring-inset ring-primary-contrast-500/40' : ''}"
          onmousedown={(e) => {
            e.preventDefault()
            pick(opt)
          }}
          onmouseenter={() => (activeIndex = i)}
        >
          <span class="truncate flex items-center gap-1.5">
            {#if opt.iconName}
              <span class={isSelected ? '' : (opt.iconColorClass ?? '')}>
                <Icon name={opt.iconName} size={14} />
              </span>
            {/if}
            <span class="truncate">{opt.label}</span>
          </span>
          {#if isSelected}
            <svg
              xmlns="http://www.w3.org/2000/svg"
              class="w-4 h-4 shrink-0"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="2.5"
              stroke-linecap="round"
              stroke-linejoin="round"
              aria-hidden="true"
            >
              <polyline points="20 6 9 17 4 12" />
            </svg>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>
