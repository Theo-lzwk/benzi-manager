import { LibraryTrigger } from "./MobileLibraries";
import { BackButton, Cover, PageHeader } from "./MobileParts";
import { flushSync } from "react-dom";
import { usePosture } from "./posture";

import { IconButton, Glyph } from "./Icon";
import type { Detail } from "./api";
import { useColumns, useListSize } from "./useColumns";
import { usePinchScale } from "./usePinchScale";
import { PullRefreshIndicator, usePullToRefresh } from "./usePullToRefresh";
import {
  memo,
  startTransition,
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  useEffect,
} from "react";
import {
  More,
  MenuRow,
  Search,
  Choice,
  useModalDialog,
  useBackLayer,
  Resource,
  Title,
  useMobile,
} from "./shared";
import { usePageValue, Route, type Page } from "./navigation";
import { capture, measureShelfHeading, restore } from "./scrollAnchor";
import { useLibraryRefresh } from "./useLibraryRefresh";
import { useContext } from "react";
import { ApiError, type Card, type Filters } from "./api";
import { Heart } from "../components/Rating";
import { MobileSortMenu, type MobileSortOption } from "./MobileSortMenu";
import { buildMobileFilterChips, clearMobileFilters } from "./filterChips";
import { groupTags, kinds, mediaName, tagLabel } from "./tags";
const sorts = {
  added: "入库时间",
  title: "标题",
  rating: "评分",
  last_read: "最近阅读",
  page_count: "页数",
  random: "随机",
} as const;
type MobileSortKey = keyof typeof sorts;
const sortOptions: readonly MobileSortOption<MobileSortKey>[] = (
  Object.entries(sorts) as [MobileSortKey, string][]
).map(([value, label]) => ({ value, label }));
const noopRefresh = () => {};
export function RefreshBanner({
  refresh,
}: {
  refresh: Pick<
    ReturnType<typeof useLibraryRefresh>,
    | "success"
    | "notice"
    | "noticeKind"
    | "recheckLabel"
    | "busy"
    | "recheck"
    | "dismiss"
  >;
}) {
  if (!refresh.notice) return null;
  if (refresh.busy || refresh.success)
    return (
      <div role="status" className="refreshIndicator" data-busy={refresh.busy}>
        <Glyph icon={refresh.busy ? "刷新" : "勾选"} />
        <span>{refresh.notice}</span>
      </div>
    );
  return (
    <div
      className="refreshBanner"
      role={refresh.noticeKind === "alert" ? "alert" : "status"}
    >
      <span className="refreshBannerText">{refresh.notice}</span>
      {refresh.recheckLabel && (
        <button
          type="button"
          className="refreshBannerAction"
          onClick={() => void refresh.recheck()}
        >
          {refresh.recheckLabel}
        </button>
      )}
      <IconButton icon="关闭" label="关闭提示" onClick={refresh.dismiss} />
    </div>
  );
}
function Drawer({
  value,
  closing,
  knownTags,
  rememberTags,
  done,
}: {
  closing: boolean;
  value: Filters;
  knownTags: ReadonlyMap<number, string>;
  rememberTags: (
    tags: readonly { id: number; namespace: string; name: string }[],
  ) => void;
  done: (f?: Filters) => void;
}) {
  const { api } = useMobile();
  const [query, setQuery] = useState("");
  const [namespace, select] = useState("");
  const [draft, set] = useState(value);
  const dialog = useModalDialog(true);
  const patch = (p: Filters) => set((prev) => ({ ...prev, ...p }));
  const invalidRange =
    draft.ratingMin != null &&
    draft.ratingMax != null &&
    draft.ratingMin > draft.ratingMax;
  const facets = { ...draft, includeTags: undefined, excludeTags: undefined };
  const chips = buildMobileFilterChips(draft, knownTags);
  async function loadTags() {
    if (invalidRange) return [];
    const lookup = async () =>
      (await api.listTags({ q: query })).items.map((t) => ({
        ...t,
        count: t.workCount,
      }));
    let loaded: {
      id: number;
      namespace: string;
      name: string;
      count: number;
    }[];
    try {
      const { tags } = await api.getFacets(facets);
      if (!Array.isArray(tags)) {
        loaded = await lookup();
      } else if (!query) {
        loaded = tags;
      } else {
        // 聚合每组只给前 30 个；搜索时补充长尾标签。
        const extra = await lookup().catch(() => []);
        const known = new Set(tags.map((t) => t.id));
        loaded = [...tags, ...extra.filter((t) => !known.has(t.id))];
      }
    } catch {
      loaded = await lookup();
    }
    rememberTags(loaded);
    return loaded;
  }
  function toggle(id: number, k: "includeTags" | "excludeTags") {
    const other = k === "includeTags" ? "excludeTags" : "includeTags";
    set((prev) => {
      const list = prev[k] ?? [];
      const nextMain = list.includes(id)
        ? list.filter((i) => i !== id)
        : [...list, id];
      const nextOther = prev[other]?.filter((i) => i !== id);
      return {
        ...prev,
        [k]: nextMain.length ? nextMain : undefined,
        [other]: nextOther?.length ? nextOther : undefined,
      };
    });
  }
  return (
    <dialog
      ref={dialog}
      aria-label="筛选"
      data-closing={closing}
      inert={closing}
      className="shade scrim shelfDialog"
      onCancel={(e) => {
        e.preventDefault();
        done();
      }}
      onClick={(e) => {
        if (e.target === e.currentTarget) done();
      }}
    >
      <aside className="drawer">
        <div className="line">
          <button type="button" onClick={() => done()}>
            取消
          </button>
          <button
            type="button"
            onClick={() => set((prev) => clearMobileFilters(prev, value.q))}
          >
            <Glyph icon="清除" />
            清空筛选
          </button>
          <button
            type="button"
            className="primary"
            disabled={invalidRange}
            onClick={() => done(draft)}
          >
            应用
          </button>
        </div>
        {chips.length > 0 && (
          <div
            className="drawerActiveFilters"
            role="group"
            aria-label="已选条件"
          >
            {chips.map((chip) => (
              <span
                key={chip.key}
                className="drawerFilterChip"
                data-kind={chip.kind}
                title={chip.label}
              >
                <span className="drawerFilterChipText">{chip.label}</span>
                <button
                  type="button"
                  className="drawerFilterChipRemove"
                  aria-label={chip.removeLabel}
                  title={chip.removeLabel}
                  onClick={() => set((prev) => chip.remove(prev))}
                >
                  <Glyph icon="关闭" />
                </button>
              </span>
            ))}
          </div>
        )}
        <div className="drawerBody options">
          <Choice
            label="媒体类型"
            value={draft.kind ?? ""}
            options={kinds}
            change={(kind) => patch({ kind: kind || undefined })}
          />
          <label>
            <input
              type="checkbox"
              checked={(draft.status ?? "ok") === "ok"}
              onChange={(e) =>
                patch({ status: e.target.checked ? undefined : "all" })
              }
            />
            仅看可用
          </label>
          <label>
            <input
              type="checkbox"
              checked={!!draft.unrated}
              onChange={(e) =>
                patch({
                  unrated: e.target.checked ? true : undefined,
                  ratingMin: undefined,
                  ratingMax: undefined,
                })
              }
            />
            未评分
          </label>
          <div className="line">
            {(["ratingMin", "ratingMax"] as const).map((k, i) => (
              <label key={k}>
                {i ? "最高分" : "最低分"}
                <input
                  type="number"
                  disabled={draft.unrated}
                  min="1"
                  max="10"
                  step="1"
                  value={draft[k] == null ? "" : draft[k]}
                  onChange={(e) =>
                    patch({
                      [k]:
                        e.target.value === ""
                          ? undefined
                          : Math.round(
                              Math.min(10, Math.max(1, +e.target.value)),
                            ),
                    })
                  }
                />
              </label>
            ))}
          </div>
          {invalidRange && <p role="alert">最低分不能高于最高分</p>}
          <Search label="搜索 Tag" apply={setQuery} />
          <Resource key={JSON.stringify([facets, query])} load={loadTags}>
            {(data) => {
              const groups = groupTags(
                data.filter((t) => t.count > 0),
                query,
              );
              const current =
                groups.find(([name]) => name === namespace) ?? groups[0];
              return current ? (
                <>
                  <div>
                    {groups.map(([name]) => (
                      <button
                        key={name}
                        className="chip"
                        aria-pressed={current[0] === name}
                        onClick={() => select(name)}
                      >
                        {name}
                      </button>
                    ))}
                  </div>
                  {current[1].map((t) => (
                    <div className="line tagRow" key={t.id}>
                      <span>
                        {tagLabel(t)} · {t.count}
                      </span>
                      {(["includeTags", "excludeTags"] as const).map((k, i) => (
                        <button
                          key={k}
                          aria-pressed={!!draft[k]?.includes(t.id)}
                          onClick={() => toggle(t.id, k)}
                        >
                          {i ? "排除" : "包含"}
                        </button>
                      ))}
                    </div>
                  ))}
                </>
              ) : (
                <p>暂无匹配的 Tag</p>
              );
            }}
          </Resource>
        </div>
      </aside>
    </dialog>
  );
}
export function LibraryView({
  initial,
  hidden,
  clear,
  detail,
}: {
  hidden?: boolean;
  initial: Filters & { label?: string };
  clear: () => void;
  detail: (id: number, card: Card, sync: (work: Detail) => void) => void;
}) {
  const { label, ...params } = initial;
  const [filters, set] = usePageValue<"filters", Filters>("filters", params);
  const [q, search] = usePageValue<"query", string>("query", "");
  const [searchKey, resetSearch] = useState(0);
  const [drawer, show] = useState(false);
  const [closing, leave] = useState(false);
  const [drawerKey, setDrawerKey] = useState(0);
  const [knownTags, setKnownTags] = useState<Map<number, string>>(() => {
    const initialMap = new Map<number, string>();
    if (label && params.includeTags?.length === 1) {
      initialMap.set(params.includeTags[0], label);
    }
    return initialMap;
  });
  const rememberTags = useCallback(
    (tags: readonly { id: number; namespace: string; name: string }[]) => {
      if (!tags.length) return;
      setKnownTags((prev) => {
        let changed = false;
        let next = prev;
        for (const tag of tags) {
          const text = tagLabel(tag);
          if (!text || next.get(tag.id) === text) continue;
          if (!changed) {
            next = new Map(prev);
            changed = true;
          }
          next.set(tag.id, text);
        }
        return next;
      });
    },
    [],
  );
  function openDrawer() {
    leave(false);
    setDrawerKey((k) => k + 1);
    show(true);
  }
  function closeDrawer() {
    leave(true);
  }
  useEffect(() => {
    if (!closing) return;
    const timer = window.setTimeout(() => {
      show(false);
      leave(false);
    }, 220);
    return () => window.clearTimeout(timer);
  }, [closing]);
  const compact = usePosture() === "outer-portrait";
  const [searching, overlay] = usePageValue<"searching", boolean>(
    "searching",
    false,
  );
  const surface = useRef<HTMLDivElement>(null);
  const [total, count] = useState<number>();
  useLayoutEffect(() => {
    const main = surface.current?.closest("main[data-home-shelf]");
    const heading = surface.current?.querySelector("h1");
    if (hidden || searching || !(main instanceof HTMLElement) || !heading)
      return;
    const measure = () => measureShelfHeading(main, heading);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(heading);
    return () => observer.disconnect();
  }, [compact, hidden, searching]);
  useLayoutEffect(() => {
    const node = surface.current;
    if (!node) return;
    if (!searching) {
      node.scrollTop = 0;
      node.removeAttribute("data-scrolled");
    } else if (node.scrollTop > 0) {
      node.dataset.scrolled = "true";
    } else {
      node.removeAttribute("data-scrolled");
    }
  }, [searching]);
  function closeSearch() {
    if (surface.current) {
      surface.current.scrollTop = 0;
      surface.current.removeAttribute("data-scrolled");
    }
    overlay(false);
    search("");
    resetSearch((n) => n + 1);
  }
  useBackLayer(
    "drawer",
    hidden
      ? undefined
      : drawer
        ? closeDrawer
        : searching
          ? closeSearch
          : undefined,
  );
  const [seed] = usePageValue("seed", () =>
    Math.floor(Math.random() * 10000000),
  );
  const [list, layout] = usePageValue<"list", boolean>("list", false);
  const { api, identity, clean, settings, update } = useMobile();
  const route = useContext(Route);
  const [multi, select] = useState(false);
  const [revision, refresh] = useState(0);
  const [message, notify] = useState("");
  const fullRefreshRef = useRef(0);
  const [fullRefreshToken, setFullRefreshToken] = useState(0);
  const requestListReload = useCallback(() => {
    const nextToken = ++fullRefreshRef.current;
    setFullRefreshToken(nextToken);
    return nextToken;
  }, []);
  const invalidateOtherShelves = useCallback(() => {
    if (route) route.nav.invalidateShelves(route.page);
  }, [route]);
  const allowServerScan = !(
    params.collectionId != null ||
    params.seriesId != null ||
    params.includeTags?.length ||
    filters.collectionId != null ||
    filters.seriesId != null
  );
  const libraryRefresh = useLibraryRefresh({
    api,
    identity,
    hidden,
    allowScan: allowServerScan,
    session: route?.nav.session(),
    onInvalidateOthers: allowServerScan ? invalidateOtherShelves : undefined,
    onRequestListReload: requestListReload,
  });
  useBackLayer(
    "library",
    hidden
      ? undefined
      : multi
        ? () => select(false)
        : q || JSON.stringify(filters) !== JSON.stringify(params)
          ? () => {
              set(params);
              search("");
              resetSearch((n) => n + 1);
            }
          : undefined,
  );
  const hasActiveFilter = Boolean(
    filters.kind ||
    (filters.status && filters.status !== "ok") ||
    filters.unrated ||
    filters.ratingMin != null ||
    filters.ratingMax != null ||
    filters.includeTags?.length ||
    filters.excludeTags?.length ||
    filters.collectionId != null ||
    filters.seriesId != null,
  );
  const showLabel =
    label &&
    params.includeTags?.every((id) => filters.includeTags?.includes(id)) !==
      false;
  const request = {
    ...filters,
    q,
    limit: 40,
    randomSeed:
      filters.sort === "random" ? (filters.randomSeed ?? seed) : undefined,
  };
  return (
    <>
      <div ref={surface} className={searching ? "searchLayer" : "shelfSurface"}>
        {!searching && (
          <h1>
            <span className="shelfHeadingText">
              <LibraryTrigger fallback="书架" />{" "}
              {total != null && <small>共 {total} 本</small>}
            </span>
            {compact ? (
              <IconButton
                icon="搜索"
                onClick={() => {
                  flushSync(() => overlay(true));
                  if (surface.current) {
                    surface.current.scrollTop = 0;
                    surface.current.removeAttribute("data-scrolled");
                    surface.current.querySelector("input")?.focus();
                  }
                }}
              />
            ) : (
              <Search
                key={searchKey}
                label="搜索作品"
                initial={q}
                paused={hidden}
                apply={search}
              />
            )}
          </h1>
        )}
        <div className="line tools">
          {searching ? (
            <>
              <BackButton label="关闭搜索" onClick={closeSearch} />
              <Search
                key={searchKey}
                label="搜索作品"
                initial={q}
                paused={hidden}
                apply={search}
              />
            </>
          ) : (
            <div className="actions">
              <MobileSortMenu
                label="排序"
                value={(filters.sort ?? "added") as MobileSortKey}
                options={sortOptions}
                active={!hidden}
                onChange={(sort) =>
                  set(
                    sort === "random"
                      ? { ...filters, sort }
                      : { ...filters, sort, randomSeed: undefined },
                  )
                }
              />
              <IconButton
                icon={filters.desc === false ? "升序" : "降序"}
                aria-label="切换顺序"
                onClick={() =>
                  set({ ...filters, desc: filters.desc === false })
                }
              />
              <IconButton
                icon="筛选"
                data-active={hasActiveFilter || undefined}
                onClick={openDrawer}
              />
              <IconButton
                icon={list ? "宫格" : "列表"}
                onClick={() => layout(!list)}
              />
              {!hidden && (
                <More
                  top={
                    <MenuRow
                      icon="刷新"
                      disabled={libraryRefresh.busy}
                      title={libraryRefresh.menuDescription}
                      aria-description={libraryRefresh.menuDescription}
                      onClick={() => void libraryRefresh.trigger()}
                    >
                      {libraryRefresh.menuLabel}
                    </MenuRow>
                  }
                >
                  {identity?.role === "admin" && (
                    <MenuRow
                      icon="多选"
                      aria-pressed={multi}
                      onClick={() => select(!multi)}
                    />
                  )}
                  <MenuRow
                    icon="片假名注音"
                    aria-pressed={settings.gloss}
                    onClick={() => update({ gloss: !settings.gloss })}
                  />
                </More>
              )}
            </div>
          )}
        </div>
        {showLabel && <button onClick={clear}>{label} ×</button>}
        <RefreshBanner refresh={libraryRefresh} />
        {message && <p>{message}</p>}
        {drawer && !hidden && (
          <Drawer
            key={drawerKey}
            closing={closing}
            value={{ ...filters, q }}
            knownTags={knownTags}
            rememberTags={rememberTags}
            done={(f) => {
              if (f) {
                const next = Object.fromEntries(
                  Object.entries(f).filter(
                    ([k, v]) => k !== "q" && v !== undefined,
                  ),
                ) as Filters;
                set(next);
              }
              closeDrawer();
            }}
          />
        )}

        <Shelf
          view={request.collectionId != null ? "collectionBooks" : "shelf"}
          key={JSON.stringify(request)}
          hidden={hidden}
          revision={revision}
          fullRefreshToken={fullRefreshToken}
          onRefreshSettled={libraryRefresh.onListSettled}
          onPullRefresh={libraryRefresh.trigger}
          pullRefreshing={libraryRefresh.busy}
          pullRefreshingLabel={
            libraryRefresh.phase === "scanning" ? "扫描中…" : "正在刷新…"
          }
          request={request}
          reportTotal={count}
          list={list}
          clean={clean}
          multi={multi}
          select={select}
          detail={detail}
          reload={(msg) => {
            notify(msg);
            select(false);
            refresh((n) => n + 1);
          }}
        />
      </div>
    </>
  );
}
function Shelf({
  view = "shelf",
  hidden,
  revision,
  fullRefreshToken = 0,
  onRefreshSettled,
  onPullRefresh,
  pullRefreshing,
  pullRefreshingLabel,
  reportTotal,
  request,
  list,
  clean,
  multi,
  select,
  detail,
  reload,
}: {
  view?: "shelf" | "author" | "collectionBooks";
  hidden?: boolean;
  revision: number;
  fullRefreshToken?: number;
  onRefreshSettled?: (token: number, ok: boolean) => void;
  onPullRefresh?: () => void | Promise<unknown>;
  pullRefreshing?: boolean;
  pullRefreshingLabel?: string;
  reportTotal: (total: number) => void;
  request: Filters;
  list: boolean;
  clean: boolean;
  multi: boolean;
  select?: (v: boolean) => void;
  detail: (id: number, card: Card, sync: (work: Detail) => void) => void;
  reload: (msg: string) => void;
}) {
  const { api, identity, settings } = useMobile();
  const grid = useColumns(view, { enabled: false });
  const density = useListSize(view, { enabled: false });
  const pinchRef = usePinchScale({
    enabled: !hidden,
    value: list ? density.listSize : grid.columns,
    min: list ? density.min : grid.min,
    max: list ? density.max : grid.max,
    direction: list ? "increaseOnSpread" : "decreaseOnSpread",
    onChange: list ? density.setListSize : grid.setColumns,
  });
  const {
    pullRef,
    phase: pullPhase,
    distance: pullDistance,
  } = usePullToRefresh({
    enabled: !hidden && !!onPullRefresh,
    refreshing: pullRefreshing,
    onRefresh: onPullRefresh ?? noopRefresh,
  });
  const gestureAreaRef = useCallback(
    (el: HTMLElement | null) => {
      pinchRef(el);
      pullRef(el);
    },
    [pinchRef, pullRef],
  );
  const [query] = useState(request);
  const [books, append] = useState<Card[]>([]);
  const [total, count] = useState<number>();
  const [received, setReceived] = useState(0);
  const [offset, next] = useState(0);
  const [error, report] = useState("");
  const [retry, again] = useState(0);
  const end = useRef<HTMLParagraphElement>(null);
  const [chosen, choose] = useState<Card[]>([]);
  const admin = identity?.role === "admin" && !!select;
  if (!multi && chosen.length) choose([]);
  const synced = useRef(revision);
  const syncedFullRefresh = useRef(fullRefreshToken);
  const [renderedToken, setRenderedToken] = useState(0);
  const onRefreshSettledRef = useRef(onRefreshSettled);
  useEffect(() => {
    onRefreshSettledRef.current = onRefreshSettled;
  }, [onRefreshSettled]);
  useLayoutEffect(() => {
    if (renderedToken) onRefreshSettledRef.current?.(renderedToken, true);
  }, [renderedToken]);
  const pendingAnchor = useRef<{
    root: HTMLElement;
    snapshot: Page;
    scrollTop: number;
  } | null>(null);
  useLayoutEffect(() => {
    const saved = pendingAnchor.current;
    if (!saved) return;
    pendingAnchor.current = null;
    if (
      !saved.root.isConnected ||
      Math.abs(saved.root.scrollTop - saved.scrollTop) >= 2
    ) {
      return;
    }
    restore(saved.root, saved.snapshot);
  }, [books]);
  const [ratingRevision, refreshRating] = useState(0);
  const syncedRating = useRef(ratingRevision);
  // 后台只记失效，回到书架时合并刷新。普通切换不取消或重发在途分页。
  const background = useRef(hidden);
  const deferred = useRef(false);
  useLayoutEffect(() => {
    background.current = hidden;
    if (!hidden && deferred.current) {
      deferred.current = false;
      again((n) => n + 1);
    }
  }, [hidden]);
  useEffect(
    () => api.onRatingChanged?.(() => refreshRating((n) => n + 1)),
    [api],
  );
  const refreshFrom = useRef(0);
  useEffect(() => {
    if (background.current) {
      deferred.current = true;
      return;
    }
    const controller = new AbortController();
    const { signal } = controller;
    const ratingChanged = syncedRating.current !== ratingRevision;
    const fullRefreshChanged = syncedFullRefresh.current !== fullRefreshToken;
    const replace =
      synced.current !== revision || ratingChanged || fullRefreshChanged;
    const start =
      ratingChanged || fullRefreshChanged
        ? 0
        : replace
          ? refreshFrom.current
          : offset;
    // 保留现有封面和滚动高度，从首个受影响的分页开始更新。
    async function load() {
      if (!replace) return api.listWorks({ ...query, offset }, signal);
      const items: Card[] = [];
      let total: number;
      do {
        if (background.current) {
          deferred.current = true;
          return;
        }
        const page = await api.listWorks(
          { ...query, offset: start + items.length },
          signal,
        );
        total = page.total;
        items.push(...page.items);
        if (!page.items.length) break;
      } while (
        !signal.aborted &&
        start + items.length <= offset &&
        start + items.length < total
      );
      return { items, total };
    }
    load().then(
      (data) => {
        if (signal.aborted || !data) return;
        synced.current = revision;
        syncedRating.current = ratingRevision;
        syncedFullRefresh.current = fullRefreshToken;
        if (fullRefreshChanged) refreshFrom.current = 0;
        report("");
        if (replace) {
          const scrollRoot =
            end.current?.closest<HTMLElement>(".searchLayer, main");
          if (scrollRoot && scrollRoot.scrollTop > 0) {
            const snapshot: Page = { tab: 0 };
            capture(scrollRoot, snapshot);
            if (snapshot.anchor) {
              pendingAnchor.current = {
                root: scrollRoot,
                snapshot,
                scrollTop: scrollRoot.scrollTop,
              };
            }
          }
        }
        startTransition(() => {
          append((prev) => {
            if (replace) prev = prev.slice(0, start);
            const known = new Set(prev.map((w) => w.workId));
            return [
              ...prev,
              ...data.items.filter((w) => {
                if (known.has(w.workId)) return false;
                known.add(w.workId);
                return true;
              }),
            ];
          });
          setReceived(start + data.items.length);
          reportTotal(data.total);
          count(data.items.length ? data.total : start);
          setRenderedToken(fullRefreshToken);
        });
      },
      (e) => {
        if (!signal.aborted) {
          report(e instanceof Error ? e.message : "加载失败");
          onRefreshSettledRef.current?.(fullRefreshToken, false);
        }
      },
    );
    return () => controller.abort();
  }, [
    api,
    query,
    offset,
    retry,
    reportTotal,
    revision,
    ratingRevision,
    fullRefreshToken,
  ]);
  const route = useContext(Route);
  const loading = total === undefined || (offset >= received && offset < total);
  const done = total !== undefined && received >= total;
  useEffect(() => {
    const node = end.current,
      root = node?.closest(".searchLayer, main");
    if (!node || hidden || done || loading || error) return;
    let active = true;
    const more = () => {
      if (active && !node.closest("main[hidden]")) next(received);
    };
    const anchor = route?.page.anchor;
    if (
      anchor &&
      received <= anchor.index + (query.limit ?? 40) &&
      !books.some((b) => b.workId === anchor.id)
    )
      more();
    const check = () => {
      const rect = node.getBoundingClientRect();
      if (rect.height && rect.top <= window.innerHeight + 900) more();
    };
    const observer =
      typeof IntersectionObserver !== "undefined"
        ? new IntersectionObserver(
            (entries) => {
              if (entries.some((e) => e.isIntersecting)) more();
            },
            { root, rootMargin: "900px" },
          )
        : null;
    observer?.observe(node);
    root?.addEventListener("scroll", check);
    window.addEventListener("resize", check);
    check();
    return () => {
      active = false;
      observer?.disconnect();
      root?.removeEventListener("scroll", check);
      window.removeEventListener("resize", check);
    };
  }, [
    received,
    loading,
    done,
    error,
    list,
    clean,
    hidden,
    route,
    books,
    query.limit,
  ]);
  const timer = useRef<number | undefined>(undefined);
  const held = useRef(false);
  const press = useRef({ x: 0, y: 0 });
  const detailRef = useRef(detail);
  const selectRef = useRef(select);
  const multiRef = useRef(multi);
  useEffect(() => {
    detailRef.current = detail;
    selectRef.current = select;
    multiRef.current = multi;
  }, [detail, select, multi]);
  const cancel = useCallback(() => {
    window.clearTimeout(timer.current);
  }, []);
  useLayoutEffect(() => cancel, [cancel, hidden]);
  const toggle = useCallback((w: Card) => {
    choose((prev) =>
      prev.includes(w) ? prev.filter((b) => b !== w) : [...prev, w],
    );
  }, []);
  const startHold = useCallback(
    (w: Card, x: number, y: number, primary: boolean, button: number) => {
      cancel();
      held.current = false;
      press.current = { x, y };
      if (admin && !multiRef.current && primary && button === 0)
        timer.current = window.setTimeout(() => {
          held.current = true;
          selectRef.current?.(true);
          choose([w]);
        }, 450);
    },
    [admin, cancel],
  );
  const moveHold = useCallback(
    (x: number, y: number) => {
      if (Math.hypot(x - press.current.x, y - press.current.y) > 8) cancel();
    },
    [cancel],
  );
  const activateCard = useCallback(
    (w: Card) => {
      if (held.current) {
        held.current = false;
        return;
      }
      if (multiRef.current) toggle(w);
      else
        detailRef.current(w.workId, w, (work) => {
          const edition = work.editions.find((v) => v.id === w.editionId);
          append((prev) =>
            prev.map((book) =>
              book.workId === work.workId
                ? {
                    ...book,
                    ...edition,
                    rating: work.rating,
                    tags: work.tags,
                    title: work.title,
                  }
                : book,
            ),
          );
        });
    },
    [toggle],
  );
  return (
    <>
      <div
        ref={gestureAreaRef}
        className="shelfPinchArea"
        onTouchStartCapture={(e) => {
          if (e.touches.length > 1) {
            cancel();
          }
        }}
      >
        {onPullRefresh && (
          <PullRefreshIndicator
            phase={pullPhase}
            distance={pullDistance}
            refreshingLabel={pullRefreshingLabel}
          />
        )}
        <div
          className={list ? "rows" : "wall"}
          data-full-title={settings.fullTitle || undefined}
          data-list-size={list ? String(density.listSize) : undefined}
          style={!list ? grid.style : undefined}
        >
          {books.map((w) => (
            <ShelfCard
              key={w.workId}
              work={w}
              coverUrl={
                w.available && w.kind === "comic"
                  ? api.comicCoverUrl(w.editionId, w.coverRev)
                  : ""
              }
              list={list}
              multi={multi}
              selected={multi && chosen.includes(w)}
              admin={admin}
              onStartHold={startHold}
              onMoveHold={moveHold}
              onCancelHold={cancel}
              onActivate={activateCard}
            />
          ))}
        </div>
        <p ref={end} className="muted">
          {error ? (
            <button
              onClick={() => {
                report("");
                again((n) => n + 1);
              }}
            >
              {error} · 重试
            </button>
          ) : done ? (
            !books.length && "暂无作品"
          ) : (
            "加载中…"
          )}
        </p>
      </div>
      {multi && admin && select && !hidden && (
        <Batch
          chosen={chosen}
          cancel={() => select(false)}
          reload={(msg) => {
            const first = books.findIndex((w) => chosen.includes(w));
            const size = query.limit ?? 40;
            refreshFrom.current = Math.floor(Math.max(0, first) / size) * size;
            reload(msg);
          }}
        />
      )}
    </>
  );
}
const ShelfCard = memo(function ShelfCard({
  work: w,
  coverUrl,
  list,
  multi,
  selected,
  admin,
  onStartHold,
  onMoveHold,
  onCancelHold,
  onActivate,
}: {
  work: Card;
  coverUrl: string;
  list: boolean;
  multi: boolean;
  selected: boolean;
  admin: boolean;
  onStartHold: (
    w: Card,
    x: number,
    y: number,
    primary: boolean,
    button: number,
  ) => void;
  onMoveHold: (x: number, y: number) => void;
  onCancelHold: () => void;
  onActivate: (w: Card) => void;
}) {
  return (
    <button
      className="card"
      data-work-id={w.workId}
      aria-pressed={multi ? selected : undefined}
      onContextMenu={(e) => {
        if (admin) e.preventDefault();
      }}
      onPointerDown={(e) =>
        onStartHold(w, e.clientX, e.clientY, e.isPrimary !== false, e.button)
      }
      onPointerMove={(e) => onMoveHold(e.clientX, e.clientY)}
      onPointerCancel={onCancelHold}
      onPointerLeave={onCancelHold}
      onPointerUp={onCancelHold}
      onClick={() => onActivate(w)}
    >
      <Cover
        src={coverUrl}
        fallback={
          <span>{w.available ? mediaName(w.kind) : "离线 · 不可用"}</span>
        }
      >
        {!list && (
          <>
            {w.rating != null && (
              <b>
                <Heart fill={1} /> {w.rating}
              </b>
            )}
            {w.progress && (
              <progress
                value={w.progress.page + 1}
                max={w.progress.pageCount}
              />
            )}
          </>
        )}
      </Cover>
      <div>
        <Title text={w.title} />
        {list && (
          <small>
            {w.pageCount} 页{" "}
            {w.progress && "· 读至 " + (w.progress.page + 1) + " 页"}{" "}
            <Heart fill={w.rating == null ? 0 : 1} />{" "}
            {w.rating != null && w.rating}
          </small>
        )}
      </div>
      {multi && (
        <span className="tick">{selected && <Glyph icon="勾选" />}</span>
      )}
    </button>
  );
});

