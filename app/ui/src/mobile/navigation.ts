import { createContext, useContext, useLayoutEffect, useState } from "react";
import type { Cursor, Filters, Identity, Series } from "./api";
import type { Target } from "./shared";

export type SegmentIndex = 0 | 1 | 2;
export type SegmentState = {
  sort?: string;
  desc?: boolean;
  query?: string;
  offset?: number;
  top?: number;
  anchor?: { id: number; offset: number; index: number };
};

export type Page = {
  tab: number;
  segment?: number;
  segmentStates?: Partial<Record<SegmentIndex, SegmentState>>;
  series?: Series;
  filter?: Pick<Filters, "includeTags" | "collectionId"> & { label?: string };
  detail?: number;
  author?: { id: number; name: string };
  version?: number;
  panel?: boolean;
  reader?: Target;
  top?: number;
  anchor?: { id: number; offset: number; index: number };
  filters?: Filters;
  query?: string;
  seriesQuery?: string;
  searching?: boolean;
  list?: boolean;
  seed?: number;
  sort?: string;
  desc?: boolean;
  category?: string;
  settingsQuery?: string;
  cursors?: Cursor[];
  offset?: number;
};
function num(n: unknown, min = 0): n is number {
  return typeof n === "number" && Number.isSafeInteger(n) && n >= min;
}
function id(n: unknown): n is number {
  return num(n, 1);
}
function label(s: unknown) {
  return typeof s === "string" &&
    s.length <= 256 &&
    !Array.from(s).some((c) => c.charCodeAt(0) < 32) &&
    !/[/\\]|(?:pair|token|password|pin|authorization|session)\s*[=:]|bearer\s|[a-z0-9_-]{43,}/i.test(
      s,
    )
    ? s
    : "";
}
function tags(t: unknown) {
  return Array.isArray(t) && t.length <= 256 && t.every(id) ? t : undefined;
}
function choice<T extends string>(x: unknown, values: readonly T[]) {
  return values.find((v) => x === v);
}
const sorts = [
  "added",
  "title",
  "rating",
  "last_read",
  "page_count",
  "random",
] as const;
function bool(b: unknown) {
  return typeof b === "boolean" ? b : undefined;
}
function clean(f: Filters): Filters {
  return {
    sort: choice(f.sort, sorts),
    desc: bool(f.desc),
    includeTags: tags(f.includeTags),
    excludeTags: tags(f.excludeTags),
    ratingMin: num(f.ratingMin) ? f.ratingMin : undefined,
    ratingMax: num(f.ratingMax) ? f.ratingMax : undefined,
    unrated: bool(f.unrated),
    expandAliases: bool(f.expandAliases),
    collectionId: id(f.collectionId) ? f.collectionId : undefined,
    seriesId: id(f.seriesId) ? f.seriesId : undefined,
    kind: choice(f.kind, ["", "comic", "audio", "novel", "video", "game"]),
    status: choice(f.status, ["ok", "all", "missing"] as const),
  };
}
function cleanAnchor(anchor: Page["anchor"]): Page["anchor"] {
  return anchor &&
    id(anchor.id) &&
    num(anchor.index) &&
    Number.isFinite(anchor.offset)
    ? {
        id: anchor.id,
        index: anchor.index,
        offset: anchor.offset,
      }
    : undefined;
}
function cleanSegmentState(value: unknown): SegmentState | undefined {
  if (!value || typeof value !== "object") return undefined;
  const raw = value as Record<string, unknown>;
  const out: SegmentState = {};
  const sort = choice(raw.sort, sorts);
  if (sort !== undefined) out.sort = sort;
  const desc = bool(raw.desc);
  if (desc !== undefined) out.desc = desc;
  if (raw.query) {
    const q = label(raw.query);
    if (q) out.query = q;
  }
  if (num(raw.offset)) out.offset = raw.offset;
  if (Number.isFinite(raw.top)) out.top = raw.top as number;
  const anchor = cleanAnchor(raw.anchor as Page["anchor"]);
  if (anchor) out.anchor = anchor;
  return Object.keys(out).length ? out : undefined;
}
// 读写都按白名单重建，不展开历史、书签或配对响应。
function snapshot(p: Page): Page {
  if (!p || !num(p.tab) || p.tab > 3) throw Error("无效页面");
  const out: Page = { tab: p.tab };
  if (id(p.detail)) out.detail = p.detail;
  else if (p.author && id(p.author.id))
    out.author = { id: p.author.id, name: label(p.author.name) };
  if (num(p.segment) && p.segment < 3) out.segment = p.segment;
  if (p.segmentStates && typeof p.segmentStates === "object") {
    const cleaned: Partial<Record<SegmentIndex, SegmentState>> = {};
    for (const seg of [0, 1, 2] as const) {
      const entry = cleanSegmentState(p.segmentStates[seg]);
      if (entry) cleaned[seg] = entry;
    }
    if (Object.keys(cleaned).length) out.segmentStates = cleaned;
  }
  if (p.series && id(p.series.seriesId))
    out.series = {
      seriesId: p.series.seriesId,
      name: label(p.series.name),
      workCount: 0,
    };
  if (p.filter)
    out.filter = {
      collectionId: id(p.filter.collectionId)
        ? p.filter.collectionId
        : undefined,
      includeTags: tags(p.filter.includeTags),
      label: label(p.filter.label),
    };
  if (p.filters) out.filters = clean(p.filters);
  if (id(p.version)) out.version = p.version;
  if (p.reader && id(p.reader.workId)) {
    const { workId, editionId, page } = p.reader;
    out.reader = {
      workId,
      editionId: id(editionId) ? editionId : undefined,
      page: num(page) ? page : undefined,
    };
  } else if (p.panel === true) out.panel = true;
  const anchor = cleanAnchor(p.anchor);
  if (anchor) out.anchor = anchor;
  if (Number.isFinite(p.top)) out.top = p.top;
  if (num(p.seed)) out.seed = p.seed;
  if (num(p.offset)) out.offset = p.offset;
  if (Array.isArray(p.cursors))
    out.cursors = p.cursors
      .filter((c) => id(c?.id) && num(c.endedAt))
      .map(({ id, endedAt }) => ({ id, endedAt }));
  out.sort = choice(p.sort, sorts);
  out.desc = bool(p.desc);
  out.searching = bool(p.searching);
  out.list = bool(p.list);
  if (p.query) out.query = label(p.query);
  if (p.seriesQuery) out.seriesQuery = label(p.seriesQuery);
  if (p.category) out.category = label(p.category);
  if (p.settingsQuery) out.settingsQuery = label(p.settingsQuery);
  return out;
}
export function scope({
  serverId,
  userId,
  role,
}: Identity & { serverId: string }) {
  return typeof serverId === "string" &&
    /^[\w.-]{1,128}$/.test(serverId) &&
    id(userId) &&
    (role === "admin" || role === "reader")
    ? "benzi.nav.1:" + JSON.stringify([location.origin, serverId, userId, role])
    : undefined;
}
export function isShelf(page: Page) {
  return page.tab === 0 && !page.author && page.detail === undefined;
}

