import { Cover, PageHeader } from "./MobileParts";
import { useRef, useEffect, useState } from "react";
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
import { useColumns } from "./useColumns";
import { IconButton } from "./Icon";
import type { Api, Card, Cover as CoverData, Series } from "./api";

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
    ...columns
  } = useColumns(
    selected ? "volumes" : segment === 1 ? "series" : "collections",
  );

  const [filter, setFilter] = usePageValue<"query", string>("query", "");
  const [order, setOrder] = usePageValue<"sort", string>("sort", "added");
  const [desc, setDesc] = usePageValue<"desc", boolean>("desc", false);
  const tools = { columns: count, cycleColumns };
  const seriesTab = segment === 1;
  function ordered<T extends { name: string }>(items: T[], complete = true) {
    if (!complete || order !== "title") return items;
    return [...items].sort(
      (a, b) =>
        (desc ? -1 : 1) *
        a.name.localeCompare(b.name, "zh-CN", { numeric: true }),
    );
  }
  function controls(complete: boolean) {
    return (
      <FavoriteTools {...tools}>
        <select
          aria-label="名称排序"
          disabled={!complete}
          value={
            !complete || order !== "title" ? "default" : desc ? "desc" : "asc"
          }
          onChange={(e) => {
            setOrder(e.target.value === "default" ? "added" : "title");
            setDesc(e.target.value === "desc");
          }}
        >
          <option value="default">默认顺序</option>
          <option value="asc">名称升序</option>
          <option value="desc">名称降序</option>
        </select>
      </FavoriteTools>
    );
  }
  const [action, manage] = useState<"delete" | "cover">();
  const [query, setQuery] = usePageValue<"seriesQuery", string>(
    "seriesQuery",
    "",
  );
  const [editing, edit] = useState<Series>();
  const [busy, setBusy] = useState(false);
  const [error, report] = useState("");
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
    identity?.role === "admin" && (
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
        if (!name || busy) return;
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
    if (!selected || busy) return;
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
              {!action && identity?.role === "admin" && (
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
                <More>
                  {identity?.role === "admin" && (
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
        <ProgressiveList
          key={selected.seriesId}
          load={(offset, signal) =>
            volumes(api, selected.seriesId, offset, signal)
          }
        >
          {(books) => (
            <div className="wall" {...columns}>
              {!books.length && "暂无作品"}
              {books.map((w) => (
                <button
                  className="card"
                  data-work-id={w.workId}
                  key={w.workId}
                  disabled={
                    busy ||
                    action === "delete" ||
                    (action === "cover" && (!w.available || w.kind !== "comic"))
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
      </>
    );
  return (
    <>
      <div className="segments favorites pageBar">
        {["合集", "系列", "单页书签"].map((name, i) => (
          <button
            key={name}
            aria-pressed={segment === i}
            onClick={() => change(i)}
          >
            {name}
          </button>
        ))}
      </div>

      {segment === 2 ? (
        <FavoritesView />
      ) : (
        <div className="catalog">
          <Search
            key={segment}
            label={seriesTab ? "搜索系列" : "搜索合集"}
            apply={seriesTab ? setQuery : setFilter}
            initial={seriesTab ? query : filter}
          />
          <Resource
            key={seriesTab ? "series:" + query : "collections"}
            loading={
              <>
                {controls(false)}
                <FavoriteStatus>载入中…</FavoriteStatus>
              </>
            }
            load={async () =>
              seriesTab
                ? (await api.listSeries(query)).items
                : (await api.listCollections()).items
            }
          >
            {(items) => {
              const complete = !seriesTab || items.length < 100;
              const matches = seriesTab
                ? items
                : items.filter((c) =>
                    c.name
                      .toLocaleLowerCase()
                      .includes(filter.toLocaleLowerCase()),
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
                    <section className="wall series" {...columns}>
                      {ordered<(typeof items)[number]>(matches, complete).map(
                        (item) => {
                          const series = "seriesId" in item;
                          return (
                            <button
                              className="card"
                              key={series ? item.seriesId : item.id}
                              onClick={() =>
                                series ? select(item) : choose(item)
                              }
                            >
                              {series ? (
                                <SeriesCover series={item} />
                              ) : (
                                <Collage covers={item.previewCovers} />
                              )}
                              <span>{item.name}</span>
                              {series && (
                                <small className="muted">
                                  {item.workCount} 本
                                </small>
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
      )}
    </>
  );
}
