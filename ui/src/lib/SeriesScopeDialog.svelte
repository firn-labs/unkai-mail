<script lang="ts">
  /**
   * Asks which part of a repeating event a change applies to.
   *
   * Opens over the event editor.  The editor leaves Escape to this
   * dialog while it is open.
   */
  import type { SeriesScope } from './api/types'
  import Icon from './Icon.svelte'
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

  function focus(node: HTMLInputElement, first: boolean) {
    if (first) node.focus()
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
  class="fixed inset-0 z-60 flex items-center justify-center bg-black/50"
  role="presentation"
  onmousedown={(e) => {
    if (e.target === e.currentTarget) oncancel()
  }}
>
  <div
    class="glass-float rounded-2xl w-[28rem] max-w-full p-5"
    role="dialog"
    aria-modal="true"
    aria-labelledby="{uid}-title"
  >
    <form
      class="space-y-4"
      onsubmit={(e) => {
        e.preventDefault()
        onpick(scope)
      }}
    >
      <div>
        <h2 id="{uid}-title" class="text-base font-semibold">
          {action === 'edit' ? m.series_scope_edit_title() : m.series_scope_delete_title()}
        </h2>
        <p class="text-sm text-on-glass-muted truncate">{title}</p>
      </div>
      <div class="space-y-1">
        {#each choices as choice, i (choice.value)}
          <label class="flex items-center gap-2 px-3 py-2 rounded-lg text-sm cursor-pointer hover:bg-primary-500/10">
            <input
              type="radio"
              class="radio"
              name="{uid}-scope"
              value={choice.value}
              bind:group={scope}
              use:focus={i === 0}
            />
            {choice.label}
          </label>
        {/each}
      </div>
      <div class="flex justify-end gap-2">
        <button
          type="button"
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center gap-1.5"
          onclick={oncancel}
        ><Icon name="close" size={14} />{m.event_editor_cancel()}</button>
        <button
          type="submit"
          class="btn btn-sm inline-flex items-center gap-1.5 {action === 'edit'
            ? 'preset-filled-primary-500'
            : 'preset-filled-error-500'}"
        >
          <Icon name={action === 'edit' ? 'save-draft' : 'trash'} size={14} />
          {action === 'edit' ? m.series_scope_save() : m.event_editor_delete()}
        </button>
      </div>
    </form>
  </div>
</div>
