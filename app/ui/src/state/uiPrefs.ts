import { accents } from "../theme/accent";
import { useMemo, useSyncExternalStore } from "react";
import type { LibraryQuery, TagDto } from "../ipc";

export const uiPrefValues = {
  "app.autoCheckUpdate": ["true", "false"],
  "settings.treeStyle": ["true", "false"],
  "diag.perfEnabled": ["false", "true"],
  theme: ["dark", "light"],
  accent: accents,
  sharpCorners: ["false", "true"],
  surfaceStyle: ["acrylic", "mica", "gradient", "solid"],
  "sidebar.collapsed": ["false", "true"],
  coverFit: ["crop", "contain"],
  "edition.confirmDelete": ["true", "false"],
  "ads.confirmDelete": ["true", "false"],
  "duplicates.confirmDelete": ["true", "false"],
  "duplicates.size": ["medium", "small", "large"],
  "display.titleOnly": ["false", "true"],
  "display.fullTitles": ["false", "true"],
  "search.expandIp": ["true", "false"],
  "display.katakanaGloss": ["false", "true"],
  gridDensity: ["auto", "5", "6", "8"],
  hideMissing: ["false", "true"],
  filterBarOpen: ["false", "true"],
  closeAction: ["ask", "tray", "exit"],
  "reader.direction": ["ltr", "rtl"],
  "reader.fit": ["window", "width", "original"],
  "reader.spread": ["single", "double"],
  "reader.coverAlone": ["true", "false"],
  "reader.animation": ["true", "false"],
  "reader.sideButtons": ["back", "page"],
  "reader.showAds": ["false", "true"],
  "reader.pinned": ["false", "true"],
} as const;

const prefix = "benzi.ui.";
const oldDirectionKey = "benzi.viewer.direction";
const settingsExpandedKey = prefix + "settings.expanded";
const sidebarKey = prefix + "sidebar.groups";
const unsavedGroups = new Map<string, string>();

function readGroups(key: string) {
  try {
    return unsavedGroups.get(key) ?? localStorage.getItem(key);
  } catch {
    return unsavedGroups.get(key) ?? null;
  }
}

function settingsGroups(value: string | null): Record<string, boolean> {
  try {
    const parsed: unknown = JSON.parse(value ?? "{}");
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed))
      return parsed as Record<string, boolean>;
  } catch {
    // 损坏的记录按默认展开处理。
  }
  return {};
}

function writeGroups(key: string, groups: Record<string, boolean>) {
  const next = JSON.stringify(groups);
  try {
    localStorage.setItem(key, next);
    unsavedGroups.delete(key);
  } catch {
    unsavedGroups.set(key, next);
  }
  listeners.forEach((listener) => listener());
}

export function expandSettingsGroups(ids: string[]) {
  const groups = settingsGroups(readGroups(settingsExpandedKey));
  if (!ids.some((id) => groups[id] === false)) return;
  for (const id of ids) groups[id] = true;
  writeGroups(settingsExpandedKey, groups);
}

export function useSidebarGroup(id: string) {
  return useGroup(sidebarKey, id);
}
export function useSettingsGroup(id: string) {
  return useGroup(settingsExpandedKey, id);
}
function useGroup(key: string, id: string) {
  const raw = useSyncExternalStore(subscribe, () => readGroups(key));
  return [
    settingsGroups(raw)[id] !== false,
    () => {
      const current = settingsGroups(readGroups(key));
      writeGroups(key, { ...current, [id]: current[id] === false });
    },
  ] as const;
}

export const defaultListColumns = [
  "title",
  "rating",
  "page_count",
  "format",
  "added",
  "last_read",
  "status",
] as const;
export type ListColumn = (typeof defaultListColumns)[number];
const listColumnsKey = prefix + "listColumns";
let unsavedColumns: string | undefined;

function readListColumnsRaw() {
  try {
    return unsavedColumns ?? localStorage.getItem(listColumnsKey);
  } catch {
    return unsavedColumns ?? null;
  }
}

function parseListColumns(raw: string | null): readonly ListColumn[] {
  try {
    const parsed: unknown = JSON.parse(raw ?? "null");
    if (!Array.isArray(parsed) || parsed.some((id) => typeof id !== "string"))
      return defaultListColumns;
    const columns = parsed.filter((id): id is ListColumn =>
      defaultListColumns.includes(id),
    );
    if (new Set(columns).size !== columns.length) return defaultListColumns;
    return columns.includes("title") ? columns : ["title", ...columns];
  } catch {
    return defaultListColumns;
  }
}

