<script lang="ts">
  /**
   * FullscreenState — the app's ONE full-viewport wait screen
   * (#536).  Two variants from one shell:
   *
   *   - **Boot / loading** (no `toIcon`): the app logo with a calm
   *     pulse and a status line — replaces the bare "Starting
   *     up…" / "Loading..." text divs the shell used to flash.
   *   - **Profile transition** (`toIcon` set): the outgoing
   *     profile's glyph on the left, the incoming one ringed on
   *     the right, animated "data flow" dots between them.  Shown
   *     by `App.svelte` for the whole switch-in-place sequence —
   *     registry remap → store reloads → first paint (#535/#536).
   *
   * Shell rules: `fixed inset-0` at `z-[1000]` (the `LockScreen`
   * precedent — top of the z-ladder), theme-token backgrounds,
   * `role="dialog" aria-modal="true"` (the `WelcomeTour`
   * precedent).  The dismissal fade is the caller removing the
   * component — the flow animation loops and never gates progress;
   * under `prefers-reduced-motion` only the fades remain.
   */
  import { fade } from 'svelte/transition'
  import type { ProfileIcon } from './api'
  import LogoMark from './LogoMark.svelte'
  import ProfileGlyph from './ProfileGlyph.svelte'

  interface Props {
    /** Status line under the artwork (localised by the caller). */
    label: string
    /** Transition variant: the profile being switched away from.
     *  Optional — a window whose profile is still resolving shows
     *  the app logo on the outgoing side instead. */
    fromIcon?: ProfileIcon | null
    /** Transition variant trigger: the profile being switched to. */
    toIcon?: ProfileIcon | null
  }
  let { label, fromIcon = null, toIcon = null }: Props = $props()
</script>

<!-- `|global`: the component is mounted/removed by the parent's
     `{#if}` branches, and a local transition would only play for
     blocks owned by this component. -->
<div
  class="fixed inset-0 z-[1000] grid place-items-center bg-chrome"
  role="dialog"
  aria-modal="true"
  aria-label={label}
  transition:fade|global={{ duration: 150 }}
>
  <div class="uk-col items-center gap-7">
    {#if toIcon}
      <div class="uk-r gap-7!">
        <!-- What the window leaves, and what it goes to. -->
        <span class="grid size-[72px] place-items-center rounded-2xl bg-(--uk-raised) text-ink2 opacity-60">
          {#if fromIcon}<ProfileGlyph icon={fromIcon} size={34} />{:else}<LogoMark size={40} />{/if}
        </span>
        <span class="flow-track relative h-1 w-28 rounded-full" aria-hidden="true">
          <span class="flow-dot" style="animation-delay: 0s"></span>
          <span class="flow-dot" style="animation-delay: 0.45s"></span>
          <span class="flow-dot" style="animation-delay: 0.9s"></span>
        </span>
        <span class="grid size-[72px] place-items-center rounded-2xl bg-(--uk-soft) text-accent-text shadow-[inset_0_0_0_2px_var(--uk-acc)]">
          <ProfileGlyph icon={toIcon} size={34} />
        </span>
      </div>
    {:else}
      <LogoMark size={72} />
    {/if}
    <p class="uk-s2" aria-live="polite">{label}</p>
  </div>
</div>

<style>
  /* Track + dots use the house color-mix-over-theme-token style —
     theme colours are oklch and are never hand-parsed. */
  .flow-track {
    background: color-mix(in oklab, var(--uk-acc) 15%, transparent);
  }
  .flow-dot {
    position: absolute;
    left: -0.25rem;
    top: 50%;
    width: 0.5rem;
    height: 0.5rem;
    margin-top: -0.25rem;
    border-radius: 9999px;
    background: color-mix(in oklab, var(--uk-acc) 85%, transparent);
    opacity: 0;
    animation: flow 1.4s ease-in-out infinite;
  }
  /* The hero flow motion — deliberately longer than the house
     150ms micro-cadence; it loops and never gates dismissal. */
  @keyframes flow {
    0% {
      transform: translateX(0) scale(0.6);
      opacity: 0;
    }
    20% {
      opacity: 1;
    }
    80% {
      opacity: 1;
    }
    100% {
      transform: translateX(7rem) scale(0.6);
      opacity: 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    /* Fade-only: the travelling dots disappear, the faint track
       stays as a static "these two are connected" hint. */
    .flow-dot {
      display: none;
    }
  }
</style>
