<script lang="ts">
  /**
   * PickerField — a field to type into, with the `DatePicker` to pick from.
   *
   * The base of `DateField`, `TimeField` and `DateTimeField`; use those.
   * `pickerKinds.ts` has what they differ in.
   *
   * Keyboard: the arrow down goes into the picker, Escape closes only the
   * picker, Enter takes what was typed.
   */

  import { tick } from 'svelte'
  import DatePicker from './DatePicker.svelte'
  import Icon from './Icon.svelte'
  import type { Suggestion } from './dateSuggestions'
  import { PICKER_KINDS, type PickerKind } from './pickerKinds'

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
    /** One click for common values, a list from `dateSuggestions.ts`. */
    suggestions?: Suggestion[]
    /** Suggestions before or after these values aren't offered. */
    min?: string
    max?: string
    /** Fired when the user changed the value, by typing or picking. */
    onchange?: (value: string) => void
    /** Fired when the user clicked a suggestion, where that is the end of
     *  it, as in a menu. */
    onchoose?: (at: Date) => void
  }

  let {
    kind,
    value = $bindable(''),
    id,
    ariaLabel,
    required = false,
    size = 'md',
    class: className = '',
    suggestions,
    min,
    max,
    onchange,
    onchoose,
  }: FieldProps & { kind: PickerKind } = $props()

  const pickerId = $props.id()
  const rules = $derived(PICKER_KINDS[kind])
  let open = $state(false)
  let field: HTMLDivElement | undefined = $state()
  let input: HTMLInputElement | undefined = $state()
  /** What the user is typing; null shows the value. */
  let typed = $state<string | null>(null)
  const invalid = $derived(typed !== null && typed.trim() !== '' && rules.parse(typed) === null)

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
    const next = rules.isComplete(text) ? rules.parse(text) : null
    if (next !== null) change(next)
  }

  /** Takes the typed text.  One that makes no sense gives way to the value. */
  function commit() {
    if (typed === null) return
    const next = rules.parse(typed)
    if (next !== null) change(next)
    typed = null
  }

  function pick(next: string) {
    typed = null
    change(next)
  }

  /** From the keyboard: into the picker. */
  async function enterPicker() {
    open = true
    await tick()
    field?.querySelector<HTMLElement>('[data-picker] [data-start]')?.focus()
  }

  function onInputKey(e: KeyboardEvent) {
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      commit()
      void enterPicker()
    } else if (e.key === 'Enter' && (open || typed !== null)) {
      e.preventDefault()
      commit()
      open = false
    }
  }
</script>

<div class={['relative min-w-0', className]} bind:this={field}>
  <input
    bind:this={input}
    {id}
    type="text"
    role="combobox"
    aria-label={ariaLabel}
    aria-haspopup="dialog"
    aria-expanded={open}
    aria-controls={pickerId}
    aria-invalid={invalid || undefined}
    autocomplete="off"
    spellcheck="false"
    placeholder={rules.placeholder()}
    class={['uk-fld', size === 'sm' ? 'h-8! pl-2.5! pr-8! text-[13px]!' : 'pr-9!']}
    bind:value={() => typed ?? rules.format(value), onType}
    onclick={() => (open = true)}
    onkeydown={onInputKey}
    onblur={commit}
  />
  <!-- For the mouse; the keyboard has the arrow down. -->
  <button
    type="button"
    class={['uk-ib t absolute! right-[3px] top-1/2 -translate-y-1/2', size === 'sm' && 'h-[26px]! w-[26px]!']}
    tabindex="-1"
    title={rules.label()}
    aria-label={rules.label()}
    onclick={() => {
      open = !open
      input?.focus()
    }}
  >
    <Icon name={rules.icon} size={16} />
  </button>

  {#if open && field}
    <DatePicker
      {kind}
      anchor={field}
      id={pickerId}
      bind:value={() => value, pick}
      {suggestions}
      {min}
      {max}
      clearable={!required}
      autofocus={false}
      {onchoose}
      onclose={() => (open = false)}
    />
  {/if}
</div>
