<script lang="ts">
  /**
   * WindowFrame — minimise, maximise and close, and a strip to move the
   * window by.  Only on Windows, where the app has no system title bar
   * (`windowFrame.ts`).
   *
   * `main.ts` mounts it once per window, next to the app and not in it, so
   * the buttons work on every screen and while a dialog is open.
   */
  import Icon from './Icon.svelte'
  import { closeWindow, dragRegion, minimizeWindow, toggleMaximizeWindow, watchMaximized } from './windowFrame'
  import { m } from '../paraglide/messages'

  let maximized = $state(false)
  $effect(() => watchMaximized((now) => (maximized = now)))

  const sizeLabel = $derived(maximized ? m.window_restore() : m.window_maximize())
</script>

<!-- As in a system title bar, the buttons are not in the tab order: Alt+F4,
     Alt+Space and Win+arrow do the same. -->
<div class="uk-win-drag" {@attach dragRegion}></div>
<div class="uk-win">
  <button type="button" tabindex="-1" title={m.window_minimize()} aria-label={m.window_minimize()} onclick={minimizeWindow}>
    <Icon name="minimize" size={16} />
  </button>
  <button type="button" tabindex="-1" title={sizeLabel} aria-label={sizeLabel} onclick={toggleMaximizeWindow}>
    <Icon name={maximized ? 'restore' : 'maximize'} size={16} />
  </button>
  <button type="button" tabindex="-1" class="d" title={m.window_close()} aria-label={m.window_close()} onclick={closeWindow}>
    <Icon name="close" size={16} />
  </button>
</div>
