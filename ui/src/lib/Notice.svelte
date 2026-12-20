<script lang="ts">
  /** Notice — a bordered box with an icon and a sentence or two. */

  import Icon, { type IconName } from './Icon.svelte'

  interface Props {
    text: string
    icon?: IconName
    tone?: 'neutral' | 'warning' | 'success'
  }
  let { text, tone = 'neutral', icon = tone === 'neutral' ? 'info' : tone }: Props = $props()

  const box = {
    neutral: 'border-surface-300 dark:border-surface-600 text-xs text-surface-600 dark:text-surface-400',
    warning: 'border-warning-500/40 bg-warning-500/5 text-xs text-surface-600 dark:text-surface-400',
    success: 'border-success-500/30 bg-success-500/5 text-sm text-surface-700 dark:text-surface-300',
  }
</script>

<div class="mb-4 p-3 rounded-lg border flex items-start gap-2 {box[tone]}">
  <span class="mt-0.5 {tone === 'success' ? 'text-success-500' : ''}">
    <Icon name={icon} size={tone === 'success' ? 16 : 14} />
  </span>
  <span class="min-w-0 wrap-break-word">{text}</span>
</div>
