<script lang="ts">
  /**
   * The logo of Unkai Mail in the style the user picked, or in `style`.
   * The pictures come from the backend, which uses the same ones for the
   * tray and the windows.
   */
  import * as api from './api'
  import { logoStyle } from './logoStyle.svelte'

  interface Props {
    /** Edge length. */
    size?: number
    style?: string
  }
  const { size = 28, style = logoStyle.current }: Props = $props()
</script>

<img
  class="flex-none object-contain"
  src={api.platform.assetUrl(style, 'unkai-logo')}
  alt=""
  width={size}
  height={size}
  draggable="false"
/>
