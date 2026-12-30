<script lang="ts">
  /**
   * The mark of Unkai Mail: a cloud rising out of an envelope.
   *
   * The cloud is pale while all mail is read and lights up when something
   * new is there, in the app as in the tray.  The same paths are the source
   * of the app icons in `logos/unkai-logo-v3`.
   */
  interface Props {
    /** Edge length of the tile. */
    size?: number
    /** There is unread mail. */
    lit?: boolean
  }
  let { size = 28, lit = false }: Props = $props()
</script>

<span class="tile" style="width: {size}px; height: {size}px; border-radius: {size * 0.225}px">
  <svg width={size * 0.8} height={size * 0.8} viewBox="0 0 24 24" aria-hidden="true">
    <path
      class={lit ? 'lit' : 'cloud'}
      d="M4.4 7.81A3.1 3.1 0 0 1 7.5 4.75A4.75 4.75 0 0 1 16.2 4.35A3.3 3.3 0 0 1 19.6 7.81L12 13.3Z"
    />
    <path
      fill="#ffffff"
      d="M3 9.9a.9.9 0 0 1 1.43-.73L12 14.7l7.57-5.53A.9.9 0 0 1 21 9.9V18a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3Z"
    />
  </svg>
</span>

<style>
  .tile {
    display: grid;
    place-items: center;
    flex: none;
    background: var(--uk-brand);
  }
  .cloud {
    fill: #ffffff;
    opacity: 0.68;
  }
  .lit {
    fill: #f2b765;
  }
</style>
