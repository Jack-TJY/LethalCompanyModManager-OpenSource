<script setup lang="ts">
import { getVersion } from "@tauri-apps/api/app";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  computed,
  defineAsyncComponent,
  nextTick,
  onMounted,
  onUnmounted,
  ref,
  shallowRef,
  watch,
} from "vue";
import AppChrome from "./AppChrome.vue";
import AppDialog, { openDialogs } from "./AppDialog.vue";
import InstallDialog from "./InstallDialog.vue";
import LocalImportDialog from "./LocalImportDialog.vue";
import ProfilePanel from "./ProfilePanel.vue";
import ProtocolSettings from "./ProtocolSettings.vue";
import ShareDialog from "./ShareDialog.vue";
import SharedLibraryPanel from "./SharedLibraryPanel.vue";
import UiIcon from "./UiIcon.vue";
import { catalogErrorMessage, type PackageRef } from "./api/catalog";
import {
  installNavigatorBridge,
  openNavigatorRadar,
  readNavigatorBridge,
} from "./api/navigator";
import { takeProtocolRequest } from "./api/protocol";
import {
  applyInstall,
  applyShare,
  countLegacyProfiles,
  importLocalMods,
  launchModded,
  migrateLegacyProfiles,
  scanLocalMods,
  stages,
  type InstallPlan,
} from "./api/prototype";
import {
  chooseGameDirectory,
  detectSteamGame,
  launchVanilla,
  steamErrorMessage,
  type SteamGame,
} from "./api/steam";
import { useWorkspace } from "./workspace";
import "./app.css";

const workspace = useWorkspace();
const {
  selected,
  profile,
  profiles,
  ready,
  busy,
  job,
  notice,
  report,
  reportError,
  run,
  cancel,
} = workspace;
const CatalogPanel = defineAsyncComponent(() => import("./CatalogPanel.vue"));
const active = ref<"manage" | "catalog" | "library">("manage");
const visitedCatalog = ref(false);
const content = ref<HTMLElement | null>(null);
const settings = ref(false);
const legacyCount = ref<number | null>(null);
const legacyError = ref("");
const version = ref("");
const game = ref<SteamGame | null>(null);
const operation = ref<"detect" | "directory" | "vanilla" | null>("detect");
const gameError = ref("");
const localImportOpen = ref(false);
const shareMode = ref<"export" | "import" | null>(null);
const shareDrop = ref<string>();
let shareDropUnlisten: UnlistenFn | undefined;
let protocolUnlisten: UnlistenFn | undefined;
let disposed = false;
const localScan = shallowRef<Awaited<ReturnType<typeof scanLocalMods>>>();
const localScanError = ref("");
let localScanSequence = 0;
const install = shallowRef<{
  packageRef: PackageRef;
  preferred?: string;
  libraryId?: string;
} | null>(null);
const pendingProtocol = shallowRef<PackageRef | null>(null);

const gameReady = computed(
  () => !!game.value && game.value.vanillaStatus !== "unsupportedLoader",
);
const launchBusy = computed(() => operation.value !== null);
watch(
  () => game.value?.directory,
  (directory) => void scanManualInstallation(directory),
);

async function scanManualInstallation(directory = game.value?.directory) {
  const request = ++localScanSequence;
  localScan.value = undefined;
  localScanError.value = "";
  if (!directory) return;
  try {
    const result = await scanLocalMods(directory);
    if (request === localScanSequence) localScan.value = result;
  } catch (error) {
    if (request === localScanSequence)
      localScanError.value = steamErrorMessage(error);
  }
}

function openLocalImport() {
  localImportOpen.value = true;
}

function openShareDialog(mode: "export" | "import") {
  shareDrop.value = undefined;
  shareMode.value = mode;
}

