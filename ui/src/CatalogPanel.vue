<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from "vue";
import ModCover from "./ModCover.vue";
import UiIcon from "./UiIcon.vue";
import { useCatalogPagination } from "./catalogPagination";
import {
  cacheMessage,
  catalogCategories,
  catalogCover,
  catalogDetail,
  catalogErrorMessage,
  catalogVersions,
  resolveCatalogLink,
  type CatalogValue,
  type Category,
  type Detail,
  type PackageRef,
  type Sort,
  type Summary,
} from "./api/catalog";

defineProps<{ canInstall: boolean }>();
const emit = defineEmits<{ install: [packageRef: PackageRef] }>();

const query = ref("");
const category = ref("");
const sort = ref<Sort>("most-downloaded");
const link = ref("");

const categories = ref<Category[]>([]);
const categoryError = ref(false);
const {
  rows,
  page,
  number,
  last,
  visibleResults,
  loading,
  pendingPage,
  failedPage,
  fillError,
  pageInput,
  inputError,
  goToPage,
  submitPage,
  search,
  refresh,
  retry,
} = useCatalogPagination();
const resultSlot = ref<HTMLElement | null>(null);
const resultList = ref<HTMLElement | null>(null);
let resizeObserver: ResizeObserver | undefined;

const detail = ref<CatalogValue<Detail> | null>(null);
const detailLoading = ref(false);
const detailError = ref("");
const versions = ref<CatalogValue<string[]> | null>(null);
const versionsError = ref(false);
const selectedVersion = ref("");
const detailHeading = ref<HTMLElement | null>(null);
let detailRequest = 0;

const versionOptions = computed(() =>
  [...new Set([...(versions.value?.data ?? []), selectedVersion.value])].filter(
    Boolean,
  ),
);
const count = new Intl.NumberFormat("zh-CN");
const size = new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 1 });
const formattedSize = (bytes: number) =>
  bytes >= 1024 * 1024
    ? size.format(bytes / (1024 * 1024)) + " MiB"
    : size.format(bytes / 1024) + " KiB";

async function loadCategories(refresh = false) {
  try {
    categories.value = (await catalogCategories(refresh)).data;
    categoryError.value = false;
  } catch {
    categoryError.value = true;
  }
}

function submitSearch() {
  search({
    query: query.value.trim(),
    category: category.value ? Number(category.value) : null,
    sort: sort.value,
  });
}

function refreshPage() {
  if (loading.value) return;
  refresh();
  void loadCategories(true);
}

async function loadVersions(current: Detail, request: number) {
  try {
    const response = await catalogVersions(current.package);
    if (request === detailRequest) versions.value = response;
  } catch {
    if (request === detailRequest) versionsError.value = true;
  }
}

async function openDetail(
  requestDetail: () => Promise<CatalogValue<Detail>>,
  changePackage = true,
) {
  const request = ++detailRequest;
  detailLoading.value = true;
  detailError.value = "";
  if (changePackage) {
    detail.value = null;
    versions.value = null;
    versionsError.value = false;
    selectedVersion.value = "";
    await nextTick();
    if (request !== detailRequest) return;
    detailHeading.value?.focus({ preventScroll: true });
    detailHeading.value?.scrollIntoView({ block: "nearest" });
  }
  try {
    const response = await requestDetail();
    if (request !== detailRequest) return;
    detail.value = response;
    selectedVersion.value = response.data.package.version ?? "";
    if (changePackage) void loadVersions(response.data, request);
  } catch (error) {
    if (request !== detailRequest) return;
    detailError.value = catalogErrorMessage(error);
    selectedVersion.value = detail.value?.data.package.version ?? "";
  } finally {
    if (request === detailRequest) detailLoading.value = false;
  }
}

function showPackage(item: Summary) {
  void openDetail(() =>
    catalogDetail({
      namespace: item.namespace,
      name: item.name,
      version: null,
    }),
  );
}

function showLink() {
  const address = link.value.trim();
  if (address && !detailLoading.value)
    void openDetail(() => resolveCatalogLink(address));
}

function showVersion() {
  const current = detail.value?.data.package;
  if (!current || !selectedVersion.value) return;
  const requested = { ...current, version: selectedVersion.value };
  void openDetail(() => catalogDetail(requested), false);
}

function closeDetail() {
  detailRequest++;
  detail.value = null;
  detailLoading.value = false;
  detailError.value = "";
}

