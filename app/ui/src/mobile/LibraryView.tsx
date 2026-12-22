import { flushSync } from "react-dom";
import { usePosture } from "./posture";

import { IconButton, Glyph } from "./Icon";
import type { Detail } from "./api";
import { useColumns } from "./useColumns";
import { useRef, useState, useEffect } from "react";
import {
  Search,
  Choice,
  useModalDialog,
  useBackLayer,
  Resource,
  Title,
  useMobile,
} from "./shared";
import { ApiError, type Card, type Filters } from "./api";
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
function Drawer({
  value,
  closing,
  done,
}: {
  closing: boolean;
  value: Filters;
  done: (f?: Filters) => void;
}) {
  const { api } = useMobile();
  const [query, setQuery] = useState("");
  const [namespace, select] = useState("");
  const [draft, set] = useState(value);
  const dialog = useModalDialog(true);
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
          <button onClick={() => done()}>取消</button>
          <button
            onClick={() =>
              set({
                seriesId: draft.seriesId,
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
        <div className="drawerBody options">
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
              onChange={(e) =>
                patch({ status: e.target.checked ? "ok" : "all" })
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
                    <div className="line tagRow" key={t.id}>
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
  const [filters, set] = useState<Filters>(params);
  const [q, search] = useState("");
  const [searchKey, resetSearch] = useState(0);
  const [drawer, show] = useState(false);
  const [closing, leave] = useState(false);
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
  const [searching, overlay] = useState(false);
  const [sorting, menu] = useState(false);
  const surface = useRef<HTMLDivElement>(null);
  const [total, count] = useState<number>();
  function closeSearch() {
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
        : sorting
          ? () => menu(false)
          : searching
            ? closeSearch
            : undefined,
  );
  const [seed] = useState(() => Math.floor(Math.random() * 10000000));
  const [list, layout] = useState(false);
  const { identity, clean, toggleClean } = useMobile();
  const [multi, select] = useState(false);
  const [revision, refresh] = useState(0);
  const [message, notify] = useState("");
  useBackLayer(
    "library",
    multi
      ? () => select(false)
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
    limit: 40,
    randomSeed: filters.sort === "random" ? seed : undefined,
  };
  return (
    <>
      <div ref={surface} className={searching ? "searchLayer" : "shelfSurface"}>
        {!searching && (
          <h1>
            书架 {total != null && <small>共 {total} 本</small>}
            {compact && (
              <IconButton
                icon="搜索"
                onClick={() => {
                  flushSync(() => overlay(true));
                  surface.current?.querySelector("input")?.focus();
                }}
              />
            )}
          </h1>
        )}
        <div className="line tools">
          {searching ? (
            <IconButton icon="返回" label="关闭搜索" onClick={closeSearch} />
          ) : (
            <IconButton
              icon="净化标题"
              aria-pressed={clean}
              onClick={toggleClean}
            />
          )}
          {(!compact || searching) && (
            <Search
              key={searchKey}
              label="搜索作品"
              initial={q}
              apply={search}
            />
          )}
          {!searching && (
            <div className="actions">
              <div className="sort">
                <button
                  aria-label="排序"
                  aria-expanded={sorting}
                  aria-haspopup="menu"
                  onClick={() => menu(!sorting)}
                >
                  {sorts[(filters.sort ?? "added") as keyof typeof sorts]}⌄
                </button>
                {sorting && (
                  <>
                    <button
                      aria-label="关闭排序"
                      className="sortMask"
                      onClick={() => menu(false)}
                    />
                    <div role="menu">
                      {Object.entries(sorts).map(([sort, name]) => (
                        <button
                          key={sort}
                          role="menuitemradio"
                          aria-checked={sort === (filters.sort ?? "added")}
                          onClick={() => {
                            set({ ...filters, sort });
                            menu(false);
                          }}
                        >
                          {name}
                        </button>
                      ))}
                    </div>
                  </>
                )}
              </div>
              <IconButton
                icon={filters.desc === false ? "升序" : "降序"}
                aria-label="切换顺序"
                onClick={() =>
                  set({ ...filters, desc: filters.desc === false })
                }
              />
              <IconButton icon="筛选" onClick={() => show(true)} />
              <IconButton
                icon={list ? "宫格" : "列表"}
                onClick={() => layout(!list)}
              />
              {identity?.role === "admin" && (
                <IconButton
                  icon="多选"
                  aria-pressed={multi}
                  onClick={() => select(!multi)}
                />
              )}
            </div>
          )}
        </div>
        {showLabel && <button onClick={clear}>{label} ×</button>}
        {message && <p>{message}</p>}
        {drawer && (
          <Drawer
            closing={closing}
            value={{ ...filters, q }}
            done={(f) => {
              if (f) set({ ...f, q: undefined });
              closeDrawer();
            }}
          />
        )}

        <Shelf
          key={JSON.stringify(request)}
          hidden={hidden}
          revision={revision}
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
  hidden,
  revision,
  reportTotal,
  request,
  list,
  clean,
  multi,
  select,
  detail,
  reload,
}: {
  hidden?: boolean;
  revision: number;
  reportTotal: (total: number) => void;
  request: Filters;
  list: boolean;
  clean: boolean;
  multi: boolean;
  select?: (v: boolean) => void;
  detail: (id: number, card: Card, sync: (work: Detail) => void) => void;
  reload: (msg: string) => void;
}) {
  const { api, identity } = useMobile();
  const columns = useColumns();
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
  const refreshFrom = useRef(0);
  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    const replace = synced.current !== revision;
    const start = replace ? refreshFrom.current : offset;
    // 保留现有封面和滚动高度，从首个受影响的分页开始更新。
    async function load() {
      if (!replace) return api.listWorks({ ...query, offset }, signal);
      const items: Card[] = [];
      let total: number;
      do {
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
        if (signal.aborted) return;
        synced.current = revision;
        report("");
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
      },
      (e) => {
        if (!signal.aborted)
          report(e instanceof Error ? e.message : "加载失败");
      },
    );
    return () => controller.abort();
  }, [api, query, offset, retry, reportTotal, revision]);
  const loading = total === undefined || (offset >= received && offset < total);
  const done = total !== undefined && received >= total;
  useEffect(() => {
    const node = end.current,
      root = node?.closest(".searchLayer, main");
    if (!node || hidden || done || loading || error) return;
    let active = true;
    const more = () => {
      if (active) next(received);
    };
    const check = () => {
      const rect = node.getBoundingClientRect();
      if (rect.height && rect.top <= window.innerHeight + 240) more();
    };
    const observer =
      typeof IntersectionObserver !== "undefined"
        ? new IntersectionObserver(
            (entries) => {
              if (entries.some((e) => e.isIntersecting)) more();
            },
            { root, rootMargin: "240px" },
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
  }, [received, loading, done, error, list, clean, hidden]);
  const timer = useRef<number | undefined>(undefined);
  const held = useRef(false);
  const press = useRef({ x: 0, y: 0 });
  function cancel() {
    window.clearTimeout(timer.current);
  }
  useEffect(() => cancel, []);
  function toggle(w: Card) {
    choose((prev) =>
      prev.includes(w) ? prev.filter((b) => b !== w) : [...prev, w],
    );
  }
  return (
    <>
      <div
        className={list ? "rows" : "wall"}
        {...(!list ? columns : {})}
        onTouchStartCapture={(e) => {
          if (e.touches.length > 1) {
            cancel();
            held.current = true;
          }
        }}
      >
        {books.map((w) => (
          <button
            className="card"
            key={w.workId}
            aria-pressed={multi ? chosen.includes(w) : undefined}
            onContextMenu={(e) => {
              if (admin) e.preventDefault();
            }}
            onPointerDown={(e) => {
              cancel();
              held.current = false;
              press.current = { x: e.clientX, y: e.clientY };
              if (admin && !multi && e.isPrimary !== false && e.button === 0)
                timer.current = window.setTimeout(() => {
                  held.current = true;
                  select?.(true);
                  choose([w]);
                }, 450);
            }}
            onPointerMove={(e) => {
              if (
                Math.hypot(
                  e.clientX - press.current.x,
                  e.clientY - press.current.y,
                ) > 8
              )
                cancel();
            }}
            onPointerCancel={cancel}
            onPointerLeave={cancel}
            onPointerUp={cancel}
            onClick={() => {
              if (held.current) {
                held.current = false;
                return;
              }
              if (multi) toggle(w);
              else
                detail(w.workId, w, (work) => {
                  const edition = work.editions.find(
                    (v) => v.id === w.editionId,
                  );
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
            }}
          >
            <div className="cover">
              {w.available && w.kind === "comic" ? (
                <img
                  loading="lazy"
                  alt=""
                  draggable={false}
                  src={api.comicCoverUrl(w.editionId, w.coverRev)}
                />
              ) : (
                <span>{w.available ? w.kind : "离线 · 不可用"}</span>
              )}
              {!list && (
                <>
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
                </>
              )}
            </div>
            <div>
              <Title text={w.title} />
              {list && (
                <small>
                  {w.pageCount} 页{" "}
                  {w.progress && "· 读至 " + (w.progress.page + 1) + " 页"}{" "}
                  <Heart fill={w.rating == null ? 0 : 1} />{" "}
                  {w.rating != null && w.rating / 2}
                </small>
              )}
            </div>
            {multi && (
              <span className="tick">
                {chosen.includes(w) && <Glyph icon="勾选" />}
              </span>
            )}
          </button>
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
          "已加载全部"
        ) : (
          "加载中…"
        )}
      </p>
      {multi && admin && select && (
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
    wait(true);
    report("");
    try {
      if (trash) {
        const result = await api.trashWorks(ids);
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
      if (!mounted.current) return;
      if (trash && (!(e instanceof ApiError) || e.status >= 500)) {
        reload("回收站操作结果未知，请检查电脑回收站，并核对刷新后的书架");
        return;
      }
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
  const { clean, toggleClean } = useMobile();
  const [sort, setSort] = useState<keyof typeof sorts>("added");
  const [desc, setDesc] = useState(true);
  const [total, count] = useState<number>();
  const [seed] = useState(() => Math.floor(Math.random() * 1000000));
  return (
    <section className="authorPage">
      <header className="pageBar">
        <div className="line">
          <IconButton icon="返回" label="返回作品详情" onClick={back} />
          <h1>{name}</h1>
          <small>共 {total ?? "…"} 本</small>
        </div>
        <div className="line tools">
          <IconButton
            icon="净化标题"
            aria-pressed={clean}
            onClick={toggleClean}
          />
          <Choice label="排序" options={sorts} value={sort} change={setSort} />
          <IconButton
            icon={desc ? "降序" : "升序"}
            label="切换顺序"
            onClick={() => setDesc(!desc)}
          />
        </div>
      </header>
      <Shelf
        key={sort + desc}
        revision={0}
        request={{
          includeTags: [id],
          sort,
          desc,
          limit: 40,
          randomSeed: sort === "random" ? seed : undefined,
        }}
        reportTotal={count}
        list={false}
        clean={clean}
        multi={false}
        detail={detail}
        reload={() => {}}
      />
    </section>
  );
}
