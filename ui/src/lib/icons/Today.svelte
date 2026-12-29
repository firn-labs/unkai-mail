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
  <rect x="3" y="5" width="18" height="16" rx="2"/>
  <path d="M3 10h18"/>
  <path d="M8 3v4"/>
  <path d="M16 3v4"/>
  <circle cx="12" cy="15" r="2.4" fill="currentColor" stroke="none"/>
</svg>
