<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import AppDialog from "./AppDialog.vue";
import InstalledMods from "./InstalledMods.vue";
import ModConfigDialog from "./ModConfigDialog.vue";
import UiIcon from "./UiIcon.vue";
import {
  applyProfileChange,
  applyRepair,
  previewRepair,
  copyProfile,
  deleteProfile,
  readProfileLog,
  type ChangePlan,
  type ProfileLog,
} from "./api/prototype";
import type { Workspace } from "./workspace";

const props = defineProps<{
  workspace: Workspace;
  status: string;
  gameReady: boolean;
  launchBusy: boolean;
  canScanLocal: boolean;
  localModsFound: boolean;
  localRevision?: string;
}>();
const emit = defineEmits<{
  vanilla: [];
  modded: [];
  browse: [];
  localImport: [];
  importProfile: [];
  exportProfile: [];
  radar: [];
}>();
const {
  profiles,
  selected,
  profile,
  busy,
  ready,
  modsKey,
  settingsKey,
  create,
  rename,
  run,
  reportError,
  job,
} = props.workspace;
const mode = ref<"create" | "copy" | "rename" | null>(null);
const name = ref("");
const field = ref<HTMLInputElement | null>(null);
const log = ref<ProfileLog | null>(null);
const logOpen = ref(false);
const logLoading = ref(false);
const deleting = ref<{ id: string; name: string } | null>(null);
const editingSettings = ref<{ id: string; name: string } | null>(null);
const repair = ref<{ id: string; revision: string; files: string[] } | null>(
  null,
);

watch(
  [profile, () => props.localRevision, busy],
  async ([current, revision, pending], _, onCleanup) => {
    repair.value = null;
    if (!current?.installed || !revision || pending) return;
    let active = true;
    onCleanup(() => {
      active = false;
    });
    try {
      const files = await previewRepair(current.id, revision);
      if (active && files.length)
        repair.value = { id: current.id, revision, files };
    } catch (error) {
      if (active) reportError(error);
    }
  },
  { immediate: true },
);

function confirmRepair() {
  const plan = repair.value;
  if (!plan || plan.id !== selected.value || busy.value || props.launchBusy)
    return;
  void run("change", "补齐模组文件", () =>
    applyRepair(plan.id, plan.revision, plan.files),
  );
}

watch(selected, () => {
  log.value = null;
  logOpen.value = false;
  if (mode.value !== "create") mode.value = null;
});

async function openEditor(action: "create" | "copy" | "rename") {
  mode.value = action;
  const current = profile.value?.name ?? "";
  name.value =
    action === "copy"
      ? current.slice(0, 43) + " 副本"
      : action === "rename"
        ? current
        : "";
  await nextTick();
  field.value?.select();
}

async function saveProfile() {
  const displayName = name.value.trim();
  if (!displayName || !mode.value || busy.value) return;
  try {
    if (mode.value === "create") {
      await create(displayName);
    } else if (mode.value === "rename") {
      await rename(selected.value, displayName);
    } else {
      const source = selected.value;
      const destination = crypto.randomUUID();
      await run(
        "copy",
        "复制配置",
        () => copyProfile(source, destination, displayName),
        { destination },
      );
    }
    mode.value = null;
  } catch (error) {
    reportError(error);
  }
}

function confirmDelete() {
  const target = deleting.value;
  if (!target || busy.value || props.launchBusy || selected.value !== target.id)
    return;
  deleting.value = null;
  void run("delete", "删除配置「" + target.name + "」", () =>
    deleteProfile(target.id),
  );
}

function applyChange(plan: ChangePlan) {
  if (plan.profileId === selected.value && !plan.blockers.length) {
    void run("change", "模组变更", () => applyProfileChange(plan));
  }
}

async function refreshLog() {
  const id = selected.value;
  logOpen.value = true;
  logLoading.value = true;
  try {
    const value = await readProfileLog(id);
    if (selected.value === id) log.value = value;
  } catch (error) {
    reportError(error);
  } finally {
    logLoading.value = false;
  }
}
</script>

