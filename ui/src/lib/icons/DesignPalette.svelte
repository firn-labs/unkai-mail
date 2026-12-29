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
  <path d="M12 3a9 9 0 1 0 0 18c1.5 0 2-1 2-2s-.5-1-.5-2 .5-1.5 1.5-1.5h2a4 4 0 0 0 4-4 9 9 0 0 0-9-8.5z"/>
  <circle cx="7.5" cy="11" r="1.1" fill="currentColor" stroke="none"/>
  <circle cx="10" cy="6.5" r="1.1" fill="currentColor" stroke="none"/>
  <circle cx="15" cy="7" r="1.1" fill="currentColor" stroke="none"/>
  <circle cx="17.5" cy="11.5" r="1.1" fill="currentColor" stroke="none"/>
</svg>
