<script lang="ts" module>
  import type { IconName } from './Icon.svelte'

  /** Titles are getters, so they follow a locale switch. */
  export interface WizardStep {
    title: () => string
    icon: IconName
  }
</script>

<script lang="ts">
  /**
   * WizardShell — the frame every full-page wizard shares: brand
   * title, a card with the numbered steps on top, and the heading of
   * the current step.  The wizard itself renders the fields and the
   * Back / Next row as children (`AccountSetup`, `MailImport`).
   */

  import type { Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    title: string
    subtitle: string
    steps: ReadonlyArray<WizardStep>
    /** Index of the current step. */
    step: number
    /** Close button and Escape.  Leave it out while the wizard can't
     *  be closed. */
    oncancel?: () => void
    children: Snippet
  }
  let { title, subtitle, steps, step, oncancel, children }: Props = $props()

  function onKeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape' || !oncancel) return
    // Escape closes an open dropdown first (#192).
    if (document.querySelector('[role="listbox"]')) return
    e.preventDefault()
    oncancel()
  }
</script>

<svelte:window onkeydown={onKeydown} />

<!-- Two layers so a card taller than the window scrolls instead of
     being cut off, and a short one stays centred (#317). -->
<div class="h-full overflow-y-auto bg-surface-50 dark:bg-surface-900">
  <div class="min-h-full flex items-center justify-center py-8">
    <div class="w-full max-w-xl mx-4">
      <div class="text-center mb-8">
        <h1 class="text-3xl font-bold text-primary-500 mb-2">{title}</h1>
        <p class="text-surface-600 dark:text-surface-400">{subtitle}</p>
      </div>

      <!-- Extra top padding so the "×" doesn't crowd the steps. -->
      <div class="card relative p-6 {oncancel ? 'pt-10' : ''} glass-float rounded-2xl">
        {#if oncancel}
          <button
            type="button"
            class="absolute top-1 right-1 p-1.5 rounded-lg text-surface-500 hover:text-surface-900 hover:bg-surface-200 dark:hover:text-surface-100 dark:hover:bg-surface-700 transition-colors"
            onclick={oncancel}
            aria-label={m.account_setup_close_label()}
            title={m.account_setup_close_title()}
          >
            <Icon name="close" size={18} />
          </button>
        {/if}

        <!-- The active step is filled, completed steps show a check
             mark, the rest their number. -->
        <div class="flex items-center justify-center mb-6 px-2">
          {#each steps as s, i (s.icon)}
            {#if i > 0}
              <div
                class="flex-1 h-px mx-2 transition-colors {i <= step
                  ? 'bg-primary-500'
                  : 'bg-surface-300 dark:bg-surface-600'}"
              ></div>
            {/if}
            <div class="flex flex-col items-center gap-1">
              <div
                class="w-8 h-8 rounded-full flex items-center justify-center text-xs font-semibold transition-colors {i ===
                step
                  ? 'bg-primary-500 text-white'
                  : i < step
                    ? 'bg-primary-500/20 text-primary-700 dark:text-primary-300'
                    : 'bg-surface-200 dark:bg-surface-700 text-surface-500'}"
              >
                {#if i < step}
                  <Icon name="success" size={14} />
                {:else}
                  {i + 1}
                {/if}
              </div>
              <span
                class="text-[10px] uppercase tracking-wide font-medium {i === step
                  ? 'text-primary-600 dark:text-primary-400'
                  : 'text-surface-500'}"
              >
                {m.account_setup_step_label({ n: i + 1 })}
              </span>
            </div>
          {/each}
        </div>

        <div class="flex items-center gap-2 mb-4">
          <span class="text-primary-500"><Icon name={steps[step].icon} size={20} /></span>
          <h2 class="text-lg font-semibold">{steps[step].title()}</h2>
        </div>

        {@render children()}
      </div>
    </div>
  </div>
</div>
