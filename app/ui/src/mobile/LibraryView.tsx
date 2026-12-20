import { useState, useEffect } from "react";
import { Choice, useBackLayer, Resource, Title, useMobile } from "./shared";
import type { Filters } from "./api";
import { Heart } from "../components/Rating";
import { groupTags } from "./tags";
const sorts = {
  added: "入库时间",
  title: "标题",
  rating: "评分",
  last_read: "最近阅读",
  page_count: "页数",
  random: "随机",
};
const kinds = {
  "": "全部类型",
  comic: "漫画",
  audio: "音声",
  novel: "小说",
  video: "视频",
  game: "游戏",
};
function Search({
  apply,
  label,
}: {
  apply: (q: string) => void;
  label: string;
}) {
  const [text, set] = useState("");
  useEffect(() => {
    const timer = setTimeout(() => apply(text.trim()), 300);
    return () => clearTimeout(timer);
  }, [text, apply]);
  return (
    <input
      type="search"
      aria-label={label}
      placeholder={label}
      value={text}
      onChange={(e) => set(e.target.value)}
    />
  );
}
function Drawer({
  value,
  done,
}: {
  value: Filters;
  done: (f?: Filters) => void;
}) {
  const { api } = useMobile();
  const [query, setQuery] = useState("");
  const [namespace, select] = useState("");
  const [draft, set] = useState(value);
  const patch = (p: Filters) => set({ ...draft, ...p });
  const invalidRange =
    draft.ratingMin != null &&
    draft.ratingMax != null &&
    draft.ratingMin > draft.ratingMax;
  const facets = { ...draft, includeTags: undefined, excludeTags: undefined };
  async function loadTags() {
    if (invalidRange) return [];
    const lookup = async () =>
      (await api.listTags({ q: query })).items.map((t) => ({
        ...t,
        count: t.workCount,
      }));
    try {
      const { tags } = await api.getFacets(facets);
      if (!Array.isArray(tags)) return lookup();
      if (!query) return tags;
      // 聚合每组只给前 30 个；搜索时补充长尾标签。
      const extra = await lookup().catch(() => []);
      const known = new Set(tags.map((t) => t.id));
      return [...tags, ...extra.filter((t) => !known.has(t.id))];
    } catch {
      return lookup();
    }
  }
  function toggle(id: number, k: "includeTags" | "excludeTags") {
    const other = k === "includeTags" ? "excludeTags" : "includeTags";
    const list = draft[k] ?? [];
    patch({
      [k]: list.includes(id) ? list.filter((i) => i !== id) : [...list, id],
      [other]: draft[other]?.filter((i) => i !== id),
    });
  }
  return (
    <aside className="drawer options" role="dialog" aria-label="筛选">
      <div className="line">
        <button onClick={() => done()}>取消</button>
        <button
          onClick={() =>
            set({
              collectionId: draft.collectionId,
              q: value.q,
              sort: draft.sort,
              desc: draft.desc,
            })
          }
        >
          重置
        </button>
        <button
          className="primary"
          disabled={invalidRange}
          onClick={() => done(draft)}
        >
          应用
        </button>
      </div>
      <Choice
        label="媒体类型"
        value={draft.kind ?? ""}
        options={kinds}
        change={(kind) => patch({ kind })}
      />
      <label>
        <input
          type="checkbox"
          checked={draft.status !== "all"}
          onChange={(e) => patch({ status: e.target.checked ? "ok" : "all" })}
        />
        仅看可用
      </label>
      <label>
        <input
          type="checkbox"
          checked={!!draft.unrated}
          onChange={(e) =>
            patch({
              unrated: e.target.checked,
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
              min="0"
              max="10"
              step="0.5"
              value={draft[k] == null ? "" : draft[k] / 2}
              onChange={(e) =>
                patch({
                  [k]:
                    e.target.value === ""
                      ? undefined
                      : Math.round(
                          Math.min(10, Math.max(0, +e.target.value)) * 2,
                        ),
                })
              }
            />
          </label>
        ))}
      </div>
      {invalidRange && <p role="alert">最低分不能高于最高分</p>}
      <Search label="搜索标签" apply={setQuery} />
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
                <div className="line" key={t.id}>
                  <span>
                    {t.name} · {t.count}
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
            <p>暂无匹配标签</p>
          );
        }}
      </Resource>
    </aside>
  );
}
export function LibraryView({
  initial,
  clear,
  detail,
}: {
  initial: Filters & { label?: string };
  clear: () => void;
  detail: (id: number) => void;
}) {
  const { api } = useMobile();
  const { label, ...params } = initial;
  const [filters, set] = useState<Filters>(params);
  const [q, search] = useState("");
  const [searchKey, resetSearch] = useState(0);
  const [drawer, show] = useState(false);
  useBackLayer("drawer", drawer ? () => show(false) : undefined);
  const [seed] = useState(() => Math.floor(Math.random() * 10000000));
  const [page, go] = useState({ key: "", offset: 0 });
  const key = JSON.stringify([filters, q]);
  const offset = page.key === key ? page.offset : 0;
  useBackLayer(
    "library",
    offset
      ? () => go({ key, offset: offset - 40 })
      : q || JSON.stringify(filters) !== JSON.stringify(params)
        ? () => {
            set(params);
            search("");
            resetSearch((n) => n + 1);
          }
        : undefined,
  );
  const showLabel =
    label &&
    params.includeTags?.every((id) => filters.includeTags?.includes(id)) !==
      false;
  const request = {
    ...filters,
    q,
    offset,
    limit: 40,
    randomSeed: filters.sort === "random" ? seed : undefined,
  };
  return (
    <>
      {showLabel && <button onClick={clear}>{label} ×</button>}
      <div className="line tools">
        <Search key={searchKey} label="搜索作品" apply={search} />
        <Choice
          label="排序"
          options={sorts}
          value={filters.sort ?? "added"}
          change={(sort) => set({ ...filters, sort })}
        />
        <button
          aria-label="切换顺序"
          onClick={() => set({ ...filters, desc: filters.desc === false })}
        >
          {filters.desc === false ? "↑" : "↓"}
        </button>
        <button onClick={() => show(true)}>筛选</button>
      </div>
      {drawer && (
        <Drawer
          value={{ ...filters, q }}
          done={(f) => {
            if (f) set({ ...f, q: undefined });
            show(false);
          }}
        />
      )}
      <Resource
        key={JSON.stringify(request)}
        load={() => api.listWorks(request)}
      >
        {(data) => (
          <>
            <p className="muted">共 {data.total} 部</p>
            <div className="wall">
              {data.items.map((w) => (
                <button
                  className="card"
                  key={w.workId}
                  onClick={() => detail(w.workId)}
                >
                  <div className="cover">
                    {w.available && w.kind === "comic" ? (
                      <img
                        loading="lazy"
                        alt=""
                        src={api.comicCoverUrl(w.editionId, w.coverRev)}
                      />
                    ) : (
                      <span>{w.available ? w.kind : "离线 · 不可用"}</span>
                    )}
                    {w.rating != null && (
                      <b>
                        <Heart fill={1} /> {w.rating / 2}
                      </b>
                    )}
                    {w.progress && (
                      <progress
                        value={w.progress.page + 1}
                        max={w.progress.pageCount}
                      />
                    )}
                  </div>
                  <Title text={w.title} />
                </button>
              ))}
            </div>
            <div className="line">
              {offset > 0 && (
                <button onClick={() => go({ key, offset: offset - 40 })}>
                  上一页
                </button>
              )}
              {offset + 40 < data.total && (
                <button onClick={() => go({ key, offset: offset + 40 })}>
                  下一页
                </button>
              )}
            </div>
          </>
        )}
      </Resource>
    </>
  );
}
