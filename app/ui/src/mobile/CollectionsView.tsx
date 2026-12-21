import { useRef, useEffect, useState } from "react";
import { Search, Resource, useMobile, useBackLayer, Title } from "./shared";
import { FavoritesView } from "./FavoritesView";
import { IconButton, Glyph } from "./Icon";
import type { Api, Card, Series } from "./api";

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
function SeriesCover({ series }: { series: Series }) {
  const { api } = useMobile();
  const box = useRef<HTMLDivElement>(null);
  const [book, setBook] = useState<Card>();
  useEffect(() => {
    // 缺少代表封面字段的旧服务端只为进入视口的系列补查一本。
    if (series.coverEditionId !== undefined || !box.current) return;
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
    <div className="cover" ref={box}>
      {id ? (
        <img
          loading="lazy"
          alt=""
          src={api.comicCoverUrl(id, series.coverRev ?? book?.coverRev ?? null)}
        />
      ) : (
        "暂无封面"
      )}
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
    editing
      ? () => {
          if (!busy) edit(undefined);
        }
      : selected
        ? () => select()
        : undefined,
  );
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
  if (editing)
    return (
      <form
        className="options"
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
          aria-label="系列名"
          maxLength={128}
          disabled={busy}
          value={editing.name}
          onChange={(e) => edit({ ...editing, name: e.target.value })}
        />
        {error && <p role="alert">{error}</p>}
        <div className="line">
          <button type="button" disabled={busy} onClick={() => edit(undefined)}>
            取消
          </button>
          <button className="primary" disabled={busy || !editing.name.trim()}>
            保存
          </button>
        </div>
      </form>
    );
  if (selected)
    return (
      <>
        <div className="line seriesTitle">
          <IconButton icon="返回" label="返回系列" onClick={() => select()} />
          <h2>{selected.name}</h2>
          {rename(selected)}
        </div>
        <Resource
          key={selected.seriesId}
          load={(signal) => volumes(api, selected.seriesId, signal)}
        >
          {(books) => (
            <div className="wall">
              {!books.length && "暂无作品"}
              {books.map((w) => (
                <button
                  className="card"
                  key={w.workId}
                  onClick={() => detail(w.workId)}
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
      <div className="segments favorites">
        {["单页书签", "系列", "合集"].map((name, i) => (
          <button
            key={name}
            aria-pressed={segment === i}
            onClick={() => change(i)}
          >
            {i === 0 && <Glyph icon="收藏" active={segment === 0} />}
            {name}
          </button>
        ))}
      </div>
      {segment === 0 ? (
        <FavoritesView />
      ) : segment === 1 ? (
        <>
          <Search label="搜索系列" apply={setQuery} initial={query} />
          <Resource key={query} load={() => api.listSeries(query)}>
            {({ items }) => (
              <section className="wall series">
                {items.length
                  ? items.map((s) => (
                      <div key={s.seriesId}>
                        <button className="card" onClick={() => select(s)}>
                          <SeriesCover series={s} />
                          {s.name}
                        </button>
                        <div className="line">
                          <small>{s.workCount} 本</small>
                          {rename(s)}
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
                <section className="options">
                  {items.map((c) => (
                    <button
                      className="line"
                      key={c.id}
                      onClick={() => choose(c)}
                    >
                      {c.name}
                      <span>›</span>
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
