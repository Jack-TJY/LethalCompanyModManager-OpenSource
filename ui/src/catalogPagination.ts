import { computed, ref, shallowReactive, shallowRef, watch } from "vue";
import {
  catalogErrorMessage,
  searchCatalog,
  type CatalogValue,
  type Page,
  type Search,
} from "./api/catalog";

type Filters = Omit<Search, "page" | "refresh">;
const keptPages = 10;
const prefetchPages = 3;

export function useCatalogPagination() {
  const rows = ref(1);
  const current = shallowRef<{ page: CatalogValue<Page>; offset: number }>();
  const pendingPage = ref<number | null>(null);
  const failedPage = shallowRef<{
    number: number;
    message: string;
    offset: number;
  }>();
  const pageInput = ref("1");
  const inputError = ref("");

  let filters: Filters = { query: "", category: null, sort: "most-downloaded" };
  let cache = shallowReactive(new Map<number, CatalogValue<Page>>());
  let batchErrors = shallowReactive(new Map<number, string>());
  let requests = new Map<number, Promise<CatalogValue<Page>>>();
  let batchSize = 1;

  const page = computed(() => current.value?.page);
  const total = computed(() => page.value?.data.count ?? 0);
  const batchAt = (offset: number) => Math.floor(offset / batchSize) + 1;
  const pageAt = (offset: number) => Math.floor(offset / rows.value) + 1;
  const number = computed(() => pageAt(current.value?.offset ?? 0));
  const last = computed(() => Math.max(1, Math.ceil(total.value / rows.value)));
  const start = computed(() => (number.value - 1) * rows.value);
  const end = computed(() => Math.min(start.value + rows.value, total.value));
  const visibleResults = computed(() => {
    const results: Page["results"] = [];
    for (let offset = start.value; offset < end.value;) {
      const batch = cache.get(batchAt(offset));
      const local = offset % batchSize;
      if (!batch || local >= batch.data.results.length) break;
      const length = Math.min(
        end.value - offset,
        batch.data.results.length - local,
      );
      results.push(...batch.data.results.slice(local, local + length));
      offset += length;
    }
    return results;
  });
  const fillError = computed(() => {
    const missing = start.value + visibleResults.value.length;
    return missing < end.value ? batchErrors.get(batchAt(missing)) : undefined;
  });
  const loading = computed(() => pendingPage.value !== null);

  function loadBatch(
    batch: number,
    refresh = false,
  ): Promise<CatalogValue<Page>> {
    const activeCache = cache;
    const activeErrors = batchErrors;
    const activeRequests = requests;
    const cached = activeCache.get(batch);
    if (!refresh && cached) return Promise.resolve(cached);
    const pending = activeRequests.get(batch);
    if (pending) return pending;
    activeErrors.delete(batch);
    const request = searchCatalog({ ...filters, page: batch, refresh })
      .then((result) => {
        if (batch === 1 || result.data.results.length) {
          activeCache.set(batch, result);
        } else {
          activeErrors.set(batch, "目录结果已变化，暂未找到后续模组。");
        }
        return result;
      })
      .catch((error: unknown) => {
        activeErrors.set(batch, catalogErrorMessage(error));
        throw error;
      })
      .finally(() => activeRequests.delete(batch));
    activeRequests.set(batch, request);
    return request;
  }

  function trimCache() {
    const first = batchAt(Math.max(0, start.value - keptPages * rows.value));
    const last = batchAt(start.value + (keptPages + 1) * rows.value - 1);
    for (const entries of [cache, batchErrors]) {
      for (const batch of entries.keys()) {
        if (batch < first || batch > last) entries.delete(batch);
      }
    }
  }

  async function show(offset: number, refresh = false) {
    if (loading.value) return;
    const requested = pageAt(offset);
    const batch = batchAt(offset);
    const local = offset % batchSize;
    pendingPage.value = requested;
    failedPage.value = undefined;
    inputError.value = "";
    pageInput.value = String(number.value);
    try {
      const result = await loadBatch(batch, refresh);
      if (batch > 1 && local >= result.data.results.length) {
        failedPage.value = {
          number: requested,
          offset,
          message: `当前目录没有第 ${requested} 页。`,
        };
        return;
      }
      if (batch === 1 || result.data.hasNext)
        batchSize = result.data.results.length || batchSize;
      current.value = {
        page: result,
        offset:
          (batch - 1) * batchSize +
          Math.min(local, Math.max(0, result.data.results.length - 1)),
      };
    } catch (error) {
      failedPage.value = {
        number: requested,
        offset,
        message: catalogErrorMessage(error),
      };
    } finally {
      pendingPage.value = null;
      trimCache();
    }
  }

  function goToPage(value: number) {
    void show((value - 1) * rows.value);
  }

  function submitPage() {
    const input = pageInput.value.trim();
    const target = Number(input);
    if (!/^\d+$/.test(input) || target < 1 || target > last.value) {
      inputError.value = `请输入 1 到 ${last.value} 之间的整数页码。`;
      return;
    }
    pageInput.value = String(number.value);
    if (target !== number.value) goToPage(target);
  }

  function search(nextFilters: Filters) {
    if (loading.value) return;
    filters = nextFilters;
    cache = shallowReactive(new Map());
    batchErrors = shallowReactive(new Map());
    requests = new Map();
    current.value = undefined;
    batchSize = 1;
    goToPage(1);
  }

  function refresh() {
    void show(start.value, true);
  }

  function retry() {
    if (failedPage.value) {
      void show(failedPage.value.offset, true);
    } else if (fillError.value) {
      prefetch(batchAt(start.value + visibleResults.value.length), true);
    }
  }

  function prefetch(batch: number, refresh = false) {
    if (!refresh && (cache.has(batch) || requests.has(batch))) return;
    const activeCache = cache;
    void loadBatch(batch, refresh)
      .catch(() => {})
      .finally(() => {
        if (activeCache === cache) trimCache();
      });
  }

  watch([current, rows], () => {
    pageInput.value = String(number.value);
    inputError.value = "";
    if (!total.value) return;
    trimCache();
    const firstBatch = batchAt(start.value);
    const lastBatch = batchAt(end.value - 1);
    for (let batch = firstBatch; batch <= lastBatch; batch++) prefetch(batch);

    const firstPageOfBatch = pageAt((firstBatch - 1) * batchSize);
    const lastPageOfBatch = pageAt(firstBatch * batchSize - 1);
    if (
      number.value >= lastPageOfBatch - prefetchPages + 1 &&
      firstBatch < batchAt(total.value - 1)
    )
      prefetch(firstBatch + 1);
    if (number.value <= firstPageOfBatch + prefetchPages - 1 && firstBatch > 1)
      prefetch(firstBatch - 1);
  });

  return {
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
  };
}
