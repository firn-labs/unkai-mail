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
  <rect x="3" y="4" width="18" height="16" rx="1"/>
  <path d="M9 4v16"/>
  <path d="M15 4v16"/>
  <path d="M3 10h6"/>
  <path d="M3 16h6"/>
  <path d="M15 10h6"/>
  <path d="M15 16h6"/>
  <path d="M12 4v16" stroke-width="2.4"/>
</svg>
