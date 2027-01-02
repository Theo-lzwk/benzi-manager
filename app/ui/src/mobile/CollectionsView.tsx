import { writable } from "./media/leave";
import { Cover, PageHeader } from "./MobileParts";
import { useRef, useEffect, useState, type CSSProperties } from "react";
import {
  More,
  MenuRow,
  Search,
  Resource,
  useMobile,
  useBackLayer,
  Title,
} from "./shared";
import {
  FavoriteTools,
  FavoriteStatus,
  FavoritesView,
  ProgressiveList,
} from "./FavoritesView";
import { usePageValue } from "./navigation";
import { RefreshBanner } from "./LibraryView";
import { useLibraryRefresh } from "./useLibraryRefresh";
import { useColumns } from "./useColumns";
import { useSegmentSwipe } from "./useSegmentSwipe";
import { IconButton } from "./Icon";
import { MobileSortMenu, type MobileSortOption } from "./MobileSortMenu";
import type { Api, Card, Cover as CoverData, Series } from "./api";

type CollectionSortKey = "default" | "asc" | "desc";
const collectionSortOptions: readonly MobileSortOption<CollectionSortKey>[] = [
  { value: "default", label: "默认顺序" },
  { value: "asc", label: "名称升序" },
  { value: "desc", label: "名称降序" },
];

