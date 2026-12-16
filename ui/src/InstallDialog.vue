<script setup lang="ts">
import { ref, watch } from "vue";
import AppDialog from "./AppDialog.vue";
import type { PackageRef } from "./api/catalog";
import { previewInstall, type InstallPlan } from "./api/prototype";
import { steamErrorMessage } from "./api/steam";
import type { Workspace } from "./workspace";

const props = defineProps<{
  workspace: Workspace;
  packageRef: PackageRef;
  preferred?: string;
  libraryId?: string;
}>();
const emit = defineEmits<{ dismiss: []; confirm: [plan: InstallPlan] }>();
const { profiles, selected, busy, create } = props.workspace;
const target = ref(
  props.preferred && profiles.value.some((item) => item.id === props.preferred)
    ? props.preferred
    : selected.value,
);
const plan = ref<InstallPlan | null>(null);
const loading = ref(false);
const error = ref("");
const name = ref("");
let request = 0;

async function loadPlan() {
  const id = ++request;
  const profileId = target.value;
  plan.value = null;
  error.value = "";
  loading.value = !!profileId;
  if (!profileId) return;
  try {
    const result = await previewInstall(
      profileId,
      props.packageRef,
      props.libraryId,
    );
    if (id === request) plan.value = result;
  } catch (failure) {
    if (id !== request) return;
    const { namespace, name, version } = props.packageRef;
    if (
      version &&
      failure &&
      typeof failure === "object" &&
      "code" in failure &&
      failure.code === "DEPENDENCY_CONFLICT" &&
      !("requiredBy" in failure) &&
      "package" in failure &&
      typeof failure.package === "string" &&
      failure.package.toLowerCase() ===
        [namespace, name, version].join("-").toLowerCase() &&
      "selectedVersion" in failure &&
      typeof failure.selectedVersion === "string"
    ) {
      error.value = `当前配置已安装 ${name} ${failure.selectedVersion}，不能同时安装 ${version}。升级请在「模组管理」中检查更新，保留两个版本请使用不同配置。`;
    } else error.value = steamErrorMessage(failure);
  } finally {
    if (id === request) loading.value = false;
  }
}

async function createTarget() {
  if (!name.value.trim() || busy.value) return;
  error.value = "";
  try {
    const created = await create(name.value.trim());
    target.value = created.id;
  } catch (failure) {
    error.value = steamErrorMessage(failure);
  }
}

watch(target, () => void loadPlan(), { immediate: true });
</script>

<template>
  <AppDialog title="安装预览" @dismiss="emit('dismiss')">
    <p class="install-title">
      <strong>{{ packageRef.name }}</strong>
      <span class="muted"
        >{{ packageRef.namespace }} · {{ packageRef.version ?? "最新版" }}</span
      >
    </p>
    <p v-if="libraryId" class="muted">
      优先复用共享库中已校验的下载包，缺失或损坏时会尝试重新下载。
    </p>
    <label v-if="profiles.length" class="dialog-field">
      <span>目标配置</span>
      <select v-model="target" :disabled="busy || loading">
        <option
          v-for="profile in profiles"
          :key="profile.id"
          :value="profile.id"
        >
          {{ profile.name }}
        </option>
      </select>
    </label>
    <form v-else class="dialog-field" @submit.prevent="createTarget">
      <label for="install-profile-name">新建目标配置</label>
      <div class="inline-actions">
        <input
          id="install-profile-name"
          v-model="name"
          placeholder="配置名称"
          maxlength="48"
          :disabled="busy"
          required
        />
        <button type="submit" :disabled="busy || !name.trim()">创建</button>
      </div>
    </form>
    <p v-if="loading" role="status" class="muted">正在解析模组和依赖…</p>
    <p v-if="error" role="status" class="error">{{ error }}</p>
    <template v-if="plan">
      <ul class="install-packages" aria-label="待安装模组与依赖">
        <li
          v-for="item in plan.packages"
          :key="item.namespace + '/' + item.name"
        >
          <div>
            <strong>{{ item.name }}</strong>
            <span class="muted">{{ item.version }}</span>
          </div>
          <span class="muted">
            {{
              item.installed
                ? item.enabled === false
                  ? "已停用"
                  : "已安装"
                : "待安装"
            }}
            <template v-if="item.requiredBy?.length">
              · {{ item.requiredBy.join("、") }} 需要</template
            >
          </span>
        </li>
      </ul>
      <p v-if="plan.downloadBytes" class="muted">
        待安装包约
        {{ (plan.downloadBytes / 1024 / 1024).toFixed(2) }}
        MiB，已有缓存会优先复用。
      </p>
      <p v-if="plan.loaderSubstitutions?.length" class="muted">
        {{ plan.loaderSubstitutions.join("、") }} 声明的 BepInExPack 5.4.2100
        由当前支持的 5.4.2305 提供。
      </p>
      <p v-if="plan.installed" role="status">所选版本已在目标配置中。</p>
    </template>
    <div class="dialog-actions">
      <button type="button" @click="emit('dismiss')">关闭</button>
      <button
        v-if="error && target"
        type="button"
        :disabled="busy || loading"
        @click="loadPlan"
      >
        重新解析
      </button>
      <button
        v-if="plan && !plan.installed"
        type="button"
        class="primary"
        :disabled="busy || loading || plan.profileId !== target"
        @click="emit('confirm', plan)"
      >
        确认安装
      </button>
    </div>
  </AppDialog>
</template>

<style scoped>
.install-title {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 7px 10px;
  margin: 0;
  overflow-wrap: anywhere;
}
.install-packages {
  list-style: none;
  margin: 14px 0;
  padding: 0;
  max-height: 32vh;
  overflow: auto;
}
.install-packages li {
  padding: 8px 0;
  border-bottom: 1px solid var(--border);
  overflow-wrap: anywhere;
}
.install-packages .muted {
  font-size: 0.83rem;
}
</style>
