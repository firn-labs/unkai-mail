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
  <circle cx="6" cy="8" r="2.5"/>
  <circle cx="12" cy="7" r="2.8"/>
  <circle cx="18" cy="8" r="2.5"/>
  <path d="M2 18c0-2.2 1.8-4 4-4s4 1.8 4 4"/>
  <path d="M8 18c0-2.4 1.8-4.3 4-4.3s4 1.9 4 4.3"/>
  <path d="M14 18c0-2.2 1.8-4 4-4s4 1.8 4 4"/>
</svg>
