import { useRef, useEffect, useState } from "react";
import {
  More,
  Search,
  Resource,
  useMobile,
  useBackLayer,
  Title,
} from "./shared";
import { FavoritesView } from "./FavoritesView";
import { useColumns } from "./useColumns";
import { IconButton } from "./Icon";
import type { Api, Card, Cover, Series } from "./api";

// 作品列表没有卷号，按批读取详情，全部分页归并后再排序。
async function volumes(api: Api, seriesId: number, signal: AbortSignal) {
  const books: (Card & { ordinal?: number | null })[] = [];
  for (let offset = 0; !signal.aborted;) {
    const { items, total } = await api.listWorks(
      { seriesId, offset, limit: 60 },
      signal,
    );
    for (let i = 0; i < items.length && !signal.aborted; i += 5) {
      books.push(
        ...(await Promise.all(
          items.slice(i, i + 5).map(async (book) => {
            const { series } = await api.getWorkDetail(book.workId, signal);
            return {
              ...book,
              ordinal: series.find((s) => s.id === seriesId)?.ordinal,
            };
          }),
        )),
      );
    }
    offset += items.length;
    if (!items.length || offset >= total) break;
  }
  return books.sort(
    (a, b) => (a.ordinal ?? Infinity) - (b.ordinal ?? Infinity),
  );
}
function Collage({ covers = [] }: { covers?: Cover[] }) {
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
}: {
  choose: (c: { id: number; name: string }) => void;
  selected?: Series;
  select: (s?: Series) => void;
  detail: (id: number) => void;
  segment: number;
  change: (i: number) => void;
}) {
  const { api, identity } = useMobile();
  const columns = useColumns(true);
  const [action, manage] = useState<"delete" | "cover">();
  const [query, setQuery] = useState("");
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
    if (action) manage(undefined);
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
        <div className="line seriesTitle">
          <IconButton
            icon="返回"
            label="返回系列"
            disabled={busy}
            onClick={leaveSeries}
          />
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
                    <button
                      disabled={busy}
                      onClick={() => {
                        report("");
                        manage("delete");
                      }}
                    >
                      删除系列
                    </button>
                  )}
                </More>
              )}
            </>
          )}
        </div>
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
        <Resource
          key={selected.seriesId}
          load={(signal) => volumes(api, selected.seriesId, signal)}
        >
          {(books) => (
            <div className="wall" {...columns}>
              {!books.length && "暂无作品"}
              {books.map((w) => (
                <button
                  className="card"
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
                  <div className="cover">
                    {w.available && w.kind === "comic" ? (
                      <img
                        alt=""
                        loading="lazy"
                        src={api.comicCoverUrl(w.editionId, w.coverRev)}
                      />
                    ) : (
                      "暂无封面"
                    )}
                  </div>
                  {w.ordinal != null && <small>第 {w.ordinal} 卷</small>}
                  <Title text={w.title} />
                </button>
              ))}
            </div>
          )}
        </Resource>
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
      ) : segment === 1 ? (
        <>
          <Search label="搜索系列" apply={setQuery} initial={query} />
          <Resource key={query} load={() => api.listSeries(query)}>
            {({ items }) => (
              <section className="wall series" {...columns}>
                {items.length
                  ? items.map((s) => (
                      <div key={s.seriesId}>
                        <button className="card" onClick={() => select(s)}>
                          <SeriesCover series={s} />
                          {s.name}
                        </button>
                        <div className="line">
                          <small>{s.workCount} 本</small>
                        </div>
                      </div>
                    ))
                  : "暂无系列"}
              </section>
            )}
          </Resource>
        </>
      ) : (
        <>
          <h2>智能合集</h2>
          <Resource load={api.listCollections}>
            {({ items }) =>
              items.length ? (
                <section className="wall series" {...columns}>
                  {items.map((c) => (
                    <button
                      className="card"
                      key={c.id}
                      onClick={() => choose(c)}
                    >
                      <Collage covers={c.previewCovers} />
                      {c.name}
                    </button>
                  ))}
                </section>
              ) : (
                <p>暂无智能合集</p>
              )
            }
          </Resource>
        </>
      )}
    </>
  );
}
