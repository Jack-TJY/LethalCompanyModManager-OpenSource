<script setup lang="ts">
import { computed, onMounted, ref, shallowRef } from "vue";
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
  profile?: Profile;
  busy: boolean;
  dropped?: string;
}>();
const emit = defineEmits<{
  dismiss: [];
  import: [revision: string, name: string];
}>();
const mode = ref<"export" | "import">(
  props.profile && !props.dropped ? "export" : "import",
);
const exportPlan = shallowRef<Awaited<ReturnType<typeof previewShareExport>>>();
const importPlan = shallowRef<ShareImportPlan>();
const selected = ref<string[]>([]);
const name = ref("共享配置");
const working = ref(false);
const error = ref("");
const saved = ref(false);
const manifest = computed(() =>
  mode.value === "import"
    ? importPlan.value?.manifest
    : exportPlan.value?.manifest,
);
const preview = computed(() =>
  mode.value === "import" ? importPlan.value : exportPlan.value,
);

async function selectMode(value: "export" | "import") {
  mode.value = value;
  error.value = "";
  saved.value = false;
  if (value === "export" && props.profile && !exportPlan.value) {
    const id = props.profile.id;
    await perform(async () => {
      exportPlan.value = await previewShareExport(id);
    });
  }
}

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
    saved.value = await saveShare(id, selected.value);
  });
}

function importFile(dropped?: string) {
  if (working.value || (props.busy && !dropped)) return;
  importPlan.value = undefined;
  void perform(async () => {
    importPlan.value = (await openShare(dropped)) ?? undefined;
  });
}

function confirmImport() {
  if (!importPlan.value || props.busy || working.value || !name.value.trim())
    return;
  emit("import", importPlan.value.revision, name.value.trim());
}

onMounted(() => {
  if (props.dropped) importFile(props.dropped);
  else void selectMode(mode.value);
});
</script>

<template>
  <AppDialog title="共享配置" @dismiss="!working && emit('dismiss')">
    <div class="dialog-actions">
      <button
        type="button"
        :aria-pressed="mode === 'export'"
        :disabled="working || !profile"
        @click="selectMode('export')"
      >
        导出分享文件
      </button>
      <button
        type="button"
        :aria-pressed="mode === 'import'"
        :disabled="working"
        @click="selectMode('import')"
      >
        导入分享文件
      </button>
    </div>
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
      <details v-if="exportPlan.settings.length">
        <summary>选择要共享的设置（已选 {{ selected.length }} 项）</summary>
        <p class="muted">请检查文件内容。某些设置可能含个人信息。</p>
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
button[aria-pressed="true"] {
  border-color: var(--primary);
}
</style>
