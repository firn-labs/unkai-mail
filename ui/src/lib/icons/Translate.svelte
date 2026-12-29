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
  <path d="M3 6h7"/>
  <path d="M6.5 6v9"/>
  <path d="M4 18l5-9 5 9"/>
  <path d="M5 15h8"/>
  <path d="M14 9l3 3-3 3"/>
  <path d="M21 9l-3 3 3 3"/>
  <path d="M15 12h5"/>
</svg>