onMounted(() => {
  submitSearch();
  void loadCategories();
  void catalogCover(null).catch(() => undefined);
  const slot = resultSlot.value;
  const list = resultList.value;
  if (!slot || !list) return;
  resizeObserver = new ResizeObserver(([entry]) => {
    if (!entry.contentRect.height) return;
    const style = getComputedStyle(list);
    const row = parseFloat(style.gridAutoRows);
    const gap = parseFloat(style.rowGap);
    rows.value = Math.max(
      1,
      Math.floor((entry.contentRect.height + gap) / (row + gap)),
    );
  });
  resizeObserver.observe(slot);
});
onUnmounted(() => resizeObserver?.disconnect());
</script>

<template>
  <section class="page catalog" aria-labelledby="catalog-title">
    <header class="page-heading heading-line">
      <h1 id="catalog-title">浏览模组</h1>
      <span class="muted catalog-source">Thunderstore</span>
    </header>

    <div class="catalog-tools">
      <form class="search-form" @submit.prevent="submitSearch">
        <input
          v-model="query"
          aria-label="搜索模组"
          placeholder="模组名称、作者或关键词"
          maxlength="120"
        />
        <button type="submit" class="primary" :disabled="loading">
          <UiIcon name="search" /> 搜索
        </button>
        <select
          v-model="category"
          aria-label="模组分类"
          :disabled="loading || !categories.length"
          @change="submitSearch"
        >
          <option value="">全部分类</option>
          <option v-for="item in categories" :key="item.id" :value="item.id">
            {{ item.name }}
          </option>
        </select>
        <select
          v-model="sort"
          aria-label="模组排序"
          :disabled="loading"
          @change="submitSearch"
        >
          <option value="most-downloaded">下载最多</option>
          <option value="last-updated">最近更新</option>
          <option value="newest">最新发布</option>
          <option value="top-rated">最多点赞</option>
        </select>
        <button type="button" :disabled="loading" @click="refreshPage">
          更新目录
        </button>
      </form>

      <form class="link-form" @submit.prevent="showLink">
        <input
          v-model="link"
          aria-label="Thunderstore 模组链接"
          placeholder="粘贴 Thunderstore 模组链接"
          maxlength="2048"
        />
        <button type="submit" :disabled="!link.trim() || detailLoading">
          <UiIcon name="link" /> 查看链接
        </button>
      </form>
    </div>

    <div
      class="catalog-content"
      :class="{ split: detail || detailLoading || detailError }"
    >
      <section class="result-area" aria-label="搜索结果" :aria-busy="loading">
        <div class="result-status muted">
          <span v-if="loading" role="status"
            >正在加载第 {{ pendingPage }} 页…</span
          >
          <span
            v-else-if="inputError"
            id="catalog-page-error"
            class="error"
            role="status"
            :title="inputError"
            >{{ inputError }}</span
          >
          <template v-else-if="failedPage || fillError">
            <span
              class="error"
              role="status"
              :title="failedPage?.message ?? fillError"
              >{{ failedPage?.message ?? fillError }}</span
            >
            <button type="button" @click="retry">
              重试第 {{ failedPage?.number ?? number }} 页
            </button>
          </template>
          <span v-else-if="page && !page.data.count" role="status"
            >没有符合条件的模组。</span
          >
          <template v-else-if="page">
            <span :title="cacheMessage(page)">
              共 {{ count.format(page.data.count) }} 个结果
              {{ cacheMessage(page) ? " · " + cacheMessage(page) : "" }}
            </span>
            <span
              v-if="categoryError"
              role="status"
              title="分类暂时不可用，仍可搜索模组。"
              >分类暂不可用</span
            >
          </template>
        </div>
        <div ref="resultSlot" class="result-slot">
          <ul ref="resultList" class="result-list">
            <li
              v-for="(item, index) in visibleResults"
              :key="item.namespace + '/' + item.name + '/' + index"
            >
              <button
                type="button"
                class="result"
                :aria-label="'查看 ' + item.name + ' · ' + item.namespace"
                @click="showPackage(item)"
              >
                <ModCover :icon-url="item.iconUrl" />
                <span class="result-content">
                  <span class="result-title">{{ item.name }}</span>
                  <span class="result-meta"
                    >{{ item.namespace }} ·
                    {{ count.format(item.downloadCount) }} 次下载</span
                  >
                  <span v-if="item.description" class="result-description">{{
                    item.description
                  }}</span>
                </span>
              </button>
            </li>
          </ul>
        </div>
        <form
          v-if="page?.data.count"
          class="pagination"
          aria-label="目录分页"
          @submit.prevent="submitPage"
        >
          <button
            type="button"
            :disabled="loading || number <= 1"
            @click="goToPage(number - 1)"
          >
            上一页
          </button>
          <label class="page-picker">
            <span>第</span>
            <input
              v-model="pageInput"
              inputmode="numeric"
              aria-label="页码"
              :aria-invalid="!!inputError"
              :aria-describedby="inputError ? 'catalog-page-error' : undefined"
              :readonly="loading"
              @input="inputError = ''"
            />
            <span>页</span>
          </label>
          <button type="submit" :disabled="loading">跳转</button>
          <button
            type="button"
            :disabled="loading || number >= last"
            @click="goToPage(number + 1)"
          >
            下一页
          </button>
        </form>
      </section>

      <section
        v-if="detail || detailLoading || detailError"
        class="catalog-detail"
        aria-labelledby="detail-title"
        :aria-busy="detailLoading"
      >
        <div class="detail-header">
          <h3 id="detail-title" ref="detailHeading" tabindex="-1">
            {{ detail?.data.package.name ?? "模组详情" }}
          </h3>
          <button type="button" @click="closeDetail">关闭详情</button>
        </div>
        <p v-if="detailLoading" class="catalog-status muted" role="status">
          正在加载详情…
        </p>
        <p v-if="detailError" class="catalog-status error" role="status">
          {{ detailError }}
        </p>
        <template v-if="detail">
          <div class="detail-summary">
            <ModCover :icon-url="detail.data.iconUrl" />
            <div>
              <p class="catalog-status muted">
                {{ detail.data.package.namespace }}
              </p>
              <p v-if="detail.data.description" class="detail-description">
                {{ detail.data.description }}
              </p>
            </div>
          </div>
          <p v-if="detail.data.isDeprecated" class="catalog-status error">
            作者已将此模组标记为停用。
          </p>
          <p
            v-if="cacheMessage(detail)"
            class="catalog-status muted"
            role="status"
          >
            {{ cacheMessage(detail) }}
          </p>
          <label class="version-picker">
            <span>版本</span>
            <select
              v-model="selectedVersion"
              aria-label="模组版本"
              :disabled="detailLoading || versionOptions.length < 2"
              @change="showVersion"
            >
              <option
                v-for="version in versionOptions"
                :key="version"
                :value="version"
              >
                {{ version
                }}{{
                  version === detail.data.latestVersion ? "（最新版）" : ""
                }}
              </option>
            </select>
          </label>
          <p v-if="versionsError" class="catalog-status muted">
            版本列表暂不可用，仍可查看指定版本链接。
          </p>
          <p
            v-if="versions?.source === 'staleCache'"
            class="catalog-status muted"
          >
            {{ cacheMessage(versions) }}（版本列表）
          </p>
          <p class="catalog-status muted">
            {{ formattedSize(detail.data.size) }} ·
            {{ count.format(detail.data.downloadCount) }} 次下载
          </p>
          <p v-if="detail.data.categories.length" class="catalog-status muted">
            {{ detail.data.categories.map((item) => item.name).join(" · ") }}
          </p>
          <h4>声明的依赖</h4>
          <ul v-if="detail.data.dependencies.length" class="dependencies">
            <li
              v-for="item in detail.data.dependencies"
              :key="item.namespace + '/' + item.name + '/' + item.versionNumber"
            >
              {{ item.namespace }} / {{ item.name }} {{ item.versionNumber
              }}{{ item.isUnavailable ? "（不可用）" : "" }}
            </li>
          </ul>
          <p v-else class="catalog-status muted">此版本未声明依赖。</p>
          <div class="detail-actions">
            <button
              type="button"
              class="primary"
              :disabled="
                !canInstall ||
                detailLoading ||
                !!detailError ||
                !detail.data.package.version
              "
              @click="emit('install', detail.data.package)"
            >
              安装模组
            </button>
          </div>
        </template>
      </section>
    </div>
  </section>