<template>
  <section class="page" aria-labelledby="manage-title">
    <header class="page-heading">
      <div class="heading-line">
        <h1 id="manage-title">模组管理</h1>
        <span class="status-pill"
          ><i :class="{ ready: gameReady }" aria-hidden="true"></i
          >{{ status }}</span
        >
      </div>
    </header>

    <section class="launch-card" aria-labelledby="launch-title">
      <div class="game-emblem"><UiIcon name="game" /></div>
      <div class="launch-title">
        <h2 id="launch-title">致命公司</h2>
        <p class="muted">
          {{ profile ? "当前配置 · " + profile.name : "尚未选择模组配置" }}
        </p>
      </div>
      <div class="launch-actions">
        <button
          type="button"
          class="primary"
          :disabled="!gameReady || !profile?.installed || busy || launchBusy"
          @click="emit('modded')"
        >
          <UiIcon name="play" /> 启动模组版
        </button>
        <button
          type="button"
          :disabled="!gameReady || !!job || launchBusy"
          @click="emit('vanilla')"
        >
          启动原版
        </button>
        <button
          type="button"
          :disabled="!profile"
          title="在独立窗口中查看飞船雷达，可放到第二台显示器"
          @click="emit('radar')"
        >
          <UiIcon name="radar" /> 领航员雷达
        </button>
      </div>
    </section>

    <section class="profile-card" aria-labelledby="profile-title">
      <header class="profile-header">
        <div class="profile-picker">
          <h2 id="profile-title">游戏配置</h2>
          <select
            v-if="profiles.length"
            v-model="selected"
            :disabled="busy"
            aria-label="当前配置"
          >
            <option v-for="item in profiles" :key="item.id" :value="item.id">
              {{ item.name }}
            </option>
          </select>
        </div>
        <div class="profile-actions">
          <button
            type="button"
            :disabled="busy || launchBusy"
            @click="emit('importProfile')"
          >
            导入配置
          </button>
          <button
            type="button"
            :disabled="!profile || busy || launchBusy"
            @click="emit('exportProfile')"
          >
            导出配置
          </button>
          <button
            v-if="canScanLocal"
            type="button"
            :disabled="busy || launchBusy"
            @click="emit('localImport')"
          >
            {{ localModsFound ? "导入检测到的手装模组" : "导入手装模组" }}
          </button>
          <button type="button" :disabled="busy" @click="openEditor('create')">
            <UiIcon name="plus" /> 新建配置
          </button>
          <button
            v-if="profile"
            type="button"
            :disabled="busy || launchBusy"
            @click="openEditor('copy')"
          >
            <UiIcon name="copy" /> 复制配置
          </button>
          <button
            v-if="profile"
            type="button"
            :disabled="busy"
            @click="openEditor('rename')"
          >
            重命名配置
          </button>
          <button
            v-if="profile"
            type="button"
            class="error"
            :disabled="busy || launchBusy"
            @click="deleting = { id: profile.id, name: profile.name }"
          >
            删除配置
          </button>
        </div>
      </header>
      <details v-if="repair" class="repair">
        <summary>
          汉化与自定义音响 · 可从本机补齐 {{ repair.files.length }} 个文件
        </summary>
        <p>
          从 Steam
          游戏目录复制以下文件到当前配置。保留已有文件和设置，同名歌曲不会覆盖。
        </p>
        <ul>
          <li v-for="file in repair.files" :key="file">{{ file }}</li>
        </ul>
        <button
          type="button"
          :disabled="busy || launchBusy"
          @click="confirmRepair"
        >
          补齐缺失文件
        </button>
      </details>
      <form v-if="mode" class="profile-editor" @submit.prevent="saveProfile">
        <input
          ref="field"
          v-model="name"
          maxlength="48"
          placeholder="配置名称"
          aria-label="配置名称"
          :disabled="busy"
          required
        />
        <button class="primary" type="submit" :disabled="busy || !name.trim()">
          {{ { copy: "复制", create: "创建", rename: "保存名称" }[mode] }}
        </button>
        <button type="button" :disabled="busy" @click="mode = null">
          取消
        </button>
      </form>
    </section>

    <AppDialog v-if="deleting" title="删除配置" @dismiss="deleting = null">
      <p>将删除「{{ deleting.name }}」及其模组文件和设置。此操作无法撤销。</p>
      <div class="dialog-actions">
        <button type="button" autofocus @click="deleting = null">取消</button>
        <button
          type="button"
          class="error"
          :disabled="busy || launchBusy || selected !== deleting.id"
          @click="confirmDelete"
        >
          确认删除
        </button>
      </div>
    </AppDialog>

    <ModConfigDialog
      v-if="editingSettings"
      :profile="editingSettings"
      :busy="busy || launchBusy"
      @dismiss="editingSettings = null"
    />

    <InstalledMods
      v-if="profile"
      :key="profile.id"
      :profile-id="profile.id"
      :profile-name="profile.name"
      :busy="busy || launchBusy"
      :refresh-key="modsKey"
      :settings-key="settingsKey"
      @apply="applyChange"
    />
    <section v-else class="empty-management" aria-labelledby="empty-title">
      <h2 id="empty-title">已安装模组</h2>
      <p class="muted">
        {{ ready ? "新建配置后即可安装并管理模组。" : "正在读取本地配置…" }}
      </p>
    </section>

    <button
      v-if="profile"
      type="button"
      :disabled="busy || launchBusy"
      @click="editingSettings = { id: profile.id, name: profile.name }"
    >
      高级文件编辑
    </button>
    <div v-if="selected && !profile?.installed" class="empty-action">
      <button type="button" @click="emit('browse')">
        <UiIcon name="browse" /> 浏览模组
      </button>
    </div>
    <section
      v-if="profile?.installed"
      class="log-section"
      aria-label="加载日志"
    >
      <button type="button" :disabled="busy || logLoading" @click="refreshLog">
        查看加载日志
      </button>
      <div v-if="logOpen && log">
        <p v-if="!log.lines.length" class="muted">当前配置暂无加载日志。</p>
        <template v-else>
          <p class="muted">
            插件加载尝试 {{ log.pluginLoadAttempts }} 次，错误
            {{ log.pluginLoadErrors }} 次。
          </p>
          <pre>{{ log.lines.join("\n") }}</pre>
        </template>
      </div>
    </section>
  </section>
