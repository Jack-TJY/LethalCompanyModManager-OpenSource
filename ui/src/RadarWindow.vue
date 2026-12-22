<script setup lang="ts">
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { computed, onMounted, onUnmounted, ref, shallowRef } from "vue";
import {
  connectNavigator,
  disconnectNavigator,
  type LinkState,
  type RadarStatus,
  type RadarUpdate,
} from "./api/navigator";
import "./app.css";

const profileId = ref(
  new URLSearchParams(window.location.search).get("profile") ?? "",
);
const link = shallowRef<LinkState>({ state: "connecting" });
const status = shallowRef<RadarStatus | null>(null);
const canvas = ref<HTMLCanvasElement | null>(null);
const stage = ref<HTMLElement | null>(null);
const hasFrame = ref(false);
const fps = ref(0);
const latency = ref<number | null>(null);
const frameAge = ref(0);
const pinned = ref(false);
const connectError = ref(false);

let latestFrame: ImageBitmap | null = null;
let pendingJpeg: Uint8Array<ArrayBuffer> | null = null;
let decoding = false;
let frameTimes: number[] = [];
let lastFrameAt = 0;
let timer = 0;
let resize: ResizeObserver | null = null;
let unlisten: UnlistenFn | null = null;
let disposed = false;

const connected = computed(() => link.value.state === "connected");

const phaseLabel = computed(() => {
  switch (status.value?.phase) {
    case "menu":
      return "主菜单";
    case "orbit":
      return "轨道中";
    case "transit":
      return "降落或起飞中";
    case "landed":
      return "已着陆";
    default:
      return "";
  }
});

const linkLabel = computed(() => {
  switch (link.value.state) {
    case "connected":
      return "已连接";
    case "connecting":
      return "正在连接";
    case "waiting_for_game":
      return "等待游戏";
    case "lost":
      return "连接中断";
    default:
      return "未连接";
  }
});

/** The message over the radar area, or null when frames are flowing. */
const overlay = computed<{ title: string; hint?: string } | null>(() => {
  if (connectError.value)
    return { title: "无法打开雷达连接", hint: "请关闭此窗口后重试。" };
  const state = link.value;
  switch (state.state) {
    case "waiting_for_game":
      return {
        title: "等待游戏",
        hint: "用模组版启动此配置，并确认配置中装有领航员桥接模组。",
      };
    case "connecting":
      return { title: "正在连接游戏…" };
    case "lost":
      return { title: "与游戏的连接中断", hint: "正在自动重试。" };
    case "discovery_invalid":
      return {
        title: "桥接文件异常",
        hint: "配置目录中的雷达桥接文件不是普通文件，已停止连接。",
      };
    case "rejected":
      return rejection(state.code);
    case "connected":
      if (status.value?.phase === "menu")
        return { title: "游戏在主菜单", hint: "进入飞船后显示雷达。" };
      if (!hasFrame.value) return { title: "等待雷达画面…" };
      return null;
  }
  return null;
});

function rejection(code: string) {
  switch (code) {
    case "TOKEN_REJECTED":
      return { title: "连接被拒绝", hint: "令牌不符，请重新启动游戏。" };
    case "PROTOCOL_UNSUPPORTED":
      return {
        title: "版本不兼容",
        hint: "领航员桥接模组与管理器的协议版本不同，请更新到配套版本。",
      };
    case "BUSY":
      return {
        title: "游戏已连接其他雷达窗口",
        hint: "关闭其他窗口后会自动连接。",
      };
    case "PROTOCOL_ERROR":
      return { title: "收到无法识别的数据", hint: "已断开，正在重试。" };
    default:
      return { title: "连接被拒绝", hint: `错误代码 ${code}` };
  }
}

function onUpdate(update: RadarUpdate) {
  if (disposed) return;
  switch (update.kind) {
    case "state":
      link.value = update.link;
      if (update.link.state !== "connected") {
        fps.value = 0;
        latency.value = null;
      }
      break;
    case "status":
      status.value = update.status;
      break;
    case "frame": {
      const now = performance.now();
      lastFrameAt = now;
      frameTimes.push(now);
      latency.value = Math.max(0, Date.now() - update.frame.capturedAtMs);
      // Keep only the newest frame while one is decoding; never build a backlog.
      pendingJpeg = update.jpeg;
      if (!decoding) void decodeNext();
      break;
    }
  }
}

