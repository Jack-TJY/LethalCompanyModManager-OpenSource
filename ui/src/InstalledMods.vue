<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
import ModSettingsForm from "./ModSettingsForm.vue";
import {
  checkModUpdates,
  listProfileMods,
  previewProfileChange,
  scanModSettings,
  type ChangeKind,
  type ChangePlan,
  type InstalledMod,
  type SettingAvailability,
} from "./api/prototype";
import { steamErrorMessage } from "./api/steam";

const props = defineProps<{
  profileId: string;
  profileName: string;
  busy: boolean;
  refreshKey: number;
  settingsKey: number;
}>();
const emit = defineEmits<{ apply: [plan: ChangePlan] }>();
const labels = {
  enable: "启用",
  disable: "停用",
  remove: "卸载",
  update: "更新",
};
const mods = ref<InstalledMod[]>([]);
const settings = ref<InstalledMod | null>(null);
const availability = ref<Record<string, SettingAvailability>>({});
const scanFailed = ref(false);
const plan = ref<ChangePlan | null>(null);
const updates = ref<{
  item: InstalledMod;
  versions: string[];
  stale: boolean;
} | null>(null);
const picked = ref("");
const loading = ref(false);
const failure = ref("");
let request = 0;
let scanRequest = 0;

function modKey(item: InstalledMod) {
  return item.localPath
    ? "local:" + item.localPath
    : "package:" + (item.namespace + "/" + item.name).toLowerCase();
}

async function detectSettings() {
  if (!mods.value.some((item) => !item.loader)) return;
  const id = ++scanRequest;
  scanFailed.value = false;
  try {
    const result = await scanModSettings(props.profileId);
    if (id === scanRequest) availability.value = result;
  } catch {
    if (id === scanRequest) scanFailed.value = true;
  }
}

function closeSettings() {
  const item = settings.value;
  settings.value = null;
  if (item && availability.value[modKey(item)] === "mayGenerate") {
    void detectSettings();
  }
}

async function load() {
  const id = ++request;
  scanRequest++;
  loading.value = true;
  mods.value = [];
  availability.value = {};
  scanFailed.value = false;
  plan.value = null;
  updates.value = null;
  failure.value = "";
  try {
    const result = await listProfileMods(props.profileId);
    if (id === request) {
      mods.value = result;
      void detectSettings();
    }
  } catch (error) {
    if (id === request) failure.value = steamErrorMessage(error);
  } finally {
    if (id === request) loading.value = false;
  }
}

watch(
  () => [props.profileId, props.refreshKey],
  () => void load(),
  { immediate: true },
);
watch(
  () => props.settingsKey,
  () => void detectSettings(),
);
onBeforeUnmount(() => {
  request++;
  scanRequest++;
});

async function check(item: InstalledMod) {
  const id = ++request;
  const profileId = props.profileId;
  loading.value = true;
  failure.value = "";
  plan.value = null;
  updates.value = null;
  try {
    const result = await checkModUpdates(profileId, item);
    if (id !== request) return;
    if (result.installedVersion !== item.version) {
      await load();
      if (
        id + 1 === request &&
        profileId === props.profileId &&
        !failure.value
      ) {
        failure.value = steamErrorMessage({ code: "INSTALL_PLAN_CHANGED" });
      }
      return;
    }
    updates.value = { item, versions: result.versions, stale: result.stale };
    picked.value = result.versions[0] ?? "";
  } catch (error) {
    if (id === request) failure.value = steamErrorMessage(error);
  } finally {
    if (id === request) loading.value = false;
  }
}

async function preview(
  item: InstalledMod,
  kind: ChangeKind,
  version: string | null = null,
) {
  const id = ++request;
  loading.value = true;
  failure.value = "";
  plan.value = null;
  if (kind !== "update") updates.value = null;
  try {
    const result = await previewProfileChange(
      props.profileId,
      item,
      kind,
      version,
    );
    if (id === request) plan.value = result;
  } catch (error) {
    if (id === request) failure.value = steamErrorMessage(error);
  } finally {
    if (id === request) loading.value = false;
  }
}
</script>

