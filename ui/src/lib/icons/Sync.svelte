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
  <path d="M21 12a9 9 0 0 1-15.5 6.3L3 16"/>
  <path d="M3 12a9 9 0 0 1 15.5-6.3L21 8"/>
  <path d="M21 4v4h-4"/>
  <path d="M3 20v-4h4"/>
</svg>