async function decodeNext() {
  decoding = true;
  while (pendingJpeg && !disposed) {
    const jpeg = pendingJpeg;
    pendingJpeg = null;
    try {
      const bitmap = await createImageBitmap(
        new Blob([jpeg], { type: "image/jpeg" }),
      );
      latestFrame?.close();
      latestFrame = bitmap;
      hasFrame.value = true;
      fitWindow(bitmap.width, bitmap.height);
      draw();
    } catch {
      // A damaged frame is skipped; the next one replaces it.
    }
  }
  decoding = false;
}

let fittedTo = "";

/**
 * Sizes the window so the radar fills it without side bars, once per frame size.
 * Afterwards the user can resize freely; the frame is then letterboxed as usual.
 */
function fitWindow(frameWidth: number, frameHeight: number) {
  const key = `${frameWidth}x${frameHeight}`;
  const area = stage.value;
  if (key === fittedTo || !area || frameWidth <= 0 || frameHeight <= 0) return;
  fittedTo = key;
  const aspect = frameWidth / frameHeight;
  // Header and banners above the radar, in CSS pixels (= logical pixels).
  const chrome = window.innerHeight - area.clientHeight;
  const maxStageHeight = Math.max(240, screen.availHeight * 0.9 - chrome - 40);
  const maxStageWidth = Math.max(320, screen.availWidth * 0.9);
  let stageWidth = Math.min(window.innerWidth, maxStageWidth);
  let stageHeight = stageWidth / aspect;
  if (stageHeight > maxStageHeight) {
    stageHeight = maxStageHeight;
    stageWidth = stageHeight * aspect;
  }
  void getCurrentWindow()
    .setSize(
      new LogicalSize(
        Math.max(320, Math.round(stageWidth)),
        Math.round(stageHeight + chrome),
      ),
    )
    .catch(() => {});
}

function draw() {
  const element = canvas.value;
  const area = stage.value;
  if (!element || !area) return;
  const ratio = window.devicePixelRatio || 1;
  const width = Math.max(1, Math.round(area.clientWidth * ratio));
  const height = Math.max(1, Math.round(area.clientHeight * ratio));
  if (element.width !== width || element.height !== height) {
    element.width = width;
    element.height = height;
  }
  const context = element.getContext("2d");
  if (!context) return;
  context.clearRect(0, 0, width, height);
  const frame = latestFrame;
  if (!frame) return;
  const scale = Math.min(width / frame.width, height / frame.height);
  const drawWidth = frame.width * scale;
  const drawHeight = frame.height * scale;
  context.imageSmoothingQuality = "high";
  context.drawImage(
    frame,
    (width - drawWidth) / 2,
    (height - drawHeight) / 2,
    drawWidth,
    drawHeight,
  );
}

function tick() {
  const now = performance.now();
  frameTimes = frameTimes.filter((time) => now - time <= 1000);
  fps.value = frameTimes.length;
  frameAge.value = lastFrameAt ? (now - lastFrameAt) / 1000 : 0;
}

async function connect(id: string) {
  connectError.value = false;
  link.value = { state: "connecting" };
  status.value = null;
  hasFrame.value = false;
  fittedTo = "";
  latestFrame?.close();
  latestFrame = null;
  draw();
  try {
    await connectNavigator(id, onUpdate);
  } catch {
    connectError.value = true;
  }
}

async function togglePinned() {
  const next = !pinned.value;
  try {
    await getCurrentWindow().setAlwaysOnTop(next);
    pinned.value = next;
  } catch {
    // The window keeps its current stacking if the platform refuses.
  }
}

onMounted(async () => {
  timer = window.setInterval(tick, 500);
  if (stage.value) {
    resize = new ResizeObserver(() => draw());
    resize.observe(stage.value);
  }
  unlisten = await listen<string>("navigator-profile", (event) => {
    if (event.payload !== profileId.value) {
      profileId.value = event.payload;
      void connect(event.payload);
    }
  });
  try {
    pinned.value = await getCurrentWindow().isAlwaysOnTop();
  } catch {
    pinned.value = false;
  }
  if (profileId.value) void connect(profileId.value);
  else connectError.value = true;
});