async function volumes(
  api: Api,
  seriesId: number,
  offset: number,
  signal: AbortSignal,
) {
  const load = (start: number) =>
    api.listWorks({ seriesId, offset: start, limit: 60 }, signal);
  const first = await load(offset);
  if (first.seriesOrdinals || offset > 0) return first;

  // 旧服务端没有卷号排序能力，保留分批补详情和全局排序。
  const books: typeof first.items = [];
  let page = first;
  while (page.items.length) {
    for (let i = 0; i < page.items.length; i += 5) {
      signal.throwIfAborted();
      books.push(
        ...(await Promise.all(
          page.items.slice(i, i + 5).map(async (book) => {
            const { series } = await api.getWorkDetail(book.workId, signal);
            return {
              ...book,
              ordinal: series.find((s) => s.id === seriesId)?.ordinal,
            };
          }),
        )),
      );
    }
    if (books.length >= page.total) break;
    signal.throwIfAborted();
    page = await load(books.length);
  }
  books.sort(
    (a, b) =>
      (a.ordinal ?? Infinity) - (b.ordinal ?? Infinity) || a.workId - b.workId,
  );
  return { items: books, total: books.length };
}
function Collage({ covers = [] }: { covers?: CoverData[] }) {
  const { api } = useMobile();
  return (
    <div className="cover collage" data-count={Math.min(4, covers.length)}>
      {covers.length
        ? covers
            .slice(0, 4)
            .map((c, i) => (
              <img
                key={i}
                alt=""
                loading="lazy"
                src={api.comicCoverUrl(c.editionId, c.coverRev)}
              />
            ))
        : "暂无封面"}
    </div>
  );
}
function SeriesCover({ series }: { series: Series }) {
  const { api } = useMobile();
  const box = useRef<HTMLDivElement>(null);
  const [book, setBook] = useState<Card>();
  useEffect(() => {
    // 缺少代表封面字段的旧服务端只为进入视口的系列补查一本。
    if (
      series.previewCovers?.length ||
      series.coverEditionId !== undefined ||
      !box.current
    )
      return;
    let active = true;
    function load() {
      void api
        .listWorks({ seriesId: series.seriesId, kind: "comic", limit: 1 })
        .then(
          (result) => {
            if (active) setBook(result.items[0]);
          },
          () => {},
        );
    }
    const observer =
      typeof IntersectionObserver === "undefined"
        ? null
        : new IntersectionObserver((entries) => {
            if (active && entries.some((e) => e.isIntersecting)) {
              observer?.disconnect();
              load();
            }
          });
    if (observer) observer.observe(box.current);
    else load();
    return () => {
      active = false;
      observer?.disconnect();
    };
  }, [series, api]);
  const id = series.coverEditionId ?? book?.editionId;
  return (
    <div ref={box}>
      <Collage
        covers={
          series.previewCovers?.length
            ? series.previewCovers
            : id
              ? [
                  {
                    editionId: id,
                    coverRev: series.coverRev ?? book?.coverRev ?? null,
                  },
                ]
              : []
        }
      />
    </div>
  );
}
function CatalogSegment({
  seriesTab,
  choose,
  select,
}: {
  seriesTab: boolean;
  choose: (c: { id: number; name: string }) => void;
  select: (s?: Series) => void;
}) {
  const { api } = useMobile();
  const {
    columns: count,
    cycleColumns,
    style,
    pinchRef,
  } = useColumns(seriesTab ? "series" : "collections");
  const [text, setText] = usePageValue<"query" | "seriesQuery", string>(
    seriesTab ? "seriesQuery" : "query",
    "",
  );
  const [order, setOrder] = usePageValue<"sort", string>("sort", "added");
  const [desc, setDesc] = usePageValue<"desc", boolean>("desc", false);
  const tools = { columns: count, cycleColumns };

  function ordered<T extends { name: string }>(items: T[], complete = true) {
    if (!complete || order !== "title") return items;
    return [...items].sort(
      (a, b) =>
        (desc ? -1 : 1) *
        a.name.localeCompare(b.name, "zh-CN", { numeric: true }),
    );
  }
  function controls(complete: boolean) {
    const sortValue: CollectionSortKey =
      !complete || order !== "title" ? "default" : desc ? "desc" : "asc";
    return (
      <FavoriteTools {...tools}>
        <MobileSortMenu
          label="名称排序"
          align="right"
          disabled={!complete}
          value={sortValue}
          options={collectionSortOptions}
          onChange={(next) => {
            setOrder(next === "default" ? "added" : "title");
            setDesc(next === "desc");
          }}
        />
      </FavoriteTools>
    );
  }

  return (
    <div className="catalog" ref={pinchRef}>
      <Search
        label={seriesTab ? "搜索系列" : "搜索合集"}
        apply={setText}
        initial={text}
      />
      <Resource
        key={seriesTab ? "series:" + text : "collections"}
        loading={
          <>
            {controls(false)}
            <FavoriteStatus>载入中…</FavoriteStatus>
          </>
        }
        load={async () =>
          seriesTab
            ? (await api.listSeries(text)).items
            : (await api.listCollections()).items
        }
      >
        {(items) => {
          const complete = !seriesTab || items.length < 100;
          const matches = seriesTab
            ? items
            : items.filter((c) =>
                c.name.toLocaleLowerCase().includes(text.toLocaleLowerCase()),
              );
          return (
            <>
              {controls(complete)}
              {!complete && (
                <p className="muted">
                  最多显示 100 个系列，请缩小搜索范围后排序
                </p>
              )}
              {matches.length ? (
                <section className="wall series" style={style}>
                  {ordered<(typeof items)[number]>(matches, complete).map(
                    (item) => {
                      const series = "seriesId" in item;
                      const itemId = series ? item.seriesId : item.id;
                      return (
                        <button
                          className="card"
                          data-scroll-anchor={itemId}
                          key={itemId}
                          onClick={() => (series ? select(item) : choose(item))}
                        >
                          {series ? (
                            <SeriesCover series={item} />
                          ) : (
                            <Collage covers={item.previewCovers} />
                          )}
                          <span>{item.name}</span>
                          {series && (
                            <small className="muted">{item.workCount} 本</small>
                          )}
                        </button>
                      );
                    },
                  )}
                </section>
              ) : (
                <FavoriteStatus>
                  {seriesTab ? "暂无系列" : "暂无智能合集"}
                </FavoriteStatus>
              )}
            </>
          );
        }}
      </Resource>
    </div>
  );
}
export function CollectionsView({
  choose,
  selected,
  select,
  detail,
  segment,
  change,
  back,
}: {
  back?: () => void;
  choose: (c: { id: number; name: string }) => void;
  selected?: Series;
  select: (s?: Series) => void;
  detail: (id: number) => void;
  segment: number;
  change: (i: number) => void;
}) {
  const { api, identity } = useMobile();
  const {
    columns: count,
    cycleColumns,
    style,
    pinchRef,
  } = useColumns("volumes", { enabled: !!selected });
  const tools = { columns: count, cycleColumns };
  const activeSegment = segment === 1 || segment === 2 ? segment : 0;
  const [transition, setTransition] = useState<{
    segment: number;
    dir: "forward" | "backward" | null;
    seq: number;
  }>({ segment: activeSegment, dir: null, seq: 0 });
  if (transition.segment !== activeSegment) {
    setTransition({
      segment: activeSegment,
      dir: activeSegment > transition.segment ? "forward" : "backward",
      seq: transition.seq + 1,
    });
  }
  const swipe = useSegmentSwipe({
    enabled: !selected,
    segment: activeSegment,
    onChange: change,
  });
  const [action, manage] = useState<"delete" | "cover">();
  const [editing, edit] = useState<Series>();
  const [busy, setBusy] = useState(false);
  const [error, report] = useState("");
  const [volumeRevision, setVolumeRevision] = useState(0);
  const volumeToken = useRef(0);
  const volumeRefresh = useLibraryRefresh({
    api,
    identity,
    hidden: !selected,
    session: selected?.seriesId,
    allowScan: false,
    onRequestListReload: () => {
      const token = ++volumeToken.current;
      setVolumeRevision(token);
      return token;
    },
  });
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useBackLayer(
    "library",
    action
      ? () => {
          if (!busy) manage(undefined);
        }
      : editing
        ? () => {
            if (!busy) edit(undefined);
          }
        : selected
          ? () => select()
          : undefined,
  );
  function leaveSeries() {
    if (busy) return;
    if (editing) edit(undefined);
    else if (action) manage(undefined);
    else select();
  }
  const rename = (s: Series) =>
    writable(api, identity) && (
      <IconButton
        icon="重命名系列"
        onClick={() => {
          report("");
          edit(s);
        }}
      />
    );
  const editor = editing && (
    <form
      className="seriesEditor line"
      onBlur={(e) => {
        if (!busy && !e.currentTarget.contains(e.relatedTarget))
          edit(undefined);
      }}
      onKeyDown={(e) => {
        if (!busy && e.key === "Escape") edit(undefined);
      }}
      onSubmit={async (e) => {
        e.preventDefault();
        const name = editing.name.trim();
        if (!name || busy || !writable(api, identity)) return;
        setBusy(true);
        try {
          const result = await api.renameSeries(editing.seriesId, name);
          if (!mounted.current) return;
          if (selected) select({ ...selected, ...result });

          edit(undefined);
        } catch (err) {
          if (mounted.current)
            report(err instanceof Error ? err.message : "重命名失败");
        } finally {
          if (mounted.current) setBusy(false);
        }
      }}
    >
      <input
        autoFocus
        aria-label="系列名"
        maxLength={128}
        readOnly={busy}
        value={editing.name}
        onChange={(e) => edit({ ...editing, name: e.target.value })}
      />
      {error && <p role="alert">{error}</p>}
      <button
        onMouseDown={(e) => e.preventDefault()}
        disabled={busy || !editing.name.trim()}
      >
        保存
      </button>{" "}
    </form>
  );
  async function apply(editionId: number | null = null) {
    if (!selected || busy || !writable(api, identity)) return;
    setBusy(true);
    try {
      if (action === "delete") {
        await api.deleteSeries(selected.seriesId);
        if (mounted.current) select();
      } else {
        const cover = await api.setSeriesCover(selected.seriesId, editionId);
        if (mounted.current) select({ ...selected, ...cover });
      }
      if (mounted.current) manage(undefined);
    } catch (e) {
      if (mounted.current) report(e instanceof Error ? e.message : "操作失败");
    } finally {
      if (mounted.current) setBusy(false);
    }
  }
  if (selected)
    return (
      <>
        <PageHeader
          className="line seriesTitle"
          label="返回系列"
          disabled={busy}
          onClick={back ?? leaveSeries}
        >
          {editor || (
            <>
              <h2>{selected.name}</h2>
              {!action && rename(selected)}
              {!action && writable(api, identity) && (
                <IconButton
                  icon="更换封面"
                  disabled={busy}
                  onClick={() => {
                    report("");
                    manage("cover");
                  }}
                />
              )}
              {!action && (
                <More
                  top={
                    <MenuRow
                      icon="刷新"
                      disabled={busy || volumeRefresh.busy}
                      title="刷新当前系列卷列表"
                      aria-description="刷新当前系列卷列表"
                      onClick={() => void volumeRefresh.trigger()}
                    >
                      {volumeRefresh.menuLabel}
                    </MenuRow>
                  }
                >
                  {writable(api, identity) && (
                    <MenuRow
                      icon="删除系列"
                      className="danger"
                      disabled={busy}
                      onClick={() => {
                        report("");
                        manage("delete");
                      }}
                    >
                      删除系列
                    </MenuRow>
                  )}
                </More>
              )}
            </>
          )}
        </PageHeader>
        {action && (
          <div className="options">
            {error && <p role="alert">{error}</p>}
            {action === "delete" ? (
              <>
                解散此系列？作品和文件将保留。
                <button disabled={busy} onClick={() => void apply()}>
                  确认删除系列
                </button>
              </>
            ) : (
              <>
                选择作品作为系列封面
                <button disabled={busy} onClick={() => void apply()}>
                  恢复默认封面
                </button>
              </>
            )}
            <button disabled={busy} onClick={() => manage(undefined)}>
              取消
            </button>
          </div>
        )}
        <FavoriteTools {...tools} />
        <RefreshBanner refresh={volumeRefresh} />
        <div className="seriesPinchArea" ref={pinchRef}>
          <ProgressiveList
            key={`${selected.seriesId}:${volumeRevision}`}
            load={async (offset, signal) => {
              const settle = (ok: boolean) => {
                if (!offset && !signal.aborted)
                  volumeRefresh.onListSettled(volumeRevision, ok);
              };
              try {
                const page = await volumes(
                  api,
                  selected.seriesId,
                  offset,
                  signal,
                );
                settle(true);
                return page;
              } catch (error) {
                settle(false);
                throw error;
              }
            }}
          >
            {(books) => (
              <div className="wall" style={style}>
                {!books.length && "暂无作品"}
                {books.map((w) => (
                  <button
                    className="card"
                    data-work-id={w.workId}
                    key={w.workId}
                    disabled={
                      busy ||
                      action === "delete" ||
                      (action === "cover" &&
                        (!w.available || w.kind !== "comic"))
                    }
                    onClick={() =>
                      action === "cover"
                        ? void apply(w.editionId)
                        : detail(w.workId)
                    }
                  >
                    <Cover
                      src={
                        w.available && w.kind === "comic"
                          ? api.comicCoverUrl(w.editionId, w.coverRev)
                          : undefined
                      }
                      fallback="暂无封面"
                    />
                    {w.ordinal != null && <small>第 {w.ordinal} 卷</small>}
                    <Title text={w.title} />
                  </button>
                ))}
              </div>
            )}
          </ProgressiveList>
        </div>
      </>
    );
  return (
    <>
      <div
        className="segments favorites pageBar"
        style={{ "--segment-index": activeSegment } as CSSProperties}
      >
        <span className="segmentIndicator" aria-hidden="true" />
        {["合集", "系列", "书签"].map((name, i) => (
          <button
            key={name}
            aria-pressed={activeSegment === i}
            onClick={() => change(i)}
          >
            {name}
          </button>
        ))}
      </div>

      <div className="favoritesSwipeArea" {...swipe}>
        <div
          key={transition.seq}
          className="favoritesSegmentPane"
          data-transition={transition.dir ?? undefined}
        >
          {activeSegment === 2 ? (
            <FavoritesView />
          ) : (
            <CatalogSegment
              key={activeSegment}
              seriesTab={activeSegment === 1}
              choose={choose}
              select={select}
            />
          )}
        </div>
      </div>
    </>
  );
}