</template>

<style scoped>
.repair {
  margin-top: 12px;
  overflow-wrap: anywhere;
}
.repair summary {
  cursor: pointer;
}
.repair ul {
  max-height: 24vh;
  overflow: auto;
}
.launch-card,
.profile-card,
.empty-management,
.log-section {
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background: var(--surface);
}
.launch-card {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 16px;
  padding: 19px;
  margin-bottom: 12px;
  box-shadow: var(--shadow);
}
.game-emblem {
  width: 48px;
  height: 48px;
  display: grid;
  place-items: center;
  border: 1px solid var(--border);
  border-radius: 13px;
  background: var(--hover);
  color: var(--text);
}
.game-emblem svg {
  width: 25px;
  height: 25px;
}
.launch-title h2 {
  font-size: 1.2rem;
}
.launch-title p {
  margin: 4px 0 0;
  font-size: 0.82rem;
  overflow-wrap: anywhere;
}
.launch-actions,
.profile-actions,
.profile-editor,
.profile-picker {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}
.profile-card {
  padding: 13px 15px;
}
.profile-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px;
}
.profile-picker h2 {
  padding-right: 4px;
}
.profile-picker select {
  max-width: min(240px, 100%);
}
.profile-editor {
  padding-top: 12px;
}
.profile-editor input {
  flex: 1 1 150px;
}
.empty-management,
.log-section {
  padding: 15px;
  margin-top: 16px;
}
.empty-management p {
  margin-bottom: 0;
}
.empty-action {
  margin-top: 10px;
}
.status-pill {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  border: 1px solid var(--border);
  padding: 5px 10px;
  background: var(--surface);
  border-radius: 99px;
  font-size: 0.76rem;
  color: var(--muted);
}
.status-pill i {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--muted);
}
.status-pill i.ready {
  background: var(--success);
}
pre {
  overflow: auto;
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: 8px;
  margin-bottom: 0;
}
@media (max-width: 920px) {
  .launch-card {
    grid-template-columns: auto minmax(0, 1fr);
  }
  .launch-actions {
    grid-column: 1 / -1;
  }
}
@media (max-width: 480px) {
  .launch-card {
    gap: 11px;
    padding: 12px;
  }
  .game-emblem {
    width: 38px;
    height: 38px;
  }
  .launch-actions button {
    flex: 1 1 105px;
  }
}
</style>
