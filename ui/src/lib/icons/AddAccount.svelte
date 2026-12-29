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
  <circle cx="10" cy="9" r="3.5"/>
  <path d="M3 19c0-3.9 3.1-7 7-7 1.1 0 2.2.3 3.1.7"/>
  <path d="M18 14v6"/>
  <path d="M15 17h6"/>
</svg>
