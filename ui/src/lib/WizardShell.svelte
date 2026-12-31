<script lang="ts" module>
  /** Titles are getters, so they follow a locale switch. */
  export interface WizardStep {
    title: () => string
    /** What the step is about, under its title. */
    text?: () => string
  }
</script>

<script lang="ts">
  /**
   * WizardShell — the frame every full-page wizard shares: the cloud
   * sea, and on it a panel with the progress and the title of the current
   * step.  The wizard renders the fields as children and the buttons of
   * the bottom row as `actions` (`AccountSetup`, `MailImport`).
   */

  import type { Snippet } from 'svelte'
  import CloudScene from './CloudScene.svelte'
  import Icon from './Icon.svelte'
  import LogoMark from './LogoMark.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** Names the wizard for screen readers. */
    label: string
    steps: ReadonlyArray<WizardStep>
    /** Index of the current step. */
    step: number
    /** Close button and Escape.  Leave it out while the wizard can't
     *  be closed. */
    oncancel?: () => void
    children: Snippet
    actions: Snippet
  }
  let { label, steps, step, oncancel, children, actions }: Props = $props()

  function onKeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape' || !oncancel) return
    // Escape closes an open dropdown first (#192).
    if (document.querySelector('[role="listbox"]')) return
    e.preventDefault()
    oncancel()
  }
</script>

<svelte:window onkeydown={onKeydown} />

<section class="uk-full p-5 pt-[max(20px,var(--uk-win-h))]" aria-label={label}>
  <CloudScene />
  <!-- As high as the step, and it scrolls if the window is smaller.  Its
       top stays in place from step to step. -->
  <div class="uk-pn flex max-h-full w-[min(560px,100%)] flex-col self-start overflow-hidden">
    <!-- Every step starts at its top. -->
    {#key step}
      <div class="uk-scr gutter flex flex-auto! flex-col gap-6 px-8 pt-9 pb-6">
        <div class="uk-r gap-3!">
          <LogoMark size={40} />
          <span class="uk-s2 uk-grow">{m.tour_step_of({ n: step + 1, total: steps.length })}</span>
          {#if oncancel}
            <button type="button" class="uk-ib" onclick={oncancel} aria-label={m.account_setup_close_label()} title={m.account_setup_close_title()}>
              <Icon name="close" size={18} />
            </button>
          {/if}
        </div>
        <div class="uk-r gap-1.5!" aria-hidden="true">
          {#each steps as _, i (i)}
            <span class={['h-1 flex-1 rounded-full', i <= step ? 'bg-(--uk-acc)' : 'bg-(--uk-line2)']}></span>
          {/each}
        </div>
        <div class="uk-col gap-1">
          <h1 class="text-[26px] leading-[34px] font-semibold">{steps[step].title()}</h1>
          {#if steps[step].text}<p class="uk-s2">{steps[step].text()}</p>{/if}
        </div>
        {@render children()}
      </div>
    {/key}
    <div class="uk-r gutter flex-none overflow-hidden px-8 pt-4 pb-7">{@render actions()}</div>
  </div>
</section>

<style>
  /* Keeps the place of the scrollbar free, so that a choice that makes the
     step longer doesn't move its text.  The buttons line up with it. */
  .gutter {
    scrollbar-width: thin;
    scrollbar-gutter: stable both-edges;
  }
</style>
