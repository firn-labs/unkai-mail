<script lang="ts">
  /**
   * PickerField — a field to type into, with a panel to pick from.
   *
   * The base of `DateField`, `TimeField` and `DateTimeField`; use those.
   * They bring the panel, how a value is shown, and how typed text is read.
   *
   * The panel lies in the browser's top layer, so a dialog, a menu or the
   * edge of the window can't cut it off.  It stays a DOM child, which keeps
   * "click outside closes" of a menu around it working.
   *
   * Keyboard: the arrow down goes into the panel, Escape closes only the
   * panel, Enter takes what was typed.
   */

  import { tick, type Snippet } from 'svelte'
  import type { Attachment } from 'svelte/attachments'
  import Icon, { type IconName } from './Icon.svelte'
  import { anchorRect, layoutViewport } from './coords'
  import { closePickerOnEscape } from './dialogs'
  import { placePanel } from './dropdown'
  import { m } from '../paraglide/messages'

  export interface FieldProps {
    /** Empty if there is none. */
    value?: string
    id?: string
    ariaLabel?: string
    /** Can't be emptied. */
    required?: boolean
    /** `md` for forms, `sm` for menus and rows. */
    size?: 'md' | 'sm'
    /** Layout classes for the outer element (width, flex, margin). */
    class?: string
    /** Fired when the user changed the value, by typing or picking. */
    onchange?: (value: string) => void
  }

  interface Props extends FieldProps {
    value: string
    icon: IconName
    /** Says what the panel is for. */
    label: string
    placeholder: string
    format: (value: string) => string
    /** The value of a typed text, or null if it is none. */
    parse: (text: string) => string | null
    /** Whether the text is finished, so that its value counts while the user
     *  still types.  Others count when the user leaves the field. */
    isComplete: (text: string) => boolean
    /** What to pick from.  `[data-start]` in it gets the focus. */
    panel: Snippet<[pick: (value: string, done?: boolean) => void, close: () => void]>
    /** Picks today, for fields with a day. */
    today?: () => string
  }

  let {
    value = $bindable(),
    id,
    ariaLabel,
    required = false,
    size = 'md',
    class: className = '',
    onchange,
    icon,
    label,
    placeholder,
    format,
    parse,
    isComplete,
    panel,
    today,
  }: Props = $props()

  const panelId = $props.id()
  let open = $state(false)
  let field: HTMLDivElement | undefined = $state()
  let input: HTMLInputElement | undefined = $state()
  let panelEl: HTMLDivElement | undefined = $state()
  /** What the user is typing; null shows the value. */
  let typed = $state<string | null>(null)
  const invalid = $derived(typed !== null && typed.trim() !== '' && parse(typed) === null)

  function change(next: string) {
    if (next === value) return
    value = next
    onchange?.(next)
  }

  function onType(text: string) {
    typed = text
    if (text.trim() === '') {
      if (!required) change('')
      return
    }
    const next = isComplete(text) ? parse(text) : null
    if (next !== null) change(next)
  }

  /** Takes the typed text.  One that makes no sense gives way to the value. */
  function commit() {
    if (typed === null) return
    const next = parse(typed)
    if (next !== null) change(next)
    typed = null
  }

  function pick(next: string, done = false) {
    typed = null
    change(next)
    if (done) close()
  }

  function close() {
    open = false
    input?.focus()
  }

  async function openPanel(enter = false) {
    open = true
    if (!enter) return
    await tick()
    panelEl?.querySelector<HTMLElement>('[data-start]')?.focus()
  }

  function onInputKey(e: KeyboardEvent) {
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      commit()
      void openPanel(true)
    } else if (e.key === 'Enter' && (open || typed !== null)) {
      e.preventDefault()
      commit()
      open = false
    }
  }

  function onFocusOut(e: FocusEvent) {
    // Without a target the window lost the focus, or the click hit nothing.
    if (e.relatedTarget instanceof Node && !field?.contains(e.relatedTarget)) open = false
  }

  /** Shows the panel at the field, for as long as it is there. */
  const atField: Attachment<HTMLElement> = (el) => {
    const place = () => {
      if (!field) return
      const viewport = layoutViewport()
      el.style.maxHeight = `${viewport.height - 16}px`
      const { left, top } = placePanel(
        anchorRect(field),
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
      if (e.target instanceof Node && !field?.contains(e.target)) setTimeout(() => (open = false))
    }
    // Webviews without the popover API get a plain fixed panel.
    el.showPopover?.()
    place()
    const resized = new ResizeObserver(place)
    resized.observe(el)
    window.addEventListener('resize', place)
    window.addEventListener('scroll', onScroll, true)
    window.addEventListener('mousedown', onDown, true)
    return () => {
      resized.disconnect()
      window.removeEventListener('resize', place)
      window.removeEventListener('scroll', onScroll, true)
      window.removeEventListener('mousedown', onDown, true)
    }
  }
</script>

<div class={['relative min-w-0', className]} bind:this={field} onfocusout={onFocusOut}>
  <input
    bind:this={input}
    {id}
    type="text"
    role="combobox"
    aria-label={ariaLabel}
    aria-haspopup="dialog"
    aria-expanded={open}
    aria-controls={panelId}
    aria-invalid={invalid || undefined}
    autocomplete="off"
    spellcheck="false"
    {placeholder}
    class={['uk-fld', size === 'sm' ? 'h-8! pl-2.5! pr-8! text-[13px]!' : 'pr-9!']}
    bind:value={() => typed ?? format(value), onType}
    onclick={() => void openPanel()}
    onkeydown={onInputKey}
    onblur={commit}
  />
  <!-- For the mouse; the keyboard has the arrow down. -->
  <button
    type="button"
    class={['uk-ib t absolute! right-[3px] top-1/2 -translate-y-1/2', size === 'sm' && 'h-[26px]! w-[26px]!']}
    tabindex="-1"
    title={label}
    aria-label={label}
    onclick={() => (open ? close() : (input?.focus(), void openPanel()))}
  >
    <Icon name={icon} size={16} />
  </button>

  {#if open}
    <!-- `text-ink` is required: the browser gives popover elements their own
         text colour, which ignores the theme. -->
    <div
      bind:this={panelEl}
      id={panelId}
      popover="manual"
      style="inset: auto"
      class="uk-menu fixed! m-0! min-w-0! overflow-y-auto border-0! p-2.5! text-ink"
      role="dialog"
      tabindex="-1"
      data-picker
      aria-label={label}
      {@attach atField}
      {@attach closePickerOnEscape(close)}
    >
      {@render panel(pick, close)}
      {#if today || (!required && value)}
        <div class="uk-r mt-2 justify-between">
          {#if today}
            <button type="button" class="uk-btn q sml" onclick={() => pick(today(), true)}>{m.date_field_today()}</button>
          {/if}
          {#if !required && value}
            <button type="button" class="uk-btn q sml" onclick={() => pick('', true)}>{m.date_field_clear()}</button>
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</div>
