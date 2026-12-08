<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import AppDialog from "./AppDialog.vue";
import {
  exportModPreset,
  getModSettingsForm,
  previewModPreset,
  saveModSettingsForm,
  type InstalledMod,
  type ModSettingsForm,
  type PresetDiff,
  type SettingEdit,
  type SettingField,
  type SettingKey,
} from "./api/prototype";
import { steamErrorMessage } from "./api/steam";

const props = defineProps<{
  item: InstalledMod;
  profileId: string;
  profileName: string;
  busy: boolean;
}>();
const emit = defineEmits<{ dismiss: [] }>();
type Action = "dismiss" | "reload" | { file: string };
const form = ref<ModSettingsForm>();
const selected = ref("");
const draft = ref<Record<string, string>>({});
const working = ref(false);
const error = ref("");
const status = ref("");
const pending = ref<Action>();
const exporting = ref(false);
const importing = ref<PresetDiff[]>();
const checked = ref<string[]>([]);
const file = computed(() =>
  form.value?.files.find((item) => item.name === selected.value),
);
const groups = computed(() => {
  const groups = new Map<string, SettingField[]>();
  for (const field of file.value?.fields ?? []) {
    const group = groups.get(field.section) ?? [];
    group.push(field);
    groups.set(field.section, group);
  }
  return groups;
});
const changes = computed(() =>
  (file.value?.fields ?? []).flatMap((field) => {
    const value = draft.value[keyOf(field)];
    return value === undefined || value === field.value
      ? []
      : [{ ...fieldKey(field), value }];
  }),
);
const locked = computed(() => props.busy || working.value || !!pending.value);
const issueLabels = {
  missing: "目标缺少该字段",
  typeChanged: "字段类型不同",
  invalidValue: "值超出允许范围或格式有误",
  unchanged: "当前值相同",
};

function fieldKey(field: SettingKey): SettingKey {
  return { section: field.section, key: field.key };
}

function keyOf(field: SettingKey) {
  return JSON.stringify([field.section, field.key]);
}

function valueOf(field: SettingField) {
  return draft.value[keyOf(field)] ?? field.value;
}

async function perform(operation: () => Promise<void>) {
  if (working.value) return;
  working.value = true;
  error.value = "";
  status.value = "";
  try {
    await operation();
  } catch (failure) {
    error.value = steamErrorMessage(failure);
  } finally {
    working.value = false;
  }
}

function load() {
  void perform(async () => {
    form.value = await getModSettingsForm(props.profileId, props.item);
    if (!file.value) selected.value = form.value.files[0]?.name ?? "";
  });
}

function stopExchange() {
  exporting.value = false;
  importing.value = undefined;
  checked.value = [];
}

function finish(action: Action) {
  pending.value = undefined;
  draft.value = {};
  error.value = "";
  status.value = "";
  stopExchange();
  if (action === "dismiss") emit("dismiss");
  else if (action === "reload") load();
  else selected.value = action.file;
}

function request(action: Action) {
  if (working.value) return;
  if (changes.value.length) pending.value = action;
  else finish(action);
}

function chooseFile(event: Event) {
  const select = event.target as HTMLSelectElement;
  const name = select.value;
  select.value = selected.value;
  if (name !== selected.value) request({ file: name });
}

function target() {
  return (
    file.value && {
      item: props.item,
      file: file.value.name,
      revision: file.value.revision,
    }
  );
}

function save(edits: SettingEdit[]) {
  const request = target();
  const files = form.value?.files;
  if (
    !request ||
    !files ||
    !edits.length ||
    locked.value ||
    file.value?.readOnly
  )
    return;
  const index = files.findIndex((candidate) => candidate.name === request.file);
  if (index < 0) return;
  void perform(async () => {
    const updated = await saveModSettingsForm(props.profileId, request, edits);
    files[index] = updated;
    draft.value = {};
    stopExchange();
    status.value = "设置已保存。";
  });
}

