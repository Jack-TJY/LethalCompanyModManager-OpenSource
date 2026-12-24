<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, watch } from "vue";
import AppDialog from "./AppDialog.vue";
import {
  openShare,
  previewShareExport,
  saveShare,
  type Profile,
  type ShareImportPlan,
} from "./api/prototype";
import { steamErrorMessage } from "./api/steam";

const props = defineProps<{
  mode: "import" | "export";
  profile?: Profile;
  busy: boolean;
  dropped?: string;
  directory?: string;
}>();
const emit = defineEmits<{
  dismiss: [];
  import: [revision: string, name: string, includeLocal: boolean];
}>();
const exportPlan = shallowRef<Awaited<ReturnType<typeof previewShareExport>>>();
const importPlan = shallowRef<ShareImportPlan>();
const includeLocal = ref(false);
const selected = ref<string[]>([]);
const selectedSongs = ref<string[]>([]);
let autoBoomboxSetting = false;
const musicFolder = "BepInEx/Custom Songs/Boombox Music/";
const name = ref("共享配置");
const working = ref(false);
const error = ref("");
const saved = ref(false);
const manifest = computed(() =>
  props.mode === "import"
    ? importPlan.value?.manifest
    : exportPlan.value?.manifest,
);
const preview = computed(() =>
  props.mode === "import" ? importPlan.value : exportPlan.value,
);
const includedPaths = computed(() => {
  const settings = importPlan.value
    ? (importPlan.value.manifest.settings ?? []).map((item) => item.name)
    : selected.value;
  return [
    ...(preview.value?.extras ?? []),
    ...(includeLocal.value ? (importPlan.value?.localFiles ?? []) : []),
    ...settings.map((name) => "BepInEx/config/" + name),
  ].map((path) => path.toLowerCase());
});
const songCount = computed(
  () =>
    includedPaths.value.filter((path) =>
      path.startsWith(musicFolder.toLowerCase()),
    ).length,
);
const hasTranslation = computed(
  () =>
    includedPaths.value.some((path) => path.endsWith("/xunity.common.dll")) &&
    includedPaths.value.some((path) =>
      path.startsWith("bepinex/config/translations/"),
    ) &&
    includedPaths.value.includes("bepinex/config/gametranslator.cfg"),
);
watch(
  () => selectedSongs.value.length > 0,
  (enabled) => {
    const cfg = exportPlan.value?.settings.find(
      (item) => item.toLowerCase() === "boombox.cfg",
    );
    if (!cfg) return;
    if (enabled) {
      autoBoomboxSetting = !selected.value.includes(cfg);
      if (autoBoomboxSetting) selected.value.push(cfg);
    } else if (autoBoomboxSetting)
      selected.value = selected.value.filter((name) => name !== cfg);
  },
);

async function perform(action: () => Promise<void>) {
  working.value = true;
  error.value = "";
  try {
    await action();
  } catch (failure) {
    error.value = steamErrorMessage(failure);
  } finally {
    working.value = false;
  }
}

function exportFile() {
  const id = props.profile?.id;
  if (!id || working.value || props.busy) return;
  saved.value = false;
  void perform(async () => {
    saved.value = await saveShare(id, selected.value, selectedSongs.value);
  });
}

function importFile(dropped?: string) {
  if (working.value || (props.busy && !dropped)) return;
  importPlan.value = undefined;
  void perform(async () => {
    importPlan.value = (await openShare(dropped, props.directory)) ?? undefined;
    includeLocal.value = !!importPlan.value?.localFiles.length;
    name.value = importPlan.value?.suggestedName ?? "共享配置";
  });
}

function confirmImport() {
  if (!importPlan.value || props.busy || working.value || !name.value.trim())
    return;
  emit(
    "import",
    importPlan.value.revision,
    name.value.trim(),
    includeLocal.value,
  );
}

onMounted(() => {
  if (props.mode === "import") {
    importFile(props.dropped);
  } else if (props.profile) {
    const id = props.profile.id;
    void perform(async () => {
      exportPlan.value = await previewShareExport(id);
      selected.value = [...exportPlan.value.preselected];
    });
  }
});
</script>