function commonTitle(books: Pick<Card, "title">[]) {
  const prefix = Array.from(books[0]?.title ?? "");
  for (const b of books) {
    const title = Array.from(b.title);
    const mismatch = prefix.findIndex((char, i) => char !== title[i]);
    if (mismatch !== -1) prefix.length = mismatch;
  }
  return Array.from(prefix.join("").replace(/[\s第#_·（(【-]+$/u, ""))
    .slice(0, 128)
    .join("");
}
export function Batch({
  initialAction = "",
  assigned,
  trashed,
  chosen,
  cancel,
  reload,
}: {
  initialAction?: string;
  assigned?: (result: { seriesId: number; name: string }) => void;
  trashed?: (message?: string) => void;
  chosen: Pick<Card, "workId" | "title">[];
  cancel: () => void;
  reload: (msg: string) => void;
}) {
  const { api } = useMobile();
  const route = useContext(Route);
  const [action, set] = useState(initialAction);
  const [name, edit] = useState(() =>
    initialAction ? commonTitle(chosen) : "",
  );
  const [busy, wait] = useState(false);
  const [error, report] = useState("");
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const dialog = useModalDialog(!!action);
  function close() {
    if (!busy) {
      if (initialAction) cancel();
      set("");
      report("");
    }
  }
  useBackLayer("drawer", action ? close : undefined);
  const ids = chosen.map((w) => w.workId);
  const trash = action === "移入回收站";
  async function submit() {
    if (busy) return;
    const session = route?.nav.session();
    function invalidate() {
      // 当前批量操作由局部分页刷新，其他书架下次显示时重查。
      if (route && route.nav.session() === session)
        route.nav.invalidateShelves(
          mounted.current && !trashed ? route.page : undefined,
        );
    }
    wait(true);
    report("");
    try {
      if (trash) {
        const result = await api.trashWorks(ids);
        if (result.trashed > 0 || trashed) invalidate();
        if (!mounted.current) return;
        if (trashed && result.trashed > 0) {
          trashed(
            result.failed > 0
              ? "已移入 " +
                  result.trashed +
                  " 部，失败 " +
                  result.failed +
                  " 部"
              : undefined,
          );
          return;
        }
        reload(
          "已移入 " + result.trashed + " 部，失败 " + result.failed + " 部",
        );
      } else {
        const result = await api.assignSeries(ids, name.trim());
        if (!mounted.current) return;
        if (assigned) {
          assigned(result);
          return;
        }
        reload("已归入 " + result.assigned + " 部");
      }
    } catch (e) {
      if (trash && (!(e instanceof ApiError) || e.status >= 500)) {
        invalidate();
        if (!mounted.current) return;
        reload("回收站操作结果未知，请检查电脑回收站，并核对刷新后的书架");
        return;
      }
      if (!mounted.current) return;
      report(e instanceof Error ? e.message : "操作失败");
      wait(false);
    }
  }
  return (
    <>
      {!initialAction && (
        <div className="batch line">
          <strong>{ids.length}</strong>
          <div className="batchActions">
            {["归入系列", "移入回收站"].map((a, i) => (
              <button
                key={a}
                disabled={!ids.length || ids.length > (i ? 100 : 200)}
                onClick={() => {
                  set(a);
                  edit(commonTitle(chosen));
                }}
              >
                <Glyph icon={i ? "清空" : "归入系列"} />
                {i ? "删除" : a}
              </button>
            ))}
            <button aria-label="取消" onClick={cancel}>
              <Glyph icon="关闭" />
            </button>
          </div>
        </div>
      )}
      {action && (
        <dialog
          ref={dialog}
          className="shade scrim shelfDialog"
          aria-label={action}
          onCancel={(e) => {
            e.preventDefault();
            close();
          }}
          onClick={(e) => {
            if (e.target === e.currentTarget) close();
          }}
        >
          <section className="confirm options">
            <h2>
              {action} · {ids.length} 部
            </h2>
            {trash ? (
              <p>将移入电脑系统回收站，可在电脑回收站恢复</p>
            ) : (
              <>
                <input
                  aria-label="系列名"
                  value={name}
                  onChange={(e) =>
                    edit(Array.from(e.target.value).slice(0, 128).join(""))
                  }
                />
                <Resource load={() => api.listSeries()}>
                  {({ items }) => (
                    <select
                      aria-label="已有系列"
                      value=""
                      onChange={(e) => edit(e.target.value)}
                    >
                      <option value="" disabled>
                        选择已有系列
                      </option>
                      {items.map((s) => (
                        <option key={s.seriesId}>{s.name}</option>
                      ))}
                    </select>
                  )}
                </Resource>
              </>
            )}
            {error && <p role="alert">{error}</p>}
            <div className="line">
              <button disabled={busy} onClick={close}>
                取消
              </button>
              <button
                className="primary"
                disabled={busy || (!trash && !name.trim())}
                onClick={submit}
              >
                确认{action}
              </button>
            </div>
          </section>
        </dialog>
      )}
    </>
  );
}

export function AuthorView({
  name,
  id,
  back,
  detail,
}: {
  name: string;
  id: number;
  back: () => void;
  detail: (id: number) => void;
}) {
  const { api, identity, clean, settings, update } = useMobile();
  const route = useContext(Route);
  const [sort, setSort] = usePageValue<"sort", keyof typeof sorts>(
    "sort",
    "added",
  );
  const [desc, setDesc] = usePageValue<"desc", boolean>("desc", true);
  const [list, layout] = usePageValue<"list", boolean>("list", false);
  const [total, count] = useState<number>();
  const [seed] = usePageValue("seed", () =>
    Math.floor(Math.random() * 1000000),
  );
  const [multi, select] = useState(false);
  const [revision, refresh] = useState(0);
  const [message, notify] = useState("");
  const fullRefreshRef = useRef(0);
  const [fullRefreshToken, setFullRefreshToken] = useState(0);
  const requestListReload = useCallback(() => {
    const nextToken = ++fullRefreshRef.current;
    setFullRefreshToken(nextToken);
    return nextToken;
  }, []);
  const authorRefresh = useLibraryRefresh({
    api,
    identity,
    allowScan: false,
    session: route?.nav.session(),
    onRequestListReload: requestListReload,
  });
  useBackLayer("library", multi ? () => select(false) : undefined);

  return (
    <section className="authorPage">
      <div className="pageBar">
        <PageHeader className="line" label="返回作品详情" onClick={back}>
          <h1>{name}</h1>
          <small>共 {total ?? "…"} 本</small>
        </PageHeader>
        <div className="line tools">
          <div className="actions">
            <MobileSortMenu
              label="排序"
              value={sort}
              options={sortOptions}
              onChange={setSort}
            />
            <IconButton
              icon={desc ? "降序" : "升序"}
              aria-label="切换顺序"
              onClick={() => setDesc(!desc)}
            />
            <IconButton
              icon={list ? "宫格" : "列表"}
              onClick={() => layout(!list)}
            />
            <More
              top={
                <MenuRow
                  icon="刷新"
                  disabled={authorRefresh.busy}
                  title={authorRefresh.menuDescription}
                  aria-description={authorRefresh.menuDescription}
                  onClick={() => void authorRefresh.trigger()}
                >
                  {authorRefresh.menuLabel}
                </MenuRow>
              }
            >
              {identity?.role === "admin" && (
                <MenuRow
                  icon="多选"
                  aria-pressed={multi}
                  onClick={() => select(!multi)}
                />
              )}
              <MenuRow
                icon="片假名注音"
                aria-pressed={settings.gloss}
                onClick={() => update({ gloss: !settings.gloss })}
              />
            </More>
          </div>
        </div>
      </div>
      <RefreshBanner refresh={authorRefresh} />
      {message && <p>{message}</p>}
      <Shelf
        view="author"
        key={`${id}:${sort}:${desc}`}
        revision={revision}
        fullRefreshToken={fullRefreshToken}
        onRefreshSettled={authorRefresh.onListSettled}
        onPullRefresh={authorRefresh.trigger}
        pullRefreshing={authorRefresh.busy}
        pullRefreshingLabel="正在刷新…"
        request={{
          includeTags: [id],
          sort,
          desc,
          limit: 40,
          randomSeed: sort === "random" ? seed : undefined,
        }}
        reportTotal={count}
        list={list}
        clean={clean}
        multi={multi}
        select={select}
        detail={detail}
        reload={(msg) => {
          notify(msg);
          select(false);
          refresh((n) => n + 1);
        }}
      />
    </section>
  );
}
