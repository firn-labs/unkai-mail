<script lang="ts">
  /** Notice — an icon and a sentence or two on a tinted ground. */

  import Icon, { type IconName } from './Icon.svelte'

  interface Props {
    text: string
    icon?: IconName
    tone?: 'neutral' | 'warning' | 'success'
  }
  let { text, tone = 'neutral', icon = tone === 'neutral' ? 'info' : tone }: Props = $props()

</script>

<div class={['uk-note', tone === 'warning' && 'warn', tone === 'success' && 'ok']}>
  <Icon name={icon} size={18} />
  <span class="uk-tx min-w-0 wrap-break-word">{text}</span>
</div>
