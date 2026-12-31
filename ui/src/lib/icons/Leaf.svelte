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
  <path d="M6 18C3.8 11 8.5 4.5 20 4c.5 10.5-5 16-12 14.5"/>
  <path d="M4 21c1.5-4.5 5-8.5 9.5-10.5"/>
</svg>
