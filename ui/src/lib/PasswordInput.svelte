<script lang="ts">
  /**
   * PasswordInput — a password field with an eye to look at what was
   * typed (#481).  It always starts hidden.
   *
   * # Adornment slot
   *
   * Callers that need a leading icon (the wizard's lock glyph)
   * pass children — they render inside the `relative` wrapper, so
   * `absolute left-2.5 top-1/2` resolves against the input box.
   * Pair with a matching `pl-*` in `inputClass`.
   */

  import type { Snippet } from 'svelte'
  import type { HTMLInputAttributes } from 'svelte/elements'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** Bindable password string. */
    value: string
    id?: string
    placeholder?: string
    /** Accessible label for the input itself, when there is no
     *  associated `<label>` element. */
    ariaLabel?: string
    autocomplete?: HTMLInputAttributes['autocomplete']
    disabled?: boolean
    /** Tailwind class on the outer `relative` wrapper — layout
     *  concerns (width, margins, flex participation) go here. */
    class?: string
    /** More classes for the `<input>`. */
    inputClass?: string
    onkeydown?: (e: KeyboardEvent) => void
    /** Optional bindable handle on the underlying `<input>` so
     *  callers can `focus()` / `select()` from outside. */
    inputEl?: HTMLInputElement | null
    /** Pull focus when the field mounts (and again whenever this
     *  flips back to `true`, e.g. after a busy frame re-enables
     *  the form).  Component-managed rather than the native
     *  `autofocus` attribute so modal prompts get the same
     *  deferred-microtask focus without per-caller `{@attach}`. */
    autofocus?: boolean
    /** Adornment slot rendered inside the relative wrapper. */
    children?: Snippet
  }

  let {
    value = $bindable(''),
    id,
    placeholder,
    ariaLabel,
    autocomplete = 'off',
    disabled = false,
    class: cls = '',
    inputClass = '',
    onkeydown,
    inputEl = $bindable(null),
    autofocus = false,
    children,
  }: Props = $props()

  let show = $state(false)
</script>

<div class="relative {cls}">
  {@render children?.()}
  <input
    {id}
    type={show ? 'text' : 'password'}
    spellcheck="false"
    autocapitalize="off"
    class="uk-fld pr-10! {inputClass}"
    {placeholder}
    aria-label={ariaLabel}
    {autocomplete}
    {disabled}
    {onkeydown}
    bind:value
    bind:this={inputEl}
    {@attach (node: HTMLInputElement) => {
      // Deferred so focus lands after the surrounding modal/panel
      // finishes mounting; re-runs when `autofocus` flips true.
      if (autofocus) queueMicrotask(() => node.focus())
    }}
  />
  <button
    type="button"
    class="uk-ib t absolute! top-1/2 right-1 -translate-y-1/2"
    onclick={() => (show = !show)}
    {disabled}
    title={show ? m.hide_password() : m.show_password()}
    aria-label={show ? m.hide_password() : m.show_password()}
    aria-pressed={show}
  >
    <Icon name={show ? 'eye-off' : 'eye'} size={16} />
  </button>
</div>
