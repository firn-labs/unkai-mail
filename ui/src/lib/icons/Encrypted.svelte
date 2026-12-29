<script lang="ts">
  let { size = 20, class: className = '' }: { size?: number | string; class?: string } = $props();
</script>

<svg
  xmlns="http://www.w3.org/2000/svg"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.6"
  stroke-linecap="round"
  stroke-linejoin="round"
  class={className}
  aria-hidden="true"
>
  <path d="M12 3l8 3v5c0 5-3.5 9-8 10-4.5-1-8-5-8-10V6l8-3z"/>
  <rect x="9" y="11" width="6" height="5" rx="1"/>
  <path d="M10.5 11V9.5a1.5 1.5 0 0 1 3 0V11"/>
</svg>