function importSharedProfile(
  revision: string,
  name: string,
  includeLocal: boolean,
) {
  if (busy.value || launchBusy.value) return;
  const destination = crypto.randomUUID();
  shareMode.value = null;
  void run(
    "shareImport",
    "导入配置清单",
    () => applyShare(revision, destination, name, includeLocal),
    {
      destination,
      retry: () => openShareDialog("import"),
    },
  );
}

function applyLocalImport(items: string[], name: string) {
  const plan = localScan.value;
  if (!plan || busy.value || launchBusy.value) return;
  const destination = crypto.randomUUID();
  localImportOpen.value = false;
  void run(
    "localImport",
    "导入手装模组",
    () => importLocalMods(plan.revision, items, destination, name),
    {
      destination,
      retry: () => {
        localImportOpen.value = true;
        void scanManualInstallation();
      },
    },
  );
}
const gameStatus = computed(() => {
  if (job.value?.progress?.stage === "running") return "游戏正在运行";
  if (operation.value === "detect") return "正在检测 Steam";
  if (game.value?.vanillaStatus === "unsupportedLoader") return "需检查加载器";
  return gameReady.value ? "Steam 已就绪" : "未找到游戏";
});

async function navigate(panel: typeof active.value) {
  if (panel === active.value) return;
  if (panel === "catalog") visitedCatalog.value = true;
  active.value = panel;
  await nextTick();
  content.value?.focus({ preventScroll: true });
}

async function detect(directory: string | null = null) {
  operation.value = "detect";
  gameError.value = "";
  try {
    game.value = await detectSteamGame(directory);
  } catch (error) {
    if (directory === null) game.value = null;
    gameError.value = steamErrorMessage(error);
  } finally {
    operation.value = null;
  }
}

async function browseDirectory() {
  if (operation.value || job.value) return;
  operation.value = "directory";
  try {
    const directory = await chooseGameDirectory(game.value?.directory);
    if (directory) await detect(directory);
  } catch {
    gameError.value = "无法打开目录选择窗口，请重试。";
  } finally {
    operation.value = null;
  }
}

async function openSettings() {
  settings.value = true;
  legacyCount.value = null;
  legacyError.value = "";
  try {
    legacyCount.value = await countLegacyProfiles();
  } catch (error) {
    legacyError.value = steamErrorMessage(error);
  }
}

function migrateProfiles() {
  if (!legacyCount.value || busy.value || launchBusy.value) return;
  settings.value = false;
  void run("migrate", "迁移旧配置", migrateLegacyProfiles, {
    retry: () => void openSettings(),
  });
}

async function vanilla() {
  const directory = game.value?.directory;
  if (!directory || !gameReady.value || launchBusy.value || job.value) return;
  operation.value = "vanilla";
  notice.value = null;
  try {
    await launchVanilla(directory);
    report("已向 Steam 发送原版启动请求。");
  } catch (error) {
    reportError(error, () => void vanilla());
  } finally {
    operation.value = null;
  }
}

function modded() {
  const directory = game.value?.directory;
  const id = selected.value;
  if (
    !directory ||
    !gameReady.value ||
    !profile.value?.installed ||
    launchBusy.value
  )
    return;
  void run("launch", "启动模组版", () => launchModded(directory, id));
}

const MISSING_BRIDGE =
  "缺少游戏内依赖：此配置未安装领航员桥接模组（LCMM.NavigatorBridge.dll），领航员雷达未打开。";
const bridgePrompt = ref<{ profileId: string; outdated: boolean } | null>(null);
const bridgeInstalling = ref(false);

async function showRadar(id: string) {
  await openNavigatorRadar(id);
  // Drop an earlier "missing companion mod" notice once the radar is open.
  if (notice.value?.error) notice.value = null;
}