const limit = 40;
export class Navigation {
  private key?: string;
  private epoch = 0;
  session = () => this.epoch;
  private pages: Page[] = [{ tab: 0 }];
  // 只给本会话到过的书架分配挂载键。历史栈截短时，保留页的键不随下标变化。
  private readonly shelves = new Map<Page, number>();
  private nextShelf = 0;
  liveShelves = () => Array.from(this.shelves);
  shelfKey = (page: Page) => this.shelves.get(page);
  invalidateShelves(keep?: Page) {
    for (const page of this.shelves.keys()) {
      if (page !== keep) this.shelves.delete(page);
    }
    this.publish([...this.pages]);
  }
  private listeners = new Set<() => void>();
  private beforeNavigate?: (current: Page) => void;
  setBeforeNavigate(fn?: (current: Page) => void) {
    this.beforeNavigate = fn;
    return () => {
      if (this.beforeNavigate === fn) this.beforeNavigate = undefined;
    };
  }
  private captureCurrent() {
    const current = this.pages.at(-1);
    if (current) this.beforeNavigate?.(current);
  }
  subscribe = (fn: () => void) => {
    this.listeners.add(fn);
    return () => {
      this.listeners.delete(fn);
    };
  };
  stack = () => this.pages;
  save = () => {
    try {
      if (this.key)
        localStorage.setItem(
          this.key,
          JSON.stringify(this.pages.map(snapshot)),
        );
    } catch {
      /* 存储受限时保留内存返回 */
    }
  };
  private publish(pages: Page[]) {
    // 主书架之外最多保留最近一层筛选书架，其余历史页沿用锚点恢复。
    const current = pages.at(-1)!;
    for (const page of this.shelves.keys()) {
      if (
        !pages.includes(page) ||
        (isShelf(current) &&
          current !== pages[0] &&
          page !== pages[0] &&
          page !== current)
      )
        this.shelves.delete(page);
    }
    if (isShelf(current) && !this.shelves.has(current))
      this.shelves.set(current, ++this.nextShelf);
    this.pages = pages;
    this.save();
    this.listeners.forEach((fn) => fn());
  }
  start(key?: string) {
    this.epoch++;
    this.key = key;
    let pages: Page[] = [];
    try {
      const data: unknown =
        key && JSON.parse(localStorage.getItem(key) ?? "null");
      if (
        Array.isArray(data) &&
        data.length <= limit &&
        data[0]?.tab === 0 &&
        !data[0]?.detail &&
        !data[0]?.author
      )
        pages = data.map(snapshot);
    } catch {
      /* 无效快照回到书架 */
    }
    this.publish(pages.length ? pages : [{ tab: 0 }]);
  }
  logout() {
    try {
      if (this.key) localStorage.removeItem(this.key);
    } catch {
      /* 存储不可用 */
    }
    this.start();
  }
  home() {
    this.captureCurrent();
    this.publish([this.pages[0]]);
  }
  remember<K extends keyof Page>(page: Page, key: K, value: Page[K]) {
    if (
      page[key] !== undefined &&
      [
        "filters",
        "query",
        "seriesQuery",
        "sort",
        "desc",
        "offset",
        "cursors",
      ].includes(key)
    ) {
      page.anchor = undefined;
      page.top = 0;
    }
    page[key] = value;
    this.save();
  }
  matches(key?: string) {
    return this.key === key;
  }
  push(page: Page) {
    this.captureCurrent();
    const pages =
      this.pages.length < limit
        ? this.pages
        : [this.pages[0], ...this.pages.slice(2)];
    this.publish([...pages, page]);
  }
  update(patch: Partial<Page>) {
    this.captureCurrent();
    Object.assign(this.pages.at(-1)!, patch);
    this.publish([...this.pages]);
  }
  pop = () => {
    if (this.pages.length === 1) return false;
    this.captureCurrent();
    this.publish(this.pages.slice(0, -1));
    return true;
  };
}
export const Route = createContext<{ nav: Navigation; page: Page } | null>(
  null,
);
// 每个历史项独立拥有组件状态，隐藏的书架不能覆盖当前详情。
export function usePageValue<K extends keyof Page, T extends Page[K]>(
  key: K,
  initial: T | (() => T),
) {
  const route = useContext(Route);
  const state = useState<T>(
    () =>
      (route?.page[key] as T) ??
      (typeof initial === "function" ? initial() : initial),
  );
  const [value] = state;
  useLayoutEffect(() => {
    if (!route || route.page[key] === value) return;
    route.nav.remember(route.page, key, value);
  }, [route, key, value]);
  return state;
}
