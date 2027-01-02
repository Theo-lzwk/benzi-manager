import { accents } from "../theme/accent";
import { useMemo, useSyncExternalStore } from "react";
import type { LibraryQuery, TagDto } from "../ipc";
import { desktop, isFrozen, whenActive } from "../ipc/desktop";
import {
  hasDefault,
  isLibraryName,
  libraryNames,
  libraryPrefix,
  prefKey,
  ruleKeys,
  uiPrefix as prefix,
  type InheritedName,
} from "./preferenceKeys";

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
    // 损坏的记录使用各组默认值。
  }
  return {};
}

function writeGroups(key: string, groups: Record<string, boolean>) {
  if (isFrozen()) return;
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
  return useGroup(sidebarKey, id, id !== "folders");
}
export function useSettingsGroup(id: string) {
  return useGroup(settingsExpandedKey, id);
}
function useGroup(key: string, id: string, defaultOpen = true) {
  function expanded(groups: Record<string, boolean>) {
    return typeof groups[id] === "boolean" ? groups[id] : defaultOpen;
  }
  const raw = useSyncExternalStore(subscribe, () => readGroups(key));
  return [
    expanded(settingsGroups(raw)),
    () => {
      const current = settingsGroups(readGroups(key));
      writeGroups(key, { ...current, [id]: !expanded(current) });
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
let unsavedColumns: string | undefined;

function readListColumnsRaw() {
  try {
    return unsavedColumns ?? localStorage.getItem(prefKey("listColumns"));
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
  if (isFrozen()) return;
  const serialized = JSON.stringify(columns);
  try {
    localStorage.setItem(prefKey("listColumns"), serialized);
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
      unsavedQuery ?? localStorage.getItem(prefKey("libraryQuery")) ?? "null",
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
        localStorage.getItem(prefKey("libraryTagLabels")) ??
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
  // 搜索防抖可能跨过切换准备。取消时仍需保存本库的最后一次筛选。
  if (isFrozen()) {
    whenActive(() => writeLibraryQuery(query, tags));
    return;
  }
  const saved: Partial<LibraryQuery> = { ...query };
  delete saved.expandAliases;
  delete saved.randomSeed;
  const serialized = JSON.stringify({ ...saved, ratingVersion: 2 });
  const labels = JSON.stringify(tags);
  try {
    localStorage.setItem(prefKey("libraryQuery"), serialized);
    localStorage.setItem(prefKey("libraryTagLabels"), labels);
    unsavedQuery = unsavedTags = undefined;
  } catch {
    unsavedQuery = serialized;
    unsavedTags = labels;
  }
}

// 仅单标签删除使用。普通偏好读取会吞错，写入也可能只更新内存，均不能用来证明已落盘。
// 以已恢复的当前现场核对两项原文。暂存失败只回退本次改动，明确拒绝也不能覆盖新现场。
export class TagFilterRestoreError extends Error {}
export function stageTagRemoval(
  query: LibraryQuery,
  tags: TagDto[],
  target: TagDto,
) {
  const { id } = target;
  if (isFrozen() || unsavedQuery !== undefined || unsavedTags !== undefined)
    throw new Error("本库筛选尚未保存");
  const keys = [prefKey("libraryQuery"), prefKey("libraryTagLabels")];
  const read = () => {
    if (isFrozen() || keys[0] !== prefKey("libraryQuery"))
      throw new Error("窗口已失效");
    return keys.map((key) => localStorage.getItem(key));
  };
  const original = read();
  const saved: Partial<LibraryQuery> = { ...query };
  delete saved.expandAliases;
  delete saved.randomSeed;
  const selected = new Set([...query.includeTags, ...query.excludeTags]);
  const labels = tags.filter((tag) => selected.has(tag.id));
  if (
    new Set(labels.map((tag) => tag.id)).size !== selected.size ||
    labels.length !== selected.size ||
    labels.some(
      (tag) =>
        tag.id === id &&
        (tag.name !== target.name || tag.namespace !== target.namespace),
    )
  )
    throw new Error("筛选标签待核实");
  const encode = (values: Partial<LibraryQuery>) =>
    JSON.stringify({ ...values, ratingVersion: 2 });
  const same = (first: (string | null)[], second: (string | null)[]) =>
    first.every((value, i) => value === second[i]);
  if (
    !same(original, [encode(saved), JSON.stringify(labels)]) &&
    !(
      query === defaultLibraryQuery && original.every((value) => value === null)
    )
  )
    throw new Error("本库筛选已变化");
  if (!same(read(), original)) throw new Error("无法核实本库筛选");
  if (!selected.has(id)) return () => {};
  const staged = [
    encode({
      ...saved,
      includeTags: query.includeTags.filter((v) => v !== id),
      excludeTags: query.excludeTags.filter((v) => v !== id),
    }),
    JSON.stringify(labels.filter((tag) => tag.id !== id)),
  ];
  function restore(expected: (string | null)[]) {
    if (isFrozen() || !same(read(), expected))
      throw new Error("无法核实暂存筛选");
    let failed = false;
    for (const [index, key] of keys.entries()) {
      if (expected[index] === original[index]) continue;
      try {
        localStorage.setItem(key, original[index]!);
      } catch {
        failed = true;
      }
    }
    if (!same(read(), original) || failed) throw new Error("原筛选未完全恢复");
  }
  const written = [...original];
  try {
    for (const [index, key] of keys.entries()) {
      localStorage.setItem(key, staged[index]);
      written[index] = staged[index];
    }
    if (!same(read(), staged)) throw new Error("暂存验证失败");
  } catch (error) {
    try {
      restore(written);
    } catch {
      throw new TagFilterRestoreError("原筛选可能未完全恢复，请核对本库筛选。");
    }
    throw error;
  }
  return () => restore(staged);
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
  if (isFrozen()) return;
  try {
    const key = prefKey("reader.copyDir");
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
    if (isFrozen() || !validSeconds(value)) return;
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
  if (isFrozen()) return;
  try {
    const context = desktop().context;
    if (context)
      localStorage.removeItem(
        libraryPrefix() + "scene." + context.dataGeneration,
      );
    for (const key of [...libraryNames.map(prefKey), ...ruleKeys()])
      localStorage.removeItem(key);
  } catch {
    // 存储不可用时仍清空会话内的偏好值。
  }
  for (const name of unsaved.keys())
    if (isLibraryName(name)) unsaved.delete(name);
  unsavedQuery = unsavedTags = unsavedColumns = undefined;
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

// 登记主题可在本窗口被修改，启动快照保持不可变。
let registeredTheme: string | null | undefined;
export function setRegisteredTheme(theme: string | null) {
  registeredTheme = theme;
  listeners.forEach((listener) => listener());
}

export function readUiPref<K extends PrefName>(name: K): PrefValue<K> {
  const fallback = uiPrefValues[name][0];
  try {
    const value = unsaved.get(name) ?? localStorage.getItem(prefKey(name));
    if (isPrefValue(name, value)) return value;
    if (name === "theme") {
      const theme =
        registeredTheme === undefined ? desktop().theme : registeredTheme;
      if (isPrefValue(name, theme)) return theme;
    }
    if (hasDefault(name)) {
      const shared = localStorage.getItem(prefix + "default." + name);
      if (isPrefValue(name, shared)) return shared;
    }
    return fallback;
  } catch {
    const value = unsaved.get(name) ?? null;
    return isPrefValue(name, value) ? value : fallback;
  }
}

export function writeUiPref<K extends PrefName>(name: K, value: PrefValue<K>) {
  if (isFrozen()) return;
  try {
    localStorage.setItem(prefKey(name), value);
    unsaved.delete(name);
  } catch {
    // 存储不可用时，同一页面里的控件仍共享偏好。
    unsaved.set(name, value);
  }
  listeners.forEach((listener) => listener());
}

// 管理入口可显式修改全局默认值或取消某个本库覆盖。普通控件只修改当前库。
export function writeUiDefault<K extends InheritedName>(
  name: K,
  value: PrefValue<K>,
) {
  if (isFrozen()) return;
  localStorage.setItem(prefix + "default." + name, value);
  listeners.forEach((listener) => listener());
}

export function clearUiOverride(name: InheritedName) {
  if (isFrozen()) return;
  localStorage.removeItem(prefKey(name));
  unsaved.delete(name);
  listeners.forEach((listener) => listener());
}

export function useUiPref<K extends PrefName>(name: K) {
  const value = useSyncExternalStore(subscribe, () => readUiPref(name));
  return [value, (next: PrefValue<K>) => writeUiPref(name, next)] as const;
}