<template>
  <section class="installed-mods" aria-labelledby="installed-mods-title">
    <h3 id="installed-mods-title">已安装模组</h3>
    <p v-if="loading" class="muted" role="status">正在读取…</p>
    <p v-if="failure" class="error" role="status">{{ failure }}</p>
    <p v-if="scanFailed" class="muted" role="status">
      模组设置检测失败。
      <button type="button" :disabled="busy" @click="detectSettings">
        重试检测
      </button>
    </p>
    <p v-if="!loading && !failure && !mods.length" class="muted">
      当前配置没有已安装模组。
    </p>
    <ul v-if="mods.length" class="mods">
      <li v-for="item in mods" :key="modKey(item)">
        <div>
          <strong>{{ item.name }} {{ item.version || "版本未知" }}</strong>
          <div class="muted">
            {{ item.namespace }} ·
            {{
              item.loader
                ? "加载器"
                : item.local
                  ? "手装导入"
                  : item.direct
                    ? "直接安装"
                    : "依赖"
            }}
            ·
            {{ item.enabled ? "已启用" : "已停用" }}
          </div>
          <small
            v-if="availability[modKey(item)] === 'mayGenerate'"
            class="muted"
          >
            设置可能在首次运行模组版后生成
          </small>
        </div>
        <div v-if="!item.loader" class="mod-actions">
          <button
            v-if="!item.local"
            type="button"
            :disabled="busy || loading"
            @click="preview(item, item.enabled ? 'disable' : 'enable')"
          >
            {{ item.enabled ? "停用" : "启用" }}
          </button>
          <button
            v-if="!item.local"
            type="button"
            :disabled="busy || loading"
            @click="preview(item, 'remove')"
          >
            卸载
          </button>
          <div
            v-if="availability[modKey(item)] || !item.local || item.version"
            class="mod-actions-tail"
          >
            <button
              v-if="availability[modKey(item)]"
              type="button"
              :disabled="busy || loading"
              @click="settings = item"
            >
              模组设置
            </button>
            <button
              type="button"
              :class="{ 'reserved-update': item.local && !item.version }"
              :disabled="busy || loading || (item.local && !item.version)"
              @click="check(item)"
            >
              检查更新
            </button>
          </div>
        </div>
        <div
          v-if="
            updates && item.local && updates.item.localPath === item.localPath
          "
          class="local-update-result"
        >
          <p class="muted" role="status">
            <template v-if="updates.versions.length">
              最新可用版本 {{ updates.versions[0] }}
            </template>
            <template v-else>
              {{ updates.stale ? "缓存中没有更新版本" : "暂无可用更新。" }}
            </template>
            <template v-if="updates.stale">（离线缓存）</template>
          </p>
          <details v-if="updates.versions.length > 1">
            <summary>查看所有可用更新版本</summary>
            <ol>
              <li v-for="version in updates.versions" :key="version">
                {{ version }}
              </li>
            </ol>
          </details>
        </div>
      </li>
    </ul>
    <ModSettingsForm
      v-if="settings"
      :item="settings"
      :profile-id="profileId"
      :profile-name="profileName"
      :busy="busy"
      @dismiss="closeSettings"
    />
    <form
      v-if="updates && !updates.item.local && updates.versions.length"
      class="mod-actions"
      @submit.prevent="preview(updates.item, 'update', picked)"
    >
      <label for="profile-update-version"
        >{{ updates.item.name }} 更新版本</label
      >
      <select
        id="profile-update-version"
        v-model="picked"
        :disabled="busy || loading"
        @change="plan = null"
      >
        <option v-for="version in updates.versions" :key="version">
          {{ version }}
        </option>
      </select>
      <button type="submit" :disabled="busy || loading">查看更新计划</button>
    </form>
    <p v-else-if="updates && !updates.item.local" class="muted" role="status">
      {{ updates.item.name }}
      {{ updates.stale ? "的缓存中没有更新版本。" : "暂无可用更新。" }}
    </p>
    <p v-if="updates?.stale && !updates.item.local" class="muted" role="status">
      联网检查失败，显示上次查到的版本。
    </p>
    <section v-if="plan" class="change-plan" aria-label="模组变更预览">
      <strong>
        {{ labels[plan.kind] }} {{ plan.target.name }} {{ plan.target.version
        }}{{ plan.nextVersion ? " → " + plan.nextVersion : "" }}
      </strong>
      <p v-if="plan.affected.length" class="muted">
        {{ plan.kind === "enable" ? "所需依赖" : "受影响的模组" }} ·
        {{ plan.affected.join("、") }}
      </p>
      <p v-if="plan.blockers.length" class="error" role="status">
        {{
          plan.kind === "enable"
            ? "请先安装或启用所需依赖。"
            : "这些模组依赖当前版本，暂时无法应用。"
        }}
        {{ plan.blockers.join("、") }}
      </p>
      <ul
        v-if="plan.install"
        class="planned-packages"
        aria-label="更新后的依赖"
      >
        <li
          v-for="item in plan.install.packages"
          :key="item.namespace + '/' + item.name"
        >
          {{ item.namespace }}/{{ item.name }} {{ item.version }}
          <span v-if="item.installed">（复用）</span>
        </li>
      </ul>
      <div class="mod-actions">
        <button
          type="button"
          :disabled="busy || loading || plan.blockers.length > 0"
          @click="emit('apply', plan)"
        >
          确认{{ labels[plan.kind] }}
        </button>
        <button type="button" :disabled="busy" @click="plan = null">
          取消预览
        </button>
      </div>
    </section>
  </section>
</template>

<style scoped>
.installed-mods {
  margin: 1rem 0;
}
.mods {
  display: grid;
  gap: 0.45rem;
  padding: 0;
  list-style: none;
}
.mods > li,
.mod-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 0.5rem;
}
.mods > li {
  justify-content: space-between;
  padding: 0.5rem 0.65rem;
  border: 1px solid var(--border);
  border-radius: 0.5rem;
  overflow-wrap: anywhere;
}
.mods > li > div:first-child {
  min-width: 0;
}
.mods > li > .mod-actions {
  margin-inline-start: auto;
  justify-content: flex-end;
}
.mod-actions-tail {
  display: flex;
  gap: 0.5rem;
}
.reserved-update {
  visibility: hidden;
}
.local-update-result {
  flex-basis: 100%;
}
.local-update-result p {
  margin: 0;
}
.change-plan {
  margin-top: 0.65rem;
  padding: 0.65rem;
  border: 1px solid var(--border);
  border-radius: 0.5rem;
  overflow-wrap: anywhere;
}
.planned-packages {
  padding-left: 1.2rem;
}
select {
  max-width: 100%;
  padding: 0.35rem;
  border: 1px solid var(--border);
  border-radius: 0.375rem;
  color: inherit;
  background: var(--surface);
  font: inherit;
}
</style>
