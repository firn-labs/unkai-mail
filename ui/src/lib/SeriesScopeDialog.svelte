<script lang="ts">
  /**
   * Asks which part of a repeating event a change applies to.
   *
   * Opens over the event editor.  The editor leaves Escape to this
   * dialog while it is open.
   */
  import type { SeriesScope } from './api/types'
  import { m } from '../paraglide/messages'

  interface Props {
    action: 'edit' | 'delete'
    title: string
    onpick: (scope: SeriesScope) => void
    oncancel: () => void
  }
  const { action, title, onpick, oncancel }: Props = $props()

  const uid = $props.id()
  let scope = $state<SeriesScope>('this')
  const choices: { value: SeriesScope; label: string }[] = [
    { value: 'this', label: m.series_scope_this() },
    { value: 'following', label: m.series_scope_following() },
    { value: 'all', label: m.series_scope_all() },
  ]

  function focus(node: HTMLInputElement) {
    node.focus()
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key !== 'Escape') return
    e.preventDefault()
    oncancel()
  }}
/>

<div
  class="uk-veil dim"
  role="presentation"
  onmousedown={(e) => {
    if (e.target === e.currentTarget) oncancel()
  }}
>
  <div class="uk-dlg block!" role="dialog" aria-modal="true" aria-labelledby="{uid}-title">
    <form
      class="uk-col gap-4"
      onsubmit={(e) => {
        e.preventDefault()
        onpick(scope)
      }}
    >
      <div class="uk-col gap-0.5">
        <h2 class="uk-h2" id="{uid}-title">{action === 'edit' ? m.series_scope_edit_title() : m.series_scope_delete_title()}</h2>
        <p class="uk-m uk-el">{title}</p>
      </div>
      <div class="uk-col gap-1">
        {#each choices as choice, i (choice.value)}
          <label class="uk-r min-h-10 cursor-pointer gap-3! rounded-lg px-2 hover:bg-(--uk-hover)">
            <input
              type="radio"
              class="uk-rb"
              name="{uid}-scope"
              value={choice.value}
              bind:group={scope}
              {@attach i === 0 && focus}
            />
            {choice.label}
          </label>
        {/each}
      </div>
      <div class="uk-r justify-end">
        <button type="button" class="uk-btn q" onclick={oncancel}>{m.event_editor_cancel()}</button>
        <button type="submit" class={['uk-btn', action === 'edit' ? 'pri' : 'dng']}>
          {action === 'edit' ? m.series_scope_save() : m.event_editor_delete()}
        </button>
      </div>
    </form>
  </div>
</div>