onUnmounted(() => {
  disposed = true;
  window.clearInterval(timer);
  resize?.disconnect();
  unlisten?.();
  latestFrame?.close();
  void disconnectNavigator().catch(() => {});
});
</script>

<template>
  <div class="radar-window">
    <header class="radar-bar">
      <span class="link" :data-state="link.state">
        <span class="dot" aria-hidden="true" />{{ linkLabel }}
      </span>
      <span v-if="connected && phaseLabel" class="chip">{{ phaseLabel }}</span>
      <span v-if="connected && status?.radarTarget" class="chip target">
        跟随 · {{ status.radarTarget }}
      </span>
      <span class="spacer" />
      <span v-if="connected && hasFrame" class="metrics" aria-live="off">
        {{ fps }} 帧/秒<template v-if="latency !== null">
          · 延迟 {{ latency }} ms</template
        >
      </span>
      <button
        type="button"
        class="pin"
        :aria-pressed="pinned"
        title="让雷达窗口保持在其他窗口之上（独占全屏的游戏除外）"
        @click="togglePinned"
      >
        {{ pinned ? "取消置顶" : "置顶" }}
      </button>
    </header>
    <p
      v-if="connected && status?.screenMode === 'exclusive_fullscreen'"
      class="banner"
      role="alert"
    >
      游戏正在独占全屏运行，切换到雷达窗口时游戏会被最小化。请在游戏设置中改用无边框或窗口模式。
    </p>
    <p
      v-else-if="connected && status && !status.runInBackground"
      class="banner"
      role="alert"
    >
      游戏未设置为后台运行，切换焦点时画面可能暂停。
    </p>
    <main ref="stage" class="radar-stage">
      <canvas
        ref="canvas"
        :class="{ dim: !!overlay }"
        role="img"
        aria-label="飞船雷达画面"
      />
      <div v-if="overlay" class="overlay" role="status">
        <strong>{{ overlay.title }}</strong>
        <span v-if="overlay.hint">{{ overlay.hint }}</span>
      </div>
      <div v-else-if="frameAge > 3" class="stale" role="status">
        画面已 {{ Math.floor(frameAge) }} 秒未更新
      </div>
    </main>
  </div>
</template>

<style scoped>
.radar-window {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--canvas);
  color: var(--text);
}
.radar-bar {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  padding: 8px 12px;
  border-bottom: 1px solid var(--border);
  background: var(--surface);
  font-size: 0.86rem;
}
.link {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-weight: 600;
}
.dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--muted);
}
.link[data-state="connected"] .dot {
  background: var(--success);
}
.link[data-state="rejected"] .dot,
.link[data-state="discovery_invalid"] .dot,
.link[data-state="lost"] .dot {
  background: var(--error);
}
.chip {
  padding: 2px 8px;
  border: 1px solid var(--border);
  border-radius: 999px;
  color: var(--muted);
}
.target {
  max-width: 220px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.spacer {
  flex: 1;
}
.metrics {
  color: var(--muted);
  font-variant-numeric: tabular-nums;
}
.pin {
  padding: 3px 10px;
}
.pin[aria-pressed="true"] {
  background: var(--primary);
  color: var(--on-primary);
}
.banner {
  margin: 0;
  padding: 8px 12px;
  background: color-mix(in srgb, var(--error) 14%, var(--surface));
  color: var(--error);
  font-size: 0.86rem;
}
.radar-stage {
  position: relative;
  flex: 1;
  min-height: 0;
  background: #050806;
}
canvas {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
}
canvas.dim {
  opacity: 0.35;
}
.overlay {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 24px;
  text-align: center;
  color: #e8efe9;
}
.overlay strong {
  font-size: 1.1rem;
}
.overlay span {
  color: #b5c2b8;
  max-width: 420px;
}
.stale {
  position: absolute;
  top: 10px;
  left: 50%;
  transform: translateX(-50%);
  padding: 4px 10px;
  border-radius: 999px;
  background: #000a;
  color: #f1d48a;
  font-size: 0.82rem;
}
</style>
