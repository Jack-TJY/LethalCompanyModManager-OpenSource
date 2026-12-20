<script setup lang="ts">
const paths = {
  grid: "M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z",
  browse: "M3 9h18l-2-5H5z M4 9v11h16V9 M9 20v-6h6v6",
  settings: "M4 7h16 M4 17h16 M9 4v6 M15 14v6",
  play: "M8 5v14l11-7z",
  close: "M6 6l12 12 M18 6L6 18",
  minimize: "M5 15h14",
  maximize: "M6 6h12v12H6z",
  restore: "M8 8h11v11H8z M5 15V5h10",
  plus: "M12 5v14 M5 12h14",
  copy: "M8 8h12v12H8z M4 16V4h12",
  game: "M7 8h10a4 4 0 0 1 4 3.4l1 5a2 2 0 0 1-3.4 1.7L16 15H8l-2.6 3.1A2 2 0 0 1 2 16.4l1-5A4 4 0 0 1 7 8Z M7 10v4 M5 12h4 M16 12h.01 M19 12h.01",
  search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14Z M16 16l5 5",
  radar:
    "M12 12m-9 0a9 9 0 1 0 18 0a9 9 0 1 0 -18 0 M12 12m-5 0a5 5 0 1 0 10 0a5 5 0 1 0 -10 0 M12 12l6-6",
  link: "M10 14l4-4 M8.5 15.5l-1 1a3.5 3.5 0 0 1-5-5l4-4a3.5 3.5 0 0 1 5 0 M15.5 8.5l1-1a3.5 3.5 0 0 1 5 5l-4 4a3.5 3.5 0 0 1-5 0",
} as const;

defineProps<{ name: keyof typeof paths }>();
</script>

<template>
  <svg
    viewBox="0 0 24 24"
    aria-hidden="true"
    focusable="false"
    fill="none"
    stroke="currentColor"
    stroke-width="1.6"
    stroke-linecap="round"
    stroke-linejoin="round"
  >
    <path :d="paths[name]" />
  </svg>
</template>