// The radar needs its companion mod inside the profile; check it before opening the window.
async function openRadar() {
  const id = selected.value;
  if (!id || bridgePrompt.value) return;
  try {
    const status = await readNavigatorBridge(id);
    switch (status) {
      case "installed":
        await showRadar(id);
        break;
      case "missing":
      case "outdated":
        bridgePrompt.value = { profileId: id, outdated: status === "outdated" };
        break;
      case "profile_incomplete":
        report(
          "此配置还没有安装 BepInEx，无法添加领航员桥接模组。请先在此配置中安装任意模组。",
          true,
        );
        break;
      case "unavailable":
        report(MISSING_BRIDGE + " 当前管理器版本没有附带该模组。", true);
        break;
    }
  } catch (error) {
    reportError(error);
  }
}

async function acceptBridge() {
  const prompt = bridgePrompt.value;
  if (!prompt || bridgeInstalling.value) return;
  bridgeInstalling.value = true;
  try {
    await installNavigatorBridge(prompt.profileId);
    bridgePrompt.value = null;
    await showRadar(prompt.profileId);
  } catch (error) {
    bridgePrompt.value = null;
    reportError(error);
  } finally {
    bridgeInstalling.value = false;
  }
}

function declineBridge() {
  const prompt = bridgePrompt.value;
  if (!prompt || bridgeInstalling.value) return;
  bridgePrompt.value = null;
  if (!prompt.outdated) {
    report(MISSING_BRIDGE, true);
    return;
  }
  // An older bridge is still there; open the radar with it.
  showRadar(prompt.profileId).catch((error) => reportError(error));
}

function openInstall(
  packageRef: PackageRef,
  preferred?: string,
  libraryId?: string,
) {
  if (ready.value && !busy.value && !launchBusy.value)
    install.value = { packageRef, preferred, libraryId };
}

const protocolWake = ref(false);
const readingProtocol = ref(false);
function receiveProtocolRequest() {
  protocolWake.value = true;
}

watch(
  [
    protocolWake,
    readingProtocol,
    pendingProtocol,
    busy,
    launchBusy,
    install,
    openDialogs,
  ],
  async () => {
    if (
      disposed ||
      readingProtocol.value ||
      busy.value ||
      launchBusy.value ||
      install.value ||
      openDialogs.value
    )
      return;
    if (pendingProtocol.value) {
      openInstall(pendingProtocol.value);
      pendingProtocol.value = null;
      return;
    }
    if (!protocolWake.value) return;
    protocolWake.value = false;
    readingProtocol.value = true;
    try {
      const request = await takeProtocolRequest();
      if (request && !disposed) {
        pendingProtocol.value = request;
        protocolWake.value = true;
      }
    } catch (error) {
      if (!disposed) {
        report("无法打开网页模组链接。" + catalogErrorMessage(error), true);
        // A rejected link is consumed. Keep draining the remaining links.
        if (
          typeof error === "object" &&
          error &&
          "code" in error &&
          /^(CATALOG_|PROTOCOL_)/.test(String(error.code))
        )
          protocolWake.value = true;
      }
    } finally {
      readingProtocol.value = false;
    }
  },
  { flush: "post" },
);

function confirmInstall(plan: InstallPlan) {
  const current = install.value;
  if (!current || plan.installed || busy.value) return;
  const target = profiles.value.find(({ id }) => id === plan.profileId);
  if (!target) return;
  install.value = null;
  void run(
    "install",
    "安装 " + current.packageRef.name + " 到「" + target.name + "」",
    () => applyInstall(plan),
    {
      retry: () =>
        openInstall(current.packageRef, plan.profileId, current.libraryId),
    },
  );
}

onMounted(() => {
  void detect();
  void listen("thunderstore-link-pending", receiveProtocolRequest)
    .then((unlisten) => {
      if (disposed) unlisten();
      else {
        protocolUnlisten = unlisten;
        void receiveProtocolRequest();
      }
    })
    .catch(reportError);
  void listen<string>("share-file-dropped", ({ payload }) => {
    shareDrop.value = payload;
    shareMode.value = "import";
  })
    .then((unlisten) => {
      if (disposed) unlisten();
      else shareDropUnlisten = unlisten;
    })
    .catch(reportError);
  void getVersion()
    .then((value) => {
      version.value = value;
    })
    .catch(() => {});
});
onUnmounted(() => {
  disposed = true;
  shareDropUnlisten?.();
  protocolUnlisten?.();
});
</script>

