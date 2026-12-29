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
  <circle cx="9" cy="8" r="3.5"/>
  <circle cx="17" cy="9" r="2.5"/>
  <path d="M3 19c0-3.3 2.7-6 6-6s6 2.7 6 6"/>
  <path d="M15 19c0-2.4 1.7-4.5 4-5"/>
</svg>
