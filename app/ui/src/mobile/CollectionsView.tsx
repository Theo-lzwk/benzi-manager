import { useState } from "react";
import { Search, Resource, useMobile } from "./shared";
export function CollectionsView({
  choose,
  series,
}: {
  series: (id: number, name: string) => void;
  choose: (c: { id: number; name: string }) => void;
}) {
  const [query, setQuery] = useState("");
  const { api } = useMobile();
  return (
    <>
      <h2>智能合集</h2>
      <Resource load={api.listCollections}>
        {({ items }) =>
          items.length ? (
            <section className="options">
              {items.map((c) => (
                <button className="line" key={c.id} onClick={() => choose(c)}>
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
      <h2>系列</h2>
      <Search label="搜索系列" apply={setQuery} />
      <Resource key={query} load={() => api.listSeries(query)}>
        {({ items }) => (
          <section className="options">
            {items?.length
              ? items.map((s) => (
                  <button
                    key={s.seriesId}
                    className="line"
                    onClick={() => series(s.seriesId, s.name)}
                  >
                    {s.name}
                    <small>{s.workCount} 部</small>
                  </button>
                ))
              : "暂无系列"}
          </section>
        )}
      </Resource>
    </>
  );
}
