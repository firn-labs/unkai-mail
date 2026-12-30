<script lang="ts">
  // Guided welcome tour (#420) — a coach-mark overlay that walks a
  // new user through the app's key surfaces right after first-run
  // setup (and on demand from Settings → General).
  //
  // How targeting works: the places worth showing carry a
  // `data-tour="<key>"` attribute (the tabs and the search in the top
  // bar, the folders, the mail list, the day horizon, …).  Each step
  // names one of those keys; on entry we query *all* matching elements
  // and frame the union of their bounding boxes.
  //
  // Steps whose target isn't on screen (e.g. the day
  // horizon when it is switched off) degrade to a centered card instead of
  // pointing at nothing — the tour never hard-depends on a DOM
  // shape, so a stale anchor is a cosmetic downgrade, not a crash.
  //
  // The spotlight itself is the classic cutout trick: one absolutely
  // positioned div sitting on the target with a huge box-shadow
  // painting the dim layer, so the highlighted region stays at full
  // brightness without any compositing work.  The root div covers
  // the viewport and swallows pointer events, making the app inert
  // while the tour runs (same modality contract as our dialogs).
  import { anchorRect, visualToLayoutRatio } from './coords'
  import { m } from '../paraglide/messages'

  interface Props {
    /** Fired when the tour ends — finished *or* skipped.  The
        caller records completion either way ("skippable at any
        step; remembers completion"). */
    onclose: () => void
  }
  let { onclose }: Props = $props()

  interface TourStep {
    /** `data-tour` key to spotlight; `null` renders a centered card. */
    anchor: string | null
    title: () => string
    body: () => string
  }

  const STEPS: TourStep[] = [
    { anchor: 'tabs', title: m.tour_nextcloud_title, body: m.tour_nextcloud_body },
    { anchor: 'folders', title: m.tour_folders_title, body: m.tour_folders_body },
    { anchor: 'mail-list', title: m.tour_triage_title, body: m.tour_triage_body },
    { anchor: 'search', title: m.tour_search_title, body: m.tour_search_body },
    { anchor: 'horizon', title: m.tour_horizon_title, body: m.tour_horizon_body },
    { anchor: 'settings', title: m.tour_settings_title, body: m.tour_settings_body },
  ]

  let index = $state(0)
  const step = $derived(STEPS[index])

  let winW = $state(window.innerWidth)
  let winH = $state(window.innerHeight)

  interface Rect {
    top: number
    left: number
    width: number
    height: number
  }
  /** Spotlight box for the current step, `null` → centered card. */
  let rect = $state<Rect | null>(null)

  /** Breathing room between the target's edge and the cutout. */
  const SPOT_PAD = 6
  /** Gap between the spotlight and the tooltip card. */
  const MARGIN = 12

  function measure() {
    const anchor = STEPS[index].anchor
    if (!anchor) {
      rect = null
      return
    }
    const els = document.querySelectorAll(`[data-tour="${anchor}"]`)
    let top = Infinity
    let left = Infinity
    let right = -Infinity
    let bottom = -Infinity
    let found = false
    for (const el of els) {
      // Layout-space rect: the spotlight div lives inside the
      // zoomed root, so a raw visual-space rect would drift off
      // the target under the UI-scale zoom (#191).
      const r = anchorRect(el as HTMLElement)
      // display:none / unmounted-but-queried elements measure 0×0 —
      // they'd drag the union box to the viewport origin.
      if (r.width === 0 && r.height === 0) continue
      found = true
      top = Math.min(top, r.top)
      left = Math.min(left, r.left)
      right = Math.max(right, r.right)
      bottom = Math.max(bottom, r.bottom)
    }
    if (!found) {
      rect = null
      return
    }
    rect = {
      top: top - SPOT_PAD,
      left: left - SPOT_PAD,
      width: right - left + SPOT_PAD * 2,
      height: bottom - top + SPOT_PAD * 2,
    }
  }

  $effect(() => {
    // Re-measure when the step changes or the window resizes.  The
    // rAF defers past the current layout flush so a target that
    // mounted in the same tick (tour opening right as the inbox
    // renders) is measured after it has real geometry.
    void index
    void winW
    void winH
    const raf = requestAnimationFrame(measure)
    return () => cancelAnimationFrame(raf)
  })

  // Live card size for placement math; the bindings below keep
  // these honest once the card renders, the defaults only cover
  // the first frame.
  let cardW = $state(320)
  let cardH = $state(200)

  /** Tooltip position next to the spotlight: try right → below →
      above → left, then clamp into the viewport.  `null` while the
      step has no target (centered layout takes over). */
  const cardPos = $derived.by(() => {
    if (!rect) return null
    const r = rect
    // `winW`/`winH` are visual pixels (svelte:window bindings, kept
    // raw so resizes stay reactive); the placement math runs in
    // layout space alongside `rect` and the card's clientWidth.
    const ratio = visualToLayoutRatio()
    const vw = winW * ratio
    const vh = winH * ratio
    let top: number
    let left: number
    if (r.left + r.width + MARGIN + cardW <= vw) {
      left = r.left + r.width + MARGIN
      top = r.top
    } else if (r.top + r.height + MARGIN + cardH <= vh) {
      left = r.left
      top = r.top + r.height + MARGIN
    } else if (r.top - MARGIN - cardH >= 0) {
      left = r.left
      top = r.top - MARGIN - cardH
    } else {
      left = r.left - MARGIN - cardW
      top = r.top
    }
    left = Math.min(Math.max(MARGIN, left), Math.max(MARGIN, vw - cardW - MARGIN))
    top = Math.min(Math.max(MARGIN, top), Math.max(MARGIN, vh - cardH - MARGIN))
    return { top, left }
  })

  function next() {
    if (index < STEPS.length - 1) index++
    else onclose()
  }
  function back() {
    if (index > 0) index--
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault()
      onclose()
    } else if (e.key === 'ArrowRight') {
      e.preventDefault()
      next()
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault()
      back()
    }
  }
