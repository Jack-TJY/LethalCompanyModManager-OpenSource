<script setup lang="ts">
import { computed, onMounted, ref, shallowRef } from "vue";
import AppDialog from "./AppDialog.vue";
import {
  listModSettings,
  readModSetting,
  saveModSetting,
  type ModSetting,
} from "./api/prototype";
import { steamErrorMessage } from "./api/steam";

const props = defineProps<{
  profile: { id: string; name: string };
  busy: boolean;
}>();
const emit = defineEmits<{ dismiss: [] }>();
const files = ref<string[]>();
const selected = ref("");
const opened = shallowRef<ModSetting>();
const draft = ref("");
const working = ref<"read" | "save" | null>(null);
const error = ref("");
const saved = ref(false);
const pending = ref<{ file: string } | "dismiss" | null>(null);

const dirty = computed(
  () => !!opened.value && draft.value !== editorText(opened.value.text),
);

function editorText(text: string) {
  return text.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
}

function savedText(original: string) {
  const bom = original.startsWith("\uFEFF") ? "\uFEFF" : "";
  const withoutCrLf = original.replaceAll("\r\n", "");
  const ending =
    original.includes("\r\n") && !/[\r\n]/.test(withoutCrLf)
      ? "\r\n"
      : original.includes("\r") && !original.includes("\n")
        ? "\r"
        : "\n";
  return bom + draft.value.replaceAll("\n", ending);
}

async function perform(phase: "read" | "save", operation: () => Promise<void>) {
  if (working.value) return;
  working.value = phase;
  error.value = "";
  saved.value = false;
  try {
    await operation();
  } catch (failure) {
    error.value = steamErrorMessage(failure);
  } finally {
    working.value = null;
  }
}

async function openFile(file: string) {
  selected.value = file;
  opened.value = undefined;
  draft.value = "";
  if (!file) return;
  opened.value = await readModSetting(props.profile.id, file);
  draft.value = editorText(opened.value.text);
}

function loadFiles() {
  void perform("read", async () => {
    files.value = await listModSettings(props.profile.id);
    await openFile(files.value[0] ?? "");
  });
}

function request(action: { file: string } | "dismiss") {
  if (working.value) return;
  if (dirty.value) pending.value = action;
  else finish(action);
}

function finish(action: { file: string } | "dismiss") {
  pending.value = null;
  if (action === "dismiss") emit("dismiss");
  else void perform("read", () => openFile(action.file));
}

function chooseFile(event: Event) {
  const select = event.target as HTMLSelectElement;
  const file = select.value;
  select.value = selected.value;
  if (file !== selected.value) request({ file });
}

function save() {
  const file = opened.value;
  if (!file || !dirty.value || file.readOnly || props.busy || pending.value)
    return;
  void perform("save", async () => {
    const text = savedText(file.text);
    const revision = await saveModSetting(
      props.profile.id,
      selected.value,
      file.revision,
      text,
    );
    opened.value = { ...file, text, revision };
    saved.value = true;
  });
}

onMounted(loadFiles);
</script>

<template>
  <AppDialog
    title="高级文件编辑"
    class="mod-config-dialog"
    @dismiss="request('dismiss')"
  >
    <p class="muted">当前配置 · {{ profile.name }}</p>
    <label v-if="files?.length" class="dialog-field">
      <span>设置文件</span>
      <select
        :value="selected"
        :disabled="!!working || !!pending"
        @change="chooseFile"
      >
        <option v-for="file in files" :key="file" :value="file">
          {{ file }}
        </option>
      </select>
    </label>
    <p v-else-if="files && !error && !working" class="muted" role="status">
      这个配置还没有可编辑的模组设置文件。
    </p>
    <label v-if="opened" class="dialog-field">
      <span>文件内容</span>
      <textarea
        v-model="draft"
        :readonly="opened.readOnly || !!working || !!pending"
        spellcheck="false"
      />
    </label>
    <p v-if="opened?.readOnly" class="muted">此文件为只读。</p>
    <p v-if="working" class="muted" role="status">
      {{ working === "read" ? "正在读取设置…" : "正在保存设置…" }}
    </p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="saved && !dirty" role="status">设置已保存。</p>
    <template v-if="pending">
      <p role="alert">此文件有未保存的修改。继续操作会放弃这些修改。</p>
      <div class="dialog-actions">
        <button type="button" @click="pending = null">继续编辑</button>
        <button type="button" @click="finish(pending)">放弃修改</button>
      </div>
    </template>
    <div v-else class="dialog-actions">
      <button v-if="!files && error" type="button" @click="loadFiles">
        重试
      </button>
      <button
        v-if="selected"
        type="button"
        :disabled="!!working"
        @click="request({ file: selected })"
      >
        重新读取
      </button>
      <button
        v-if="opened"
        type="button"
        class="primary"
        :disabled="busy || !!working || opened.readOnly || !dirty"
        @click="save"
      >
        保存设置
      </button>
    </div>
  </AppDialog>
</template>

<style scoped>
.mod-config-dialog {
  width: min(760px, calc(100vw - 32px));
}
select,
textarea {
  width: 100%;
}
textarea {
  min-height: min(38vh, 16rem);
  max-height: 60vh;
  resize: vertical;
  padding: 0.65rem;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--surface);
  color: var(--text);
  font:
    0.9rem/1.45 Consolas,
    monospace;
}
textarea:focus-visible {
  outline: 2px solid var(--focus);
  outline-offset: 2px;
}
</style>