</template>

<style scoped>
.catalog {
  container-type: inline-size;
  height: 100%;
  display: flex;
  flex-direction: column;
  padding-block: clamp(8px, 2vh, 20px);
}
.catalog .page-heading {
  margin-bottom: 0.45rem;
}
.catalog-source {
  font-size: 0.83rem;
}
.catalog-tools {
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background: var(--surface);
  box-shadow: var(--shadow);
}
.search-form,
.link-form,
.pagination,
.detail-header,
.version-picker {
  display: flex;
  align-items: center;
  gap: 0.55rem;
  flex-wrap: wrap;
}
.link-form {
  margin-top: 8px;
}
.search-form input,
.link-form input {
  flex: 1 1 13rem;
}
select {
  max-width: 100%;
}
.catalog-status {
  margin: 0.65rem 0;
  font-size: 0.88rem;
}
.catalog-content {
  position: relative;
  display: grid;
  grid-template-rows: minmax(0, 1fr);
  flex: 1;
  min-height: 0;
  margin-top: 0.35rem;
}
.catalog-content.split {
  grid-template-columns: minmax(0, 1.3fr) minmax(0, 1fr);
  gap: 0.85rem;
}
.result-area {
  display: grid;
  grid-template-rows: 1.8rem minmax(0, 1fr) auto;
  min-width: 0;
  min-height: 0;
}
.result-status {
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 0.45rem;
  font-size: 0.82rem;
}
.result-status span {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.result-status button {
  min-height: 0;
  padding-block: 2px;
  white-space: nowrap;
}
.result-slot {
  overflow: clip;
}
.result-list {
  display: grid;
  grid-auto-rows: 62px;
  gap: 6px;
  padding: 0;
  margin: 0;
  list-style: none;
}
.result {
  width: 100%;
  height: 100%;
  --cover-size: 2.5rem;
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  align-items: center;
  gap: 0.65rem;
  padding: 0.2rem 0.7rem;
  text-align: left;
  overflow-wrap: anywhere;
  white-space: normal;
  border-radius: 11px;
  font-weight: 400;
}
.result-content {
  display: grid;
  min-width: 0;
}
.result-title {
  font-weight: 650;
}
.result-title,
.result-meta,
.result-description {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.result-meta,
.result-description {
  font-size: 0.86rem;
}
.result-meta {
  color: var(--muted);
}
.catalog-detail {
  align-self: start;
  max-height: 100%;
  overflow: auto;
  padding: 13px;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background: var(--surface);
  box-shadow: var(--shadow);
  overflow-wrap: anywhere;
}
.detail-actions {
  display: flex;
  justify-content: flex-end;
  padding-top: 12px;
}
.catalog-detail h3,
.catalog-detail h4 {
  margin: 0;
}
.catalog-detail h4 {
  margin-top: 0.8rem;
  font-size: 0.95rem;
}
.detail-header {
  justify-content: space-between;
}
.detail-header button {
  font-size: 0.82rem;
  padding: 0.3rem 0.55rem;
}
.detail-summary {
  --cover-size: 4.5rem;
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  align-items: start;
  gap: 0.65rem;
  margin-top: 0.65rem;
}
.detail-summary p {
  margin: 0 0 0.35rem;
}
.dependencies {
  padding-left: 1.2rem;
  margin: 0.5rem 0 0;
  font-size: 0.9rem;
}
.pagination {
  justify-content: center;
  margin-top: 0.35rem;
  gap: 0.3rem;
  font-size: 0.9rem;
}
.pagination button {
  padding-inline: 0.4rem;
}
.page-picker {
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
}
.page-picker input {
  width: 3.5rem;
  padding-inline: 0.25rem;
  text-align: center;
}
@container (max-width: 650px) {
  .catalog-content.split {
    grid-template-columns: minmax(0, 1fr);
  }
  .catalog-content.split .catalog-detail {
    position: absolute;
    inset: 0;
    z-index: 1;
  }
}
@container (max-width: 500px) {
  .catalog-tools {
    padding: 6px;
  }
  .search-form,
  .link-form {
    display: grid;
    gap: 4px;
  }
  .search-form {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) auto;
  }
  .search-form input {
    grid-column: span 2;
  }
  .search-form select {
    padding-inline: 4px;
  }
  .link-form {
    grid-template-columns: minmax(0, 1fr) auto;
    margin-top: 4px;
  }
}
@media (max-height: 440px) {
  .result-list {
    grid-auto-rows: 44px;
  }
  .result {
    --cover-size: 2rem;
  }
  .result-description {
    display: none;
  }
}
</style>
