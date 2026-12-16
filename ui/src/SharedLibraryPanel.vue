<script setup lang="ts">
import { computed, ref, watch } from "vue";
import AppDialog from "./AppDialog.vue";
import type { PackageRef } from "./api/catalog";
import {
  listSharedLibrary,
  removeSharedPackage,
  type SharedLibrary,
  type SharedLibraryEntry,
} from "./api/prototype";
import { steamErrorMessage } from "./api/steam";

const props = defineProps<{ busy: boolean }>();
const emit = defineEmits<{ install: [request: PackageRef, id: string] }>();
const query = ref("");
const unusedOnly = ref(false);
const library = ref<SharedLibrary>();
const visibleEntries = computed(() => {
  const search = query.value.trim().toLowerCase();
  return (library.value?.entries ?? []).filter(
    (entry) =>
      (!unusedOnly.value || !entry.profiles.length) &&
      [
        entry.namespace,
        entry.name,
        entry.version,
        ...entry.profiles.map((p) => p.name),
      ].some((text) => text.toLowerCase().includes(search)),
  );
});
const loading = ref(false);
const removing = ref(false);
const failure = ref("");
const notice = ref("");
const pending = ref<SharedLibraryEntry>();
const locked = computed(() => props.busy || loading.value || removing.value);
const bytes = computed(() =>
  (library.value?.entries ?? []).reduce(
    (total, entry) => total + entry.bytes,
    library.value?.unknownBytes ?? 0,
  ),
);
const sizeFormat = new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 1 });

function diskSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 ** 2) return `${sizeFormat.format(bytes / 1024)} KiB`;
  if (bytes < 1024 ** 3) return `${sizeFormat.format(bytes / 1024 ** 2)} MiB`;
  return `${sizeFormat.format(bytes / 1024 ** 3)} GiB`;
}

async function load() {
  if (locked.value) return;
  loading.value = true;
  failure.value = "";
  try {
    library.value = await listSharedLibrary();
    if (!library.value.canRemove) unusedOnly.value = false;
  } catch (error) {
    failure.value = steamErrorMessage(error);
  } finally {
    loading.value = false;
  }
}

function dismiss() {
  if (!removing.value) pending.value = undefined;
}

async function remove() {
  const entry = pending.value;
  if (!entry || locked.value || !library.value?.canRemove) return;
  failure.value = notice.value = "";
  removing.value = true;
  try {
    await removeSharedPackage(entry.id);
    if (library.value)
      library.value.entries = library.value.entries.filter(
        (item) => item.id !== entry.id,
      );
    notice.value = `已移除 ${entry.name} ${entry.version} 的下载包。`;
  } catch (error) {
    failure.value = steamErrorMessage(error);
  } finally {
    removing.value = false;
    pending.value = undefined;
  }
  const removalError = failure.value;
  await load();
  if (removalError) failure.value = removalError;
}

watch(
  () => props.busy,
  (busy) => {
    if (!busy) void load();
  },
  { immediate: true },
);
</script>

<template>
  <section class="page" aria-labelledby="library-title">
    <header class="page-heading library-heading">
      <h1 id="library-title">共享模组库</h1>
      <button type="button" :disabled="locked" @click="load">刷新</button>
    </header>
    <p v-if="library" class="muted">
      {{ library.entries.length }} 个已识别的下载包 · 总占用
      {{ diskSize(bytes) }}
    </p>
    <p v-if="loading" role="status" class="muted">正在读取共享模组库…</p>
    <p v-else-if="!library && busy" role="status" class="muted">
      等待当前操作结束…
    </p>
    <p v-if="failure" role="alert" class="error">{{ failure }}</p>
    <p v-if="notice" role="status">{{ notice }}</p>
    <p v-if="library?.canRemove === false" class="muted" role="status">
      部分配置的引用暂时无法核对，已暂停移除下载包。
    </p>
    <p v-if="library?.unknownArchives" class="muted">
      另有 {{ library.unknownArchives }} 个待识别的旧下载包，占用
      {{ diskSize(library.unknownBytes) }}。下次成功复用时会补齐模组信息。
    </p>
    <p
      v-if="
        library &&
        !library.entries.length &&
        !library.unknownArchives &&
        !loading
      "
      class="muted"
    >
      共享模组库是空的。安装模组后，可在这里查看下载包和引用它的配置。
    </p>
    <div v-if="library?.entries.length" class="inline-actions">
      <input
        type="search"
        v-model="query"
        aria-label="搜索共享模组库"
        placeholder="搜索模组、作者、版本或配置"
      />
      <label v-if="library.canRemove"
        ><input type="checkbox" v-model="unusedOnly" /> 仅看未引用</label
      >
    </div>
    <p v-if="library?.entries.length && !visibleEntries.length" class="muted">
      没有符合筛选条件的下载包。
    </p>
    <ul v-if="library && visibleEntries.length" class="library-list">
      <li v-for="entry in visibleEntries" :key="entry.id" class="library-row">
        <div>
          <strong>{{ entry.name }} {{ entry.version }}</strong>
          <p class="muted">
            {{ entry.namespace }} · Thunderstore · {{ diskSize(entry.bytes) }}
          </p>
          <p>
            {{
              entry.profiles.length
                ? entry.profiles.map((profile) => profile.name).join("、")
                : library.canRemove
                  ? "无配置引用"
                  : "引用待核对"
            }}
          </p>
          <details>
            <summary class="muted">SHA-256</summary>
            <code>{{ entry.sha256 }}</code>
          </details>
        </div>
        <div class="library-actions">
          <button
            type="button"
            :disabled="locked"
            @click="
              emit(
                'install',
                {
                  namespace: entry.namespace,
                  name: entry.name,
                  version: entry.version,
                },
                entry.id,
              )
            "
          >
            安装到配置
          </button>
          <button
            v-if="!entry.profiles.length && library.canRemove"
            type="button"
            :disabled="locked"
            @click="pending = entry"
          >
            移除下载包
          </button>
        </div>
      </li>
    </ul>
    <AppDialog v-if="pending" title="移除共享下载包" @dismiss="dismiss">
      <p>
        {{ pending.namespace }}/{{ pending.name }} {{ pending.version }} ·
        {{ diskSize(pending.bytes) }}
      </p>
      <p class="muted">移除后，下次安装这个版本时会重新下载。</p>
      <div class="dialog-actions">
        <button type="button" :disabled="removing" @click="dismiss">
          取消
        </button>
        <button type="button" class="error" :disabled="locked" @click="remove">
          确认移除
        </button>
      </div>
    </AppDialog>
  </section>
</template>

<style scoped>
.library-heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 0.75rem;
}
.library-list {
  display: grid;
  gap: 0.5rem;
  list-style: none;
  padding: 0;
}
.library-row {
  display: flex;
  justify-content: space-between;
  align-items: start;
  gap: 0.75rem;
  padding: 0.75rem;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background: var(--surface);
  overflow-wrap: anywhere;
}
.library-row > div {
  min-width: 0;
}
.library-actions {
  display: grid;
  gap: 0.5rem;
  flex: 0 0 auto;
}
@media (max-width: 540px) {
  .library-row {
    flex-direction: column;
  }
  .library-actions {
    display: flex;
    flex-wrap: wrap;
  }
}
.library-row p {
  margin: 0.3rem 0;
}
</style>
