import { invoke } from "@tauri-apps/api/core";

export type Sort = "most-downloaded" | "last-updated" | "newest" | "top-rated";

export type Search = {
  query: string;
  category: number | null;
  sort: Sort;
  page: number;
  refresh: boolean;
};

export type Category = { id: string; name: string };

export type PackageRef = {
  namespace: string;
  name: string;
  version: string | null;
};

export type Summary = Omit<PackageRef, "version"> & {
  description: string;
  iconUrl: string | null;
  downloadCount: number;
  lastUpdated: string;
  categories: Category[];
};

export type Page = {
  page: number;
  count: number;
  hasNext: boolean;
  results: Summary[];
};

export type Detail = {
  package: PackageRef;
  description: string;
  iconUrl: string | null;
  latestVersion: string;
  downloadCount: number;
  size: number;
  categories: Category[];
  dependencies: {
    namespace: string;
    name: string;
    versionNumber: string;
    isUnavailable: boolean;
  }[];
  isDeprecated: boolean;
};

export type CatalogValue<T> = {
  data: T;
  source: "network" | "cache" | "staleCache";
  fetchedAt: number;
};

export const searchCatalog = (search: Search) =>
  invoke<CatalogValue<Page>>("catalog_search", { search });

export const catalogCategories = (refresh = false) =>
  invoke<CatalogValue<Category[]>>("catalog_categories", { refresh });

export const catalogDetail = (packageRef: PackageRef, refresh = false) =>
  invoke<CatalogValue<Detail>>("catalog_detail", {
    package: packageRef,
    refresh,
  });

export const resolveCatalogLink = (link: string) =>
  invoke<CatalogValue<Detail>>("catalog_resolve_link", {
    link,
    refresh: false,
  });

export const catalogVersions = (packageRef: PackageRef) =>
  invoke<CatalogValue<string[]>>("catalog_versions", { package: packageRef });

let gameCover: Promise<Blob> | undefined;

async function fetchCover(iconUrl: string | null): Promise<Blob> {
  const bytes = await invoke<ArrayBuffer>("catalog_cover", { iconUrl });
  return new Blob([bytes], { type: iconUrl ? "image/png" : "image/webp" });
}

export function catalogCover(iconUrl: string | null): Promise<Blob> {
  if (iconUrl) return fetchCover(iconUrl);
  gameCover ??= fetchCover(null).catch((error: unknown) => {
    gameCover = undefined;
    throw error;
  });
  return gameCover;
}

const messages: Record<string, string> = {
  CATALOG_INVALID_QUERY: "搜索条件无效，请修改后重试。",
  CATALOG_INVALID_LINK:
    "请粘贴 Thunderstore 上《致命公司》的模组详情链接，可带指定版本。",
  CATALOG_NOT_FOUND: "Thunderstore 未找到该模组、版本或结果页。",
  CATALOG_UNAVAILABLE: "暂时无法连接 Thunderstore，也没有这项查询的缓存。",
  CATALOG_BUSY: "Thunderstore 请求过多，请稍后重试。",
  CATALOG_INVALID_RESPONSE: "Thunderstore 返回的数据无法读取，请稍后重试。",
  PROTOCOL_QUEUE_FULL: "待处理的网页链接过多，请稍后重新点击未打开的模组。",
};

export function catalogErrorMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "code" in error) {
    const code = error.code;
    if (typeof code === "string" && Object.hasOwn(messages, code)) {
      return messages[code];
    }
  }
  return "目录操作未完成，请重试。";
}

export function cacheMessage(value: CatalogValue<unknown>): string {
  if (value.source === "network") return "";
  const when = new Date(value.fetchedAt * 1000).toLocaleString("zh-CN");
  return value.source === "staleCache"
    ? "联网刷新失败，显示缓存 · " + when
    : "显示缓存 · " + when;
}