<template>
  <AppDialog
    :title="mode === 'import' ? '导入配置' : '导出配置'"
    @dismiss="!working && emit('dismiss')"
  >
    <p v-if="working" role="status">
      {{ mode === "import" ? "正在打开清单并核对版本…" : "正在处理导出…" }}
    </p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="saved" role="status">配置分享文件已导出。</p>

    <template v-if="mode === 'import'">
      <p>将 .lcmm 文件拖入窗口，或选择分享文件。</p>
      <button type="button" :disabled="working || busy" @click="importFile()">
        选择文件
      </button>
    </template>
    <p v-else>
      导出「{{
        profile?.name
      }}」。本地模组文件随包分享，在线模组按锁定版本重新下载。可另外勾选要共享的设置。
    </p>

    <template v-if="manifest">
      <p class="muted">
        {{ manifest.loader ? "BepInExPack " + manifest.loader : "空配置" }} ·
        {{ manifest.packages.length }} 个在线模组
      </p>
      <ul
        v-if="manifest.packages.length"
        class="share-items"
        aria-label="精确版本"
      >
        <li
          v-for="item in manifest.packages"
          :key="item.namespace + '/' + item.name"
        >
          {{ item.namespace }}/{{ item.name }} {{ item.version }} ·
          {{ item.enabled ? "已启用" : "已停用" }}
        </li>
      </ul>
      <details v-if="preview?.bundled.length">
        <summary>{{ preview.bundled.length }} 个本地模组随包安装</summary>
        <ul class="share-items">
          <li v-for="(item, index) in preview.bundled" :key="index">
            {{ item }}
          </li>
        </ul>
      </details>
      <details v-if="preview?.extras.length">
        <summary>{{ preview.extras.length }} 个模组附加文件随包安装</summary>
        <ul class="share-items">
          <li v-for="path in preview.extras" :key="path">{{ path }}</li>
        </ul>
      </details>
      <p
        v-if="
          mode === 'export' && (preview?.extras.length || selectedSongs.length)
        "
        class="muted"
      >
        请让接收方使用新版管理器，以便读取附加文件和歌曲。
      </p>
      <p v-if="preview?.hasTranslator && !hasTranslation" class="error">
        汉化可能无法加载。请检查原配置中的 XUnity.Common.dll、翻译资源和
        GameTranslator.cfg，并确认分享时已勾选语言设置。
      </p>
      <template v-if="importPlan">
        <template v-if="importPlan.localFiles.length">
          <label>
            <input
              v-model="includeLocal"
              type="checkbox"
              :disabled="working || busy"
            />
            从本机游戏目录补齐 {{ importPlan.localFiles.length }} 个文件
          </label>
          <details>
            <summary>查看匹配的手装模组文件</summary>
            <p class="muted">仅复制到新配置，保留分享文件中的同名内容。</p>
            <ul class="share-items">
              <li v-for="path in importPlan.localFiles" :key="path">
                {{ path }}
              </li>
            </ul>
          </details>
        </template>
        <p v-if="songCount" class="muted">
          将{{
            importPlan.extras.some((path) => path.startsWith(musicFolder))
              ? "从分享文件导入"
              : "从本机复制"
          }}
          {{ songCount }} 首音响歌曲。
        </p>
        <p v-else-if="importPlan.hasBoombox" class="muted">
          分享文件不含自定义歌曲。可请分享者勾选歌曲后重新导出，或在新配置的
          BepInEx/Custom Songs/Boombox Music 目录添加歌曲。
        </p>
      </template>
      <details v-if="preview?.dependencyWarnings.length" open>
        <summary class="error">手装模组声明的依赖版本与原配置不一致</summary>
        <p>导入会保留原配置里的版本。游戏内兼容性需要验证。</p>
        <ul class="share-items">
          <li v-for="item in preview.dependencyWarnings" :key="item">
            {{ item }}
          </li>
        </ul>
      </details>
      <details v-if="manifest.manualMods?.length">
        <summary class="error">
          {{ manifest.manualMods.length }} 个本地条目需手动补齐
        </summary>
        <ul class="share-items">
          <li v-for="(item, index) in manifest.manualMods" :key="index">
            {{ item }}
          </li>
        </ul>
      </details>
    </template>

    <template v-if="mode === 'export' && exportPlan">
      <details v-if="exportPlan.songs.length" open>
        <summary>
          自定义音响歌曲（已选 {{ selectedSongs.length }} /
          {{ exportPlan.songs.length }} 首）
        </summary>
        <p class="muted">
          默认不附带歌曲。仅勾选有权分享的文件。选择歌曲时会预选已有的
          boombox.cfg，可在设置列表中取消。
        </p>
        <ul class="share-items">
          <li v-for="path in exportPlan.songs" :key="path">
            <label
              ><input
                type="checkbox"
                v-model="selectedSongs"
                :value="path"
                :disabled="working"
              />
              {{ path.slice(musicFolder.length) }}</label
            >
          </li>
        </ul>
      </details>
      <p v-else-if="exportPlan.hasBoombox" class="muted">
        当前配置没有可分享的自定义歌曲。请先检查 BepInEx/Custom Songs/Boombox
        Music 目录。
      </p>
      <details v-if="exportPlan.leftOut.length" open>
        <summary>{{ exportPlan.leftOut.length }} 项不会随包分享</summary>
        <ul class="share-items">
          <li v-for="path in exportPlan.leftOut" :key="path">{{ path }}</li>
        </ul>
      </details>
      <details v-if="exportPlan.settings.length">
        <summary>选择要共享的设置（已选 {{ selected.length }} 项）</summary>
        <p class="muted">请检查文件内容。某些设置可能含个人信息。</p>
        <p v-if="exportPlan.preselected.length" class="muted">
          已预选汉化所需的设置，取消后接收方可能看不到汉化。
        </p>
        <ul class="share-items">
          <li v-for="file in exportPlan.settings" :key="file">
            <label
              ><input
                v-model="selected"
                type="checkbox"
                :value="file"
                :disabled="working"
              />
              {{ file }}</label
            >
          </li>
        </ul>
      </details>
      <div class="dialog-actions">
        <button
          class="primary"
          type="button"
          :disabled="working || busy"
          @click="exportFile"
        >
          保存分享文件
        </button>
      </div>
    </template>
    <form
      v-else-if="mode === 'import' && importPlan"
      class="dialog-actions"
      @submit.prevent="confirmImport"
    >
      <p v-if="importPlan.manifest.settings?.length" class="muted">
        同时导入 {{ importPlan.manifest.settings.length }} 个设置文件。
      </p>
      <input v-model="name" required maxlength="48" aria-label="新配置名称" />
      <button
        class="primary"
        type="submit"
        :disabled="working || busy || !name.trim()"
      >
        安装到新配置
      </button>
    </form>
  </AppDialog>
</template>

<style scoped>
.share-items {
  max-height: 28vh;
  overflow: auto;
  overflow-wrap: anywhere;
}
.share-items input {
  min-height: 0;
}
</style>
