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
  <circle cx="12" cy="12" r="9"/>
  <circle cx="8" cy="12" r="1.1" fill="currentColor" stroke="none"/>
  <circle cx="12" cy="12" r="1.1" fill="currentColor" stroke="none"/>
  <circle cx="16" cy="12" r="1.1" fill="currentColor" stroke="none"/>
</svg>
