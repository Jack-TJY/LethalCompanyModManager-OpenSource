<script setup lang="ts">
import { invoke, isTauri } from "@tauri-apps/api/core";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { onMounted, onUnmounted, ref } from "vue";
import UiIcon from "./UiIcon.vue";

type Appearance = {
  dark: boolean;
  glass: boolean;
  nativeCaption: boolean;
  systemBackdrop: boolean;
};
const appearance = ref<Appearance | null>(null);
const maximized = ref(false);
const cleanup: UnlistenFn[] = [];
const desktop = isTauri() ? getCurrentWindow() : null;
const edges = [
  "North",
  "NorthEast",
  "East",
  "SouthEast",
  "South",
  "SouthWest",
  "West",
  "NorthWest",
] as const;
let request = 0;
let disposed = false;
let resizeTimer: ReturnType<typeof setTimeout> | undefined;

async function syncAppearance() {
  if (!desktop) return;
  const id = ++request;
  try {
    const value = await invoke<Appearance>("window_appearance");
    if (disposed || id !== request) return;
    appearance.value = value;
    const root = document.documentElement;
    root.dataset.theme = value.dark ? "dark" : "light";
    root.dataset.glass = value.glass ? "on" : "off";
    root.dataset.backdrop = value.systemBackdrop ? "system" : "local";
  } catch {
    // The system media queries and original window decorations remain usable.
  }
}

async function syncMaximized() {
  if (desktop && !appearance.value?.nativeCaption) {
    maximized.value = await desktop.isMaximized().catch(() => maximized.value);
  }
}

function afterResize() {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => void syncMaximized(), 80);
}

function register(listener: Promise<UnlistenFn>) {
  void listener
    .then((dispose) => {
      if (disposed) dispose();
      else cleanup.push(dispose);
    })
    .catch(() => {});
}

const preferences = [
  "(prefers-color-scheme: dark)",
  "(prefers-reduced-transparency: reduce)",
  "(forced-colors: active)",
].map((query) => window.matchMedia(query));
const sync = () => void syncAppearance();

onMounted(() => {
  void syncAppearance().then(syncMaximized);
  if (!desktop) return;
  register(desktop.onThemeChanged(sync));
  register(
    desktop.onFocusChanged(({ payload }) => {
      if (payload) sync();
    }),
  );
  register(desktop.onResized(afterResize));
  preferences.forEach((query) => query.addEventListener("change", sync));
  window.addEventListener("keydown", handleMenuKey);
});
onUnmounted(() => {
  disposed = true;
  clearTimeout(resizeTimer);
  cleanup.forEach((dispose) => dispose());
  preferences.forEach((query) => query.removeEventListener("change", sync));
  window.removeEventListener("keydown", handleMenuKey);
});

async function toggleMaximize() {
  await desktop?.toggleMaximize();
  await syncMaximized();
}

function openWindowMenu(atCursor = true) {
  void invoke("window_system_menu", { atCursor }).catch(() => {});
}

function handleMenuKey(event: KeyboardEvent) {
  if (
    event.altKey &&
    event.code === "Space" &&
    appearance.value?.nativeCaption === false
  ) {
    event.preventDefault();
    if (!event.repeat) openWindowMenu(false);
  }
}

function resize(event: MouseEvent, direction: (typeof edges)[number]) {
  if (event.button !== 0 || !desktop) return;
  event.preventDefault();
  void invoke("window_start_drag", { region: direction }).catch(() => {});
}

function dragCaption(event: MouseEvent) {
  if (event.button !== 0 || !desktop) return;
  event.preventDefault();
  const action =
    event.detail === 2
      ? toggleMaximize()
      : invoke("window_start_drag", { region: "Caption" });
  void action.catch(() => {});
}
</script>

<template>
  <header
    v-if="desktop && appearance?.nativeCaption === false"
    class="app-chrome"
  >
    <div
      class="caption-drag"
      @mousedown="dragCaption"
      @contextmenu.prevent="openWindowMenu()"
    >
      <span class="caption-mark"><UiIcon name="grid" /></span>
      <span class="caption-title">致命公司模组管理器</span>
    </div>
    <div class="caption-controls" aria-label="窗口控制">
      <button
        type="button"
        title="最小化"
        aria-label="最小化"
        @click="desktop.minimize()"
      >
        <UiIcon name="minimize" />
      </button>
      <button
        type="button"
        :title="maximized ? '还原' : '最大化'"
        :aria-label="maximized ? '还原' : '最大化'"
        @click="toggleMaximize"
      >
        <UiIcon :name="maximized ? 'restore' : 'maximize'" />
      </button>
      <button
        type="button"
        class="caption-close"
        title="关闭"
        aria-label="关闭"
        @click="desktop.close()"
      >
        <UiIcon name="close" />
      </button>
    </div>
  </header>
  <template v-if="desktop && appearance?.nativeCaption === false && !maximized">
    <span
      v-for="edge in edges"
      :key="edge"
      :class="['resize-handle', edge.toLowerCase()]"
      aria-hidden="true"
      @mousedown="resize($event, edge)"
    />
  </template>
</template>

<style scoped>
.app-chrome {
  display: flex;
  min-height: 44px;
  border-bottom: 1px solid var(--border);
  background: var(--chrome);
  backdrop-filter: blur(18px);
  user-select: none;
}
.caption-drag {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 10px;
  padding-inline: 18px;
}
.caption-drag > * {
  pointer-events: none;
}
.caption-mark {
  display: grid;
  place-items: center;
  width: 21px;
  height: 21px;
  border-radius: 6px;
  background: var(--primary);
  color: var(--on-primary);
}
.caption-mark svg {
  width: 12px;
  height: 12px;
}
.caption-title {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 12px;
  font-weight: 650;
}
.caption-controls {
  display: flex;
}
.caption-controls button {
  width: 46px;
  padding: 0;
  border: 0;
  border-radius: 0;
  background: transparent;
}
.caption-controls button:focus-visible {
  outline-offset: -3px;
}
.caption-controls button:enabled:hover {
  background: var(--hover);
}
.caption-controls .caption-close:enabled:hover {
  background: #c42b1c;
  color: #fff;
}
.caption-controls svg {
  width: 15px;
  height: 15px;
}
.resize-handle {
  position: fixed;
  z-index: 2;
}
.north,
.south {
  left: 8px;
  right: 8px;
  height: 5px;
  cursor: ns-resize;
}
.north {
  top: 0;
}
.south {
  bottom: 0;
}
.east,
.west {
  top: 8px;
  bottom: 8px;
  width: 5px;
  cursor: ew-resize;
}
.east {
  right: 0;
}
.west {
  left: 0;
}
.northeast,
.southeast,
.southwest,
.northwest {
  width: 8px;
  height: 8px;
}
.northeast {
  top: 0;
  right: 0;
  cursor: nesw-resize;
}
.southeast {
  bottom: 0;
  right: 0;
  cursor: nwse-resize;
}
.southwest {
  bottom: 0;
  left: 0;
  cursor: nesw-resize;
}
.northwest {
  top: 0;
  left: 0;
  cursor: nwse-resize;
}
</style>
