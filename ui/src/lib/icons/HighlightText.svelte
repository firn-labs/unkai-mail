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
  <path d="M9 13l-4 4 2 2 4-4"/>
  <path d="M11 11l6-6 4 4-6 6"/>
  <path d="M9 13l6 6"/>
  <path d="M3 21h18"/>
</svg>