</script>

<svelte:window bind:innerWidth={winW} bind:innerHeight={winH} onkeydown={onKeydown} />

{#snippet card(style: string)}
  <section
    class="pointer-events-auto absolute flex w-[340px] max-w-[90%] flex-col gap-3 rounded-2xl bg-sheet p-5 text-ink shadow-[var(--uk-pop),0_0_0_2px_var(--uk-acc)]"
    {style}
    bind:clientWidth={cardW}
    bind:clientHeight={cardH}
    aria-live="polite"
  >
    <span class="uk-sm uk-m">{m.tour_step_of({ n: index + 1, total: STEPS.length })}</span>
    <h2 class="text-base leading-[22px] font-semibold">{step.title()}</h2>
    <p class="uk-s2">{step.body()}</p>
    <div class="uk-r">
      <span class="uk-grow">
        {#if index < STEPS.length - 1}<button class="uk-lnk uk-sm" onclick={onclose}>{m.tour_skip()}</button>{/if}
      </span>
      {#if index > 0}<button class="uk-btn sml q" onclick={back}>{m.tour_back()}</button>{/if}
      <button class="uk-btn sml pri" onclick={next}>{index === STEPS.length - 1 ? m.tour_finish() : m.tour_next()}</button>
    </div>
  </section>
{/snippet}

<!-- z-[70] sits above the dialogs, so the tour can never end up
     underneath one. -->
<div class="fixed inset-0 z-[70]" role="dialog" aria-modal="true" aria-label={step.title()}>
  {#if rect}
    <div
      class="pointer-events-none absolute rounded-xl shadow-[0_0_0_2px_var(--uk-acc),0_0_0_9999px_rgb(16_21_28_/_0.38)]"
      style="top: {rect.top}px; left: {rect.left}px; width: {rect.width}px; height: {rect.height}px"
      aria-hidden="true"
    ></div>
  {:else}
    <div class="uk-dim absolute inset-0" aria-hidden="true"></div>
  {/if}
  {@render card(cardPos ? `top: ${cardPos.top}px; left: ${cardPos.left}px` : 'top: 50%; left: 50%; transform: translate(-50%, -50%)')}
</div>
