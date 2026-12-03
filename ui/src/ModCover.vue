<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from "vue";
import { catalogCover } from "./api/catalog";

const props = defineProps<{ iconUrl: string | null }>();
const element = ref<HTMLElement | null>(null);
const visible = ref(false);
const failedIcon = ref<string | null>(null);
const cover = ref<{ url: string; iconUrl: string | null } | null>(null);
let observer: IntersectionObserver | undefined;

onMounted(() => {
  if (!element.value) return;
  observer = new IntersectionObserver(
    (entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      visible.value = true;
      observer?.disconnect();
    },
    { rootMargin: "80px" },
  );
  observer.observe(element.value);
});

onUnmounted(() => observer?.disconnect());

watch(
  [visible, () => props.iconUrl, failedIcon],
  async ([isVisible, iconUrl, failed], _, onCleanup) => {
    if (!isVisible) return;
    let active = true;
    let url: string | undefined;
    onCleanup(() => {
      active = false;
      if (url) URL.revokeObjectURL(url);
    });
    cover.value = null;
    const source = iconUrl && iconUrl !== failed ? iconUrl : null;
    try {
      const blob = await catalogCover(source);
      if (!active) return;
      url = URL.createObjectURL(blob);
      cover.value = { url, iconUrl: source };
    } catch {
      if (active && source) failedIcon.value = source;
    }
  },
);

function imageFailed(event: Event) {
  if (!(event.target instanceof HTMLImageElement)) return;
  if (event.target.src !== cover.value?.url) return;
  if (cover.value.iconUrl) {
    failedIcon.value = cover.value.iconUrl;
  } else {
    URL.revokeObjectURL(cover.value.url);
    cover.value = null;
  }
}
</script>

<template>
  <span ref="element" class="cover" aria-hidden="true">
    <img
      v-if="cover"
      :key="cover.url"
      :src="cover.url"
      :class="{ game: !cover.iconUrl }"
      alt=""
      decoding="async"
      @error="imageFailed"
    />
  </span>
</template>

<style scoped>
.cover {
  display: block;
  width: var(--cover-size, 3rem);
  height: var(--cover-size, 3rem);
  overflow: hidden;
  border-radius: 0.375rem;
  background: var(--hover);
}
img {
  display: block;
  width: 100%;
  height: 100%;
  object-fit: cover;
}
img.game {
  object-fit: contain;
}
</style>
