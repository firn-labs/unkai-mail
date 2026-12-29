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
  <path d="M5 5h4v4c0 2.5-1.5 4-4 5v-2c1.5-.5 2-1.5 2-3H5V5z" fill="currentColor" stroke="none"/>
  <path d="M14 5h4v4c0 2.5-1.5 4-4 5v-2c1.5-.5 2-1.5 2-3h-2V5z" fill="currentColor" stroke="none"/>
</svg>