function exportPreset() {
  const request = target();
  if (!request || locked.value) return;
  const fields = (file.value?.fields ?? [])
    .filter((field) => checked.value.includes(keyOf(field)))
    .map(fieldKey);
  void perform(async () => {
    if (await exportModPreset(props.profileId, request, fields)) {
      stopExchange();
      status.value = "设置已导出。";
    }
  });
}

function importPreset() {
  const request = target();
  if (!request || locked.value) return;
  void perform(async () => {
    const preview = await previewModPreset(props.profileId, request);
    if (preview) {
      importing.value = preview;
      checked.value = preview.filter((entry) => !entry.issue).map(keyOf);
    }
  });
}

function applyPreset() {
  const selected = (importing.value ?? []).filter(
    (entry) => !entry.issue && checked.value.includes(keyOf(entry)),
  );
  save(selected.map((entry) => ({ ...fieldKey(entry), value: entry.value })));
}

onMounted(load);
</script>

<template>
  <AppDialog
    :title="item.name + ' 设置'"
    class="settings-form"
    @dismiss="request('dismiss')"
  >
    <p class="muted">{{ profileName }} · {{ item.version || "版本未知" }}</p>
    <label v-if="form?.files.length" class="dialog-field">
      <span>设置文件</span>
      <select
        :value="selected"
        :disabled="locked || exporting || !!importing"
        @change="chooseFile"
      >
        <option v-for="candidate in form.files" :key="candidate.name">
          {{ candidate.name }}
        </option>
      </select>
    </label>
    <p v-if="form && !file && !working" class="muted">
      暂未识别到可编辑设置。<span v-if="form.mayGenerate">
        此模组可能需要先运行模组版才会生成设置。请确认已启用该模组，退出游戏后再刷新。
      </span>
    </p>
    <details v-if="form?.unsupported.length" class="muted">
      <summary>格式暂不支持的设置文件</summary>
      <ul>
        <li v-for="name in form.unsupported" :key="name">{{ name }}</li>
      </ul>
    </details>
    <p v-if="working" role="status" class="muted">正在处理…</p>
    <p v-if="error" role="alert" class="error">{{ error }}</p>
    <p v-if="status" role="status">{{ status }}</p>
    <template v-if="file && !exporting && !importing">
      <p v-if="file.readOnly" class="muted">此文件为只读。</p>
      <fieldset
        v-for="[group, fields] in groups"
        :key="group"
        :disabled="locked || file.readOnly"
      >
        <legend>{{ group }}</legend>
        <label
          v-for="field in fields"
          :key="keyOf(field)"
          class="setting-field"
        >
          <span>{{ field.key }}</span>
          <input
            v-if="field.kind === 'boolean' && !field.choices.length"
            type="checkbox"
            :checked="valueOf(field).toLowerCase() === 'true'"
            @change="
              draft[keyOf(field)] = String(
                ($event.target as HTMLInputElement).checked,
              )
            "
          />
          <select
            v-else-if="field.choices.length"
            :value="valueOf(field)"
            @change="
              draft[keyOf(field)] = ($event.target as HTMLSelectElement).value
            "
          >
            <option
              v-if="!field.choices.includes(valueOf(field))"
              disabled
              :value="valueOf(field)"
            >
              {{ valueOf(field) }}
            </option>
            <option
              v-for="choice in field.choices"
              :key="choice"
              :value="choice"
            >
              {{ choice }}
            </option>
          </select>
          <input
            v-else
            :type="field.kind === 'text' ? 'text' : 'number'"
            :min="field.min ?? undefined"
            :max="field.max ?? undefined"
            :step="field.kind === 'integer' ? 1 : 'any'"
            :value="valueOf(field)"
            @input="
              draft[keyOf(field)] = ($event.target as HTMLInputElement).value
            "
          />
          <small v-if="field.description" class="muted">{{
            field.description
          }}</small>
          <small
            v-if="field.defaultValue !== null || field.min !== null"
            class="muted"
          >
            <span v-if="field.defaultValue !== null"
              >默认值 {{ field.defaultValue || "（空）" }}</span
            >
            <span v-if="field.min !== null">
              范围 {{ field.min }} – {{ field.max }}</span
            >
          </small>
        </label>
      </fieldset>
      <p v-if="form && !form.canExchange" class="muted">
        需要核实模组版本后才能交换设置。
      </p>
    </template>
    <fieldset v-if="exporting && file" :disabled="locked">
      <legend>选择要导出的已保存设置</legend>
      <label
        v-for="field in file.fields"
        :key="keyOf(field)"
        class="preset-choice"
      >
        <input v-model="checked" type="checkbox" :value="keyOf(field)" />
        {{ field.section }} / {{ field.key }}
      </label>
    </fieldset>
    <fieldset v-if="importing" :disabled="locked">
      <legend>导入预览</legend>
      <label
        v-for="entry in importing"
        :key="keyOf(entry)"
        class="preset-choice"
      >
        <input
          v-model="checked"
          type="checkbox"
          :disabled="!!entry.issue"
          :value="keyOf(entry)"
        />
        <span
          >{{ entry.section }} / {{ entry.key }}
          <small class="muted"
            >{{ entry.current ?? "（无）" }} → {{ entry.value }}</small
          >
          <small v-if="entry.issue" class="muted">{{
            issueLabels[entry.issue]
          }}</small>
        </span>
      </label>
    </fieldset>
    <div v-if="pending" class="dialog-actions">
      <span role="alert">有未保存的修改。</span>
      <button type="button" @click="pending = undefined">继续编辑</button>
      <button type="button" @click="finish(pending)">放弃修改</button>
    </div>
    <div v-else-if="exporting || importing" class="dialog-actions">
      <button type="button" :disabled="locked" @click="stopExchange">
        返回
      </button>
      <button
        v-if="exporting"
        type="button"
        class="primary"
        :disabled="locked || !checked.length"
        @click="exportPreset"
      >
        确认导出
      </button>
      <button
        v-else
        type="button"
        class="primary"
        :disabled="locked || !checked.length || file?.readOnly"
        @click="applyPreset"
      >
        应用选定设置
      </button>
    </div>
    <div v-else class="dialog-actions">
      <button type="button" :disabled="locked" @click="request('reload')">
        刷新
      </button>
      <template v-if="form?.canExchange && file">
        <button
          type="button"
          :disabled="locked || !!changes.length"
          @click="exporting = true"
        >
          导出设置
        </button>
        <button
          type="button"
          :disabled="locked || !!changes.length || file.readOnly"
          @click="importPreset"
        >
          导入设置
        </button>
      </template>
      <button
        v-if="file"
        type="button"
        class="primary"
        :disabled="locked || file.readOnly || !changes.length"
        @click="save(changes)"
      >
        保存设置
      </button>
    </div>
  </AppDialog>
</template>

<style scoped>
.settings-form {
  width: min(700px, calc(100vw - 32px));
  overflow-wrap: anywhere;
}
fieldset {
  margin: 0.9rem 0;
  border: 1px solid var(--border);
  border-radius: var(--radius);
}
.setting-field {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  gap: 0.3rem 0.75rem;
  align-items: center;
  padding: 0.65rem 0;
}
.setting-field + .setting-field {
  border-top: 1px solid var(--border);
}
.setting-field small {
  grid-column: 1 / -1;
  white-space: pre-line;
}
select,
input:not([type="checkbox"]) {
  width: 100%;
  min-width: 0;
  padding: 0.38rem;
  border: 1px solid var(--border);
  border-radius: 0.4rem;
  background: var(--surface);
  color: var(--text);
  font: inherit;
}
input[type="checkbox"] {
  justify-self: start;
}
.preset-choice {
  display: flex;
  gap: 0.55rem;
  align-items: baseline;
  padding: 0.35rem 0;
}
.preset-choice small {
  display: block;
  white-space: pre-wrap;
}
@media (max-width: 520px) {
  .setting-field {
    grid-template-columns: 1fr;
  }
}
</style>
