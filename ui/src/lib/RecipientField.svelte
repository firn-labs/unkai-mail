<script lang="ts">
  /**
   * RecipientField — To, Cc or Bcc as a row of names with a field for the
   * next one.
   *
   * The value stays the plain text of the header (`"Alice" <a@x>, b@y`),
   * so everything that reads the recipients keeps working, also for the
   * address that is still being typed.
   */

  import AddressAutocomplete from './AddressAutocomplete.svelte'
  import { bareAddress, joinAddressList, lastAddress, parseFromHeader, senderLabel, splitAddressList } from './fromHeader'
  import Icon, { type IconName } from './Icon.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    id: string
    value: string
    placeholder?: string
    /** A small sign before a name, e.g. whether there is a key for it. */
    mark?: (address: string) => { icon: IconName; title: string; tone: string } | null
  }
  let { id, value = $bindable(''), placeholder = '', mark }: Props = $props()

  const isAddress = (text: string) => /^[^\s@]+@[^\s@]+$/.test(bareAddress(text))

  let chosen = $state<string[]>([])
  let typing = $state('')
  /** What this field wrote last, to notice a change from outside. */
  let written: string | null = null

  function write() {
    value = joinAddressList([...chosen, ...(typing.trim() ? [typing.trim()] : [])])
    written = value
  }

  $effect.pre(() => {
    if (value === written) return
    const all = splitAddressList(value)
    // Something that isn't an address (yet) stays where it can be edited.
    const rest = all.length > 0 && !isAddress(all[all.length - 1]) ? all.pop()! : ''
    chosen = all
    typing = rest
    written = value
  })

  /** Whatever is before the last comma is finished. */
  $effect(() => {
    const { prefix, token } = lastAddress(typing)
    if (prefix) {
      chosen = [...chosen, ...splitAddressList(prefix)]
      typing = token
    }
    if (joinAddressList([...chosen, ...(typing.trim() ? [typing.trim()] : [])]) !== written) write()
  })

  function finishTyping() {
    if (!isAddress(typing)) return
    chosen = [...chosen, typing.trim()]
    typing = ''
    write()
  }

  function remove(index: number) {
    chosen = chosen.filter((_, i) => i !== index)
    write()
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.defaultPrevented) return
    if (e.key === 'Backspace' && typing === '' && chosen.length > 0) {
      // The last one goes back into the field, to correct it.
      e.preventDefault()
      typing = chosen[chosen.length - 1]
      chosen = chosen.slice(0, -1)
      write()
    } else if (e.key === 'Enter' && isAddress(typing)) {
      e.preventDefault()
      finishTyping()
    }
  }
</script>

<div class="uk-grow relative flex flex-wrap items-center gap-1.5 py-1.5">
  {#each chosen as address, i (i)}
    {const name = $derived(senderLabel(parseFromHeader(address)) || address)}
    {const sign = $derived(mark?.(bareAddress(address).toLowerCase()) ?? null)}
    <span class={['uk-tk2 max-w-full', !isAddress(address) && 'text-err']} title={address}>
      {#if sign}
        <span class={sign.tone} title={sign.title}><Icon name={sign.icon} size={14} /></span>
      {/if}
      <span class="uk-el">{name}</span>
      <button
        type="button"
        class="uk-ib t size-6!"
        title={m.compose_recipient_remove({ name })}
        aria-label={m.compose_recipient_remove({ name })}
        onclick={() => remove(i)}
      >
        <Icon name="close" size={14} />
      </button>
    </span>
  {/each}
  <AddressAutocomplete
    {id}
    bind:value={typing}
    placeholder={chosen.length === 0 ? placeholder : ''}
    label={placeholder}
    boxClass="min-w-[140px] flex-1"
    inputClass="uk-bare h-7"
    {onkeydown}
    onleave={finishTyping}
  />
</div>