<template>
  <div class="desktop-shell">
    <AppChrome />
    <div class="workspace">
      <aside class="sidebar">
        <nav aria-label="管理器页面">
          <button
            type="button"
            title="模组管理"
            aria-label="模组管理"
            :aria-current="active === 'manage' ? 'page' : undefined"
            @click="navigate('manage')"
          >
            <UiIcon name="grid" /><span>模组管理</span>
          </button>
          <button
            type="button"
            title="浏览模组"
            aria-label="浏览模组"
            :aria-current="active === 'catalog' ? 'page' : undefined"
            @click="navigate('catalog')"
          >
            <UiIcon name="browse" /><span>浏览模组</span>
          </button>
          <button
            type="button"
            title="共享模组库"
            aria-label="共享模组库"
            :aria-current="active === 'library' ? 'page' : undefined"
            @click="navigate('library')"
          >
            <UiIcon name="copy" /><span>共享模组库</span>
          </button>
        </nav>
        <button
          type="button"
          title="游戏设置"
          aria-label="游戏设置"
          @click="openSettings"
        >
          <UiIcon name="settings" /><span>游戏设置</span>
        </button>
      </aside>
      <main ref="content" class="workspace-content" tabindex="-1">
        <div v-show="active === 'manage'" class="page-scroll">
          <ProfilePanel
            :workspace="workspace"
            :status="gameStatus"
            :game-ready="gameReady"
            :launch-busy="launchBusy"
            :can-scan-local="!!game"
            :local-revision="localScan?.revision"
            :local-mods-found="
              !!localScan?.items.some(
                (item) => !item.path.startsWith('BepInEx/config/'),
              )
            "
            @local-import="openLocalImport"
            @import-profile="openShareDialog('import')"
            @export-profile="openShareDialog('export')"
            @vanilla="vanilla"
            @modded="modded"
            @radar="openRadar"
            @browse="navigate('catalog')"
          />
        </div>
        <div
          v-if="visitedCatalog"
          v-show="active === 'catalog'"
          class="page-scroll catalog-viewport"
        >
          <CatalogPanel
            :can-install="ready && !busy && !launchBusy"
            @install="openInstall"
          />
        </div>
        <div v-if="active === 'library'" class="page-scroll">
          <SharedLibraryPanel
            :busy="busy || launchBusy"
            @install="(request, id) => openInstall(request, undefined, id)"
          />
        </div>
      </main>
    </div>

    <footer v-if="job || notice" class="taskbar" aria-label="操作状态">
      <template v-if="job">
        <div class="taskbar-text">
          <strong>{{ job.title }}</strong>
          <span class="muted" role="status">{{
            job.progress ? stages[job.progress.stage] : "正在准备…"
          }}</span>
        </div>
        <progress
          v-if="job.progress?.stage === 'downloading'"
          :max="job.progress.bytesTotal || undefined"
          :value="job.progress.bytesTotal ? job.progress.bytesDone : undefined"
          aria-label="下载进度"
        ></progress>
        <button v-if="job.progress?.cancellable" type="button" @click="cancel">
          取消任务
        </button>
      </template>
      <template v-else-if="notice">
        <p role="status" :class="{ error: notice.error }">
          {{ notice.message }}
        </p>
        <button v-if="notice.retry" type="button" @click="notice.retry()">
          重试
        </button>
        <button
          type="button"
          class="icon-button"
          aria-label="关闭操作提示"
          @click="notice = null"
        >
          <UiIcon name="close" />
        </button>
      </template>
    </footer>
  </div>

  <AppDialog
    v-if="bridgePrompt"
    :title="
      bridgePrompt.outdated ? '更新领航员桥接模组？' : '添加领航员桥接模组？'
    "
    @dismiss="declineBridge"
  >
    <p v-if="bridgePrompt.outdated">
      此配置中的领航员桥接模组与当前管理器不是同一版本。更新后，领航员雷达能正确连接游戏。
    </p>
    <p v-else>
      领航员雷达需要在游戏中运行配套模组
      LCMM.NavigatorBridge.dll，由它把飞船雷达画面发送给管理器。是否把它添加到当前配置？
    </p>
    <p class="muted">
      模组放在配置的 BepInEx/plugins/LCMM-NavigatorBridge
      文件夹中，下次用模组版启动时生效。游戏运行期间无法添加。
    </p>
    <div class="dialog-actions">
      <button type="button" :disabled="bridgeInstalling" @click="declineBridge">
        {{ bridgePrompt.outdated ? "暂不更新" : "不添加" }}
      </button>
      <button
        type="button"
        class="primary"
        :disabled="bridgeInstalling"
        @click="acceptBridge"
      >
        {{
          bridgeInstalling
            ? "正在添加…"
            : bridgePrompt.outdated
              ? "更新并打开雷达"
              : "添加并打开雷达"
        }}
      </button>
    </div>
  </AppDialog>
  <AppDialog v-if="settings" title="游戏设置" @dismiss="settings = false">
    <dl class="game-details">
      <dt>Steam 状态</dt>
      <dd>{{ gameStatus }}</dd>
      <template v-if="game">
        <dt>游戏目录</dt>
        <dd>{{ game.directory }}</dd>
        <dt>游戏构建</dt>
        <dd>{{ game.buildId ?? "未知" }}</dd>
      </template>
      <template v-if="version">
        <dt>管理器版本</dt>
        <dd>{{ version }}</dd>
      </template>
    </dl>
    <p v-if="gameError" class="error" role="status">{{ gameError }}</p>
    <p v-if="game?.vanillaStatus === 'unsupportedLoader'" class="error">
      检测到无法识别的加载器，处理后请重新检测。
    </p>
    <div class="dialog-actions">
      <button type="button" :disabled="launchBusy || !!job" @click="detect()">
        重新检测
      </button>
      <button
        type="button"
        class="primary"
        :disabled="launchBusy || !!job"
        @click="browseDirectory"
      >
        选择游戏目录
      </button>
    </div>
    <ProtocolSettings class="migration-section" />
    <section
      v-if="legacyCount || legacyError"
      class="migration-section"
      aria-labelledby="migration-title"
    >
      <h3 id="migration-title">旧版配置迁移</h3>
      <p v-if="legacyError" class="error" role="status">{{ legacyError }}</p>
      <template v-else>
        <p>
          可将 {{ legacyCount }} 个旧配置连同模组和设置复制到当前的 data
          文件夹。旧配置会保留。
        </p>
        <button
          type="button"
          :disabled="busy || launchBusy"
          @click="migrateProfiles"
        >
          迁移旧配置
        </button>
      </template>
    </section>
  </AppDialog>
  <InstallDialog
    v-if="install"
    :workspace="workspace"
    :package-ref="install.packageRef"
    :preferred="install.preferred"
    :library-id="install.libraryId"
    @confirm="confirmInstall"
    @dismiss="install = null"
  />
  <LocalImportDialog
    v-if="localImportOpen"
    :plan="localScan"
    :error="localScanError"
    :busy="busy || launchBusy"
    @rescan="scanManualInstallation()"
    @confirm="applyLocalImport"
    @dismiss="localImportOpen = false"
  />
  <ShareDialog
    v-if="shareMode"
    :key="shareDrop ?? shareMode"
    :mode="shareMode"
    :dropped="shareDrop"
    :directory="game?.directory"
    :profile="profile"
    :busy="busy || launchBusy"
    @dismiss="shareMode = null"
    @import="importSharedProfile"
  />
</template>
