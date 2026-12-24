<script setup lang="ts">
import { computed, ref, watch } from "vue";
import AppDialog from "./AppDialog.vue";
import type { LocalImportPlan } from "./api/prototype";

const props = defineProps<{
  plan?: LocalImportPlan;
  error: string;
  busy: boolean;
}>();
const emit = defineEmits<{
  dismiss: [];
  rescan: [];
  confirm: [items: string[], name: string];
}>();
const name = ref("手装模组");
const selection = ref<string[]>([]);
const isMod = (path: string) =>
  path.startsWith("BepInEx/plugins/") || path.startsWith("BepInEx/patchers/");
const hasMods = (items: string[]) => items.some(isMod);
const companionLabel = (path: string) => {
  if (path.startsWith("BepInEx/core/"))
    return "模组依赖库 · 取消勾选可能导致模组失效";
  if (path.startsWith("BepInEx/Custom Songs/")) return "自定义歌曲";
  return "";
};
const items = computed(() =>
  [...(props.plan?.items ?? [])].sort(
    (a, b) => Number(isMod(b.path)) - Number(isMod(a.path)),
  ),
);
const defaultSelection = () =>
  items.value.filter((item) => !item.duplicateBinary).map((item) => item.path);
watch(
  items,
  () => {
    selection.value = defaultSelection();
  },
  { immediate: true },
);
</script>

<template>
  <AppDialog title="导入手装模组" @dismiss="emit('dismiss')">
    <p v-if="error" class="error" role="status">{{ error }}</p>
    <p v-else-if="!plan" role="status">正在扫描 Steam 游戏目录…</p>
    <template v-else>
      <p v-if="plan.unsupportedLoader" class="error">
        检测到不兼容的启动加载器。请先检查游戏目录中的 Doorstop 或其他加载器。
      </p>
      <p v-else-if="!hasMods(items.map((item) => item.path))">
        未找到可导入的手装模组。
      </p>
      <p v-else>
        选中的文件会复制到新配置。首次导入可能下载经过校验的 BepInEx。
      </p>
      <details v-if="plan.issues.length">
        <summary>已跳过 {{ plan.issues.length }} 个无法安全读取的项目</summary>
        <ul>
          <li v-for="path in plan.issues" :key="path">{{ path }}</li>
        </ul>
      </details>
      <details v-if="plan.leftOut.length" open>
        <summary>
          {{ plan.leftOut.length }} 项不会导入，仍保留在游戏目录
        </summary>
        <ul>
          <li v-for="path in plan.leftOut" :key="path">{{ path }}</li>
        </ul>
      </details>
      <div v-if="items.length" class="selection-actions">
        <span class="muted">已选 {{ selection.length }} 项</span>
        <button type="button" @click="selection = defaultSelection()">
          选择无重复项
        </button>
        <button type="button" @click="selection = []">清空选择</button>
      </div>
      <ul v-if="items.length" class="import-items" aria-label="可导入项目">
        <li v-for="item in items" :key="item.path">
          <label
            ><input v-model="selection" type="checkbox" :value="item.path" />
            {{ item.name }}
          </label>
          <div class="muted">
            {{ item.path }} · {{ item.files.length }} 个文件
          </div>
          <div v-if="item.verified" class="muted">
            已核实 {{ item.verified.namespace }}/{{ item.verified.name }}
            {{ item.verified.version }}
          </div>
          <div v-else-if="item.declared" class="muted">
            本地模组 · 声明版本 {{ item.declared.versionNumber }} 待核实
          </div>
          <div v-else-if="isMod(item.path)" class="muted">
            本地模组 · 版本未知
          </div>
          <div v-else-if="companionLabel(item.path)" class="muted">
            {{ companionLabel(item.path) }}
          </div>
          <div v-if="item.unresolvedDependencies.length" class="error">
            未确认所需前置 {{ item.unresolvedDependencies.join("、") }}
          </div>
          <div v-if="item.duplicateBinary" class="error">
            与其他项目包含相同的 DLL。请只勾选其中一个。
          </div>
        </li>
      </ul>
    </template>
    <form
      class="dialog-actions"
      @submit.prevent="emit('confirm', selection, name.trim())"
    >
      <button type="button" :disabled="!plan && !error" @click="emit('rescan')">
        重新扫描
      </button>
      <input
        v-if="plan && hasMods(items.map((item) => item.path))"
        v-model="name"
        aria-label="新配置名称"
        maxlength="48"
        required
      />
      <button
        class="primary"
        type="submit"
        :disabled="
          busy ||
          !plan ||
          plan.unsupportedLoader ||
          !hasMods(selection) ||
          !name.trim()
        "
      >
        创建配置
      </button>
    </form>
  </AppDialog>
</template>

<style scoped>
.selection-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}
.import-items {
  list-style: none;
  margin: 0.75rem 0;
  max-height: min(46vh, 420px);
  overflow: auto;
  padding: 0 0.5rem 0 0;
}
.import-items li {
  border-bottom: 1px solid var(--border);
  overflow-wrap: anywhere;
  padding: 0.55rem 0;
}
.import-items label {
  display: flex;
  gap: 8px;
  align-items: center;
}
.import-items input {
  min-height: 0;
  margin: 0;
}
</style>