export function useListColumns() {
  const raw = useSyncExternalStore(subscribe, readListColumnsRaw);
  return [
    useMemo(() => parseListColumns(raw), [raw]),
    writeListColumns,
  ] as const;
}

function writeListColumns(columns: readonly ListColumn[]) {
  const serialized = JSON.stringify(columns);
  try {
    localStorage.setItem(listColumnsKey, serialized);
    unsavedColumns = undefined;
  } catch {
    unsavedColumns = serialized;
  }
  listeners.forEach((listener) => listener());
}

export const defaultLibraryQuery: LibraryQuery = {
  expandAliases: true,
  text: null,
  rootId: null,
  includeTags: [],
  excludeTags: [],
  ratingMin: null,
  ratingMax: null,
  unrated: false,
  formats: [],
  seriesId: null,
  status: "all",
  sort: "added",
  descending: true,
  randomSeed: null,
};

let unsavedQuery: string | undefined;
let unsavedTags: string | undefined;

function validId(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

function ids(value: unknown) {
  return Array.isArray(value) ? [...new Set(value.filter(validId))] : [];
}

function rating(value: unknown, version: unknown) {
  // 未标版本的桌面偏好使用 0–10 显示分，允许半分。
  if (version === undefined || version === 1) {
    return typeof value === "number" &&
      value >= 0 &&
      value <= 10 &&
      Number.isInteger(value * 2)
      ? Math.max(1, Math.round(value))
      : null;
  }
  if (version !== 2) return null;
  return typeof value === "number" &&
    value >= 1 &&
    value <= 10 &&
    Number.isInteger(value)
    ? value
    : null;
}

export function readLibraryQuery(): LibraryQuery {
  try {
    const raw: unknown = JSON.parse(
      unsavedQuery ?? localStorage.getItem("benzi.ui.libraryQuery") ?? "null",
    );
    if (!raw || typeof raw !== "object") return defaultLibraryQuery;
    const value = raw as Partial<
      Record<keyof LibraryQuery | "ratingVersion", unknown>
    >;
    const includeTags = ids(value.includeTags);
    const included = new Set(includeTags);
    const ratingMin =
      value.unrated === true
        ? null
        : rating(value.ratingMin, value.ratingVersion);
    const ratingMax =
      value.unrated === true
        ? null
        : rating(value.ratingMax, value.ratingVersion);
    const sort = value.sort;
    return {
      expandAliases: readUiPref("search.expandIp") === "true",
      text:
        typeof value.text === "string" && value.text.trim() ? value.text : null,
      rootId: validId(value.rootId) ? value.rootId : null,
      includeTags,
      excludeTags: ids(value.excludeTags).filter((id) => !included.has(id)),
      ratingMin,
      ratingMax:
        ratingMin !== null && ratingMax !== null && ratingMin > ratingMax
          ? null
          : ratingMax,
      unrated: value.unrated === true,
      formats: Array.isArray(value.formats)
        ? [
            ...new Set(
              value.formats.filter(
                (format): format is LibraryQuery["formats"][number] =>
                  format === "folder" || format === "zip" || format === "cbz",
              ),
            ),
          ]
        : [],
      seriesId: validId(value.seriesId) ? value.seriesId : null,
      status:
        value.status === "ok" || value.status === "missing"
          ? value.status
          : "all",
      sort:
        sort === "title" ||
        sort === "rating" ||
        sort === "last_read" ||
        sort === "page_count" ||
        sort === "random"
          ? sort
          : "added",
      descending:
        typeof value.descending === "boolean" ? value.descending : true,
      randomSeed: null,
    };
  } catch {
    return defaultLibraryQuery;
  }
}

export function readLibraryTagLabels(): TagDto[] {
  try {
    const raw: unknown = JSON.parse(
      unsavedTags ??
        localStorage.getItem("benzi.ui.libraryTagLabels") ??
        "null",
    );
    if (!Array.isArray(raw)) return [];
    return raw.filter(
      (tag): tag is TagDto =>
        tag &&
        validId(tag.id) &&
        typeof tag.name === "string" &&
        tag.name.length > 0 &&
        Number.isSafeInteger(tag.workCount) &&
        tag.workCount >= 0 &&
        [
          "author",
          "circle",
          "ip",
          "character",
          "content",
          "language",
          "group",
          "attribute",
          "source",
          "type",
          "personal",
        ].includes(tag.namespace),
    );
  } catch {
    return [];
  }
}

export function writeLibraryQuery(query: LibraryQuery, tags: TagDto[]) {
  const saved: Partial<LibraryQuery> = { ...query };
  delete saved.expandAliases;
  delete saved.randomSeed;
  const serialized = JSON.stringify({ ...saved, ratingVersion: 2 });
  const labels = JSON.stringify(tags);
  try {
    localStorage.setItem("benzi.ui.libraryQuery", serialized);
    localStorage.setItem("benzi.ui.libraryTagLabels", labels);
    unsavedQuery = unsavedTags = undefined;
  } catch {
    unsavedQuery = serialized;
    unsavedTags = labels;
  }
}

export type PrefName = keyof typeof uiPrefValues;
export type PrefValue<K extends PrefName> = (typeof uiPrefValues)[K][number];

export const closeActionLabels: Record<PrefValue<"closeAction">, string> = {
  ask: "每次询问",
  tray: "最小化到托盘",
  exit: "退出",
};
const listeners = new Set<() => void>();
const unsaved = new Map<PrefName, string>();

export function copyDirectory(dir?: string) {
  const key = prefix + "reader.copyDir";
  try {
    if (dir !== undefined) localStorage.setItem(key, dir);
    return localStorage.getItem(key) ?? undefined;
  } catch {
    return undefined;
  }
}

const preloadKey = prefix + "detail.preloadSeconds";
let unsavedSeconds: number | undefined;

function validSeconds(value: number) {
  return Number.isInteger(value) && value >= -1 && value <= 300;
}

function readSeconds() {
  if (unsavedSeconds !== undefined) return unsavedSeconds;
  try {
    const saved = localStorage.getItem(preloadKey);
    const value = Number(saved);
    if (saved === String(value) && validSeconds(value)) return value;
  } catch {
    // 存储不可用时沿用默认值。
  }
  return 3;
}

export function usePreloadSeconds() {
  const seconds = useSyncExternalStore(subscribe, readSeconds);
  function save(value: number) {
    if (!validSeconds(value)) return;
    try {
      localStorage.setItem(preloadKey, String(value));
      unsavedSeconds = undefined;
    } catch {
      unsavedSeconds = value;
    }
    listeners.forEach((listener) => listener());
  }
  return [seconds, save] as const;
}

export function resetUiPrefs() {
  try {
    for (let index = localStorage.length - 1; index >= 0; index--) {
      const key = localStorage.key(index);
      if (key?.startsWith(prefix)) localStorage.removeItem(key);
    }
  } catch {
    // 存储不可用时仍清空会话内的偏好值。
  }
  unsaved.clear();
  unsavedSeconds = undefined;
  unsavedQuery = unsavedTags = unsavedColumns = undefined;
  unsavedGroups.clear();
  listeners.forEach((listener) => listener());
}

export function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function isPrefValue<K extends PrefName>(
  name: K,
  value: string | null,
): value is PrefValue<K> {
  return (uiPrefValues[name] as readonly (string | null)[]).includes(value);
}

export function readUiPref<K extends PrefName>(name: K): PrefValue<K> {
  const fallback = uiPrefValues[name][0];
  try {
    const saved = localStorage.getItem(prefix + name);
    const value = unsaved.get(name) ?? saved;
    if (name === "reader.direction") {
      const legacy = localStorage.getItem(oldDirectionKey);
      if (legacy !== null) {
        const direction = value ?? legacy;
        try {
          if (saved === null && isPrefValue(name, direction))
            localStorage.setItem(prefix + name, direction);
          localStorage.removeItem(oldDirectionKey);
        } catch {
          // 迁移失败时保留旧值，后续读取时可以再试。
        }
        return isPrefValue(name, direction) ? direction : fallback;
      }
    }
    return isPrefValue(name, value) ? value : fallback;
  } catch {
    const value = unsaved.get(name) ?? null;
    return isPrefValue(name, value) ? value : fallback;
  }
}

export function writeUiPref<K extends PrefName>(name: K, value: PrefValue<K>) {
  try {
    localStorage.setItem(prefix + name, value);
    unsaved.delete(name);
  } catch {
    // 存储不可用时，同一页面里的控件仍共享偏好。
    unsaved.set(name, value);
  }
  listeners.forEach((listener) => listener());
}

export function useUiPref<K extends PrefName>(name: K) {
  const value = useSyncExternalStore(subscribe, () => readUiPref(name));
  return [value, (next: PrefValue<K>) => writeUiPref(name, next)] as const;
}
