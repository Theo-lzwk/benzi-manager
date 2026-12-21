import { useTitleLayout } from "../library/useTitleLayout";
import { DisplayOptions } from "../library/DisplayOptions";
import { GlossTitle } from "../../components/GlossTitle";
import { cleanWorkTitle } from "../../components/cleanTitle";
import { defaultLibraryQuery, useUiPref } from "../../state/uiPrefs";
import {
  useState,
  useRef,
  useEffect,
  useEffectEvent,
  useCallback,
  useLayoutEffect,
  useSyncExternalStore,
  type ComponentProps,
} from "react";
import {
  commands,
  toIpcError,
  type SeriesDto,
  type SortKey,
  type EditionId,
  type WorkId,
} from "../../ipc";
import { Icon } from "../../components/Icon";
import { CoverPicture } from "../../components/Cover";
import { Modal } from "../../components/Feedback";
import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import {
  VirtualGrid,
  TILE_WIDTH,
  TILE_HEIGHT,
  TILE_GAP,
} from "../../components/VirtualGrid";
import { useVirtualWindow } from "../../components/useVirtualWindow";
import { useWorkClicks } from "../../components/useWorkClicks";
import { useFeedback } from "../../state/feedback";
import {
  Tile,
  QuickRating,
  type Quick,
  type LibraryPage,
} from "../library/LibraryPage";
import "./series.css";

type Props = Pick<
  ComponentProps<typeof LibraryPage>,
  | "store"
  | "preview"
  | "open"
  | "openViewer"
  | "openPage"
  | "refresh"
  | "pendingRatings"
>;

export function SeriesPage(
  props: Props & {
    selected?: number;
    deleted: (id: number) => void;
    select: (id?: number) => void;
  },
) {
  const { selected, select } = props;
  const [fit] = useUiPref("coverFit");
  const [titleOnly] = useUiPref("display.titleOnly");
  const [density] = useUiPref("gridDensity");
  const [removing, setRemoving] = useState<SeriesDto>();
  const [choosing, setChoosing] = useState<SeriesDto>();
  const [revision, reload] = useState(0);
  async function change(item: SeriesDto, editionId?: EditionId | null) {
    if (busy) return;
    setBusy(true);
    try {
      const seriesId = item.seriesId;
      if (editionId === undefined) {
        await commands.seriesDelete({ seriesId });
        setRemoving(undefined);
        setRows((old) => old?.filter((row) => row.seriesId !== seriesId));
        props.deleted(seriesId);
      } else {
        await commands.seriesSetCover({ seriesId, editionId });
        setChoosing(undefined);
      }
      reload((n) => n + 1);
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }
  const { titleProps } = useTitleLayout();
  const [rows, setRows] = useState<SeriesDto[]>();
  const [search, setSearch] = useState("");

  const current = rows?.find((r) => r.seriesId === selected);
  const [menu, setMenu] = useState<{ anchor: MenuAnchor; item: SeriesDto }>();
  const [editing, setEditing] = useState<SeriesDto>();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const { report } = useFeedback();
  const reconcileSeries = useEffectEvent((items: SeriesDto[]) => {
    if (
      selected !== undefined &&
      !items.some((item) => item.seriesId === selected)
    )
      props.deleted(selected);
  });
  useEffect(() => {
    let live = true;
    void commands.seriesList({ query: null, limit: 4294967295 }).then(
      (items) => {
        if (live) {
          setRows(items);
          reconcileSeries(items);
        }
      },
      (e) => {
        if (live) {
          setRows([]);
          report(e);
        }
      },
    );
    return () => {
      live = false;
    };
  }, [props.refresh, report, revision]);
  function edit(item: SeriesDto) {
    setEditing(item);
    setName(item.name);
    setError("");
  }
  async function save() {
    if (!editing || busy) return;
    setBusy(true);
    try {
      const result = await commands.seriesRename({
        seriesId: editing.seriesId,
        name: name.trim(),
      });
      setRows((old) =>
        old?.map((r) =>
          r.seriesId === result.seriesId ? { ...r, name: result.name } : r,
        ),
      );
      setEditing(undefined);
    } catch (e) {
      const err = toIpcError(e);
      setError(err.code === "conflict" ? "系列名称已存在" : err.message);
    } finally {
      setBusy(false);
    }
  }
  const visible = rows?.filter((r) =>
    r.name.toLowerCase().includes(search.trim().toLowerCase()),
  );
  return (
    <section className="series-page" {...titleProps}>
      {current ? (
        <>
          <div className="page-heading">
            <button
              className="icon-action detail-back"
              title="返回"
              aria-label="返回"
              onClick={() => select()}
            >
              <Icon name="arrowLeft" />
            </button>
            <h2>{current.name}</h2>
            <span>{current.workCount} 本</span>
            <button onClick={() => edit(current)}>重命名</button>
            <button onClick={() => setChoosing(current)}>更换封面</button>
            <button onClick={() => setRemoving(current)}>删除系列</button>
          </div>
          <Members
            key={current.seriesId}
            {...props}
            seriesId={current.seriesId}
            setCover={(id) => void change(current, id)}
            changed={() => reload((n) => n + 1)}
            suspended={!!choosing}
          />
        </>
      ) : (
        <>
          <div className="page-heading">
            <h2>系列</h2>
            <input
              type="search"
              placeholder="搜索系列"
              aria-label="搜索系列"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>
          <div
            className="series-wall"
            style={
              density === "auto"
                ? undefined
                : {
                    gridTemplateColumns:
                      "repeat(" + density + ", minmax(0,1fr))",
                  }
            }
          >
            {!visible
              ? "正在加载…"
              : !visible.length
                ? search
                  ? "没有匹配的系列"
                  : "暂无系列"
                : visible.map((item) => (
                    <article
                      key={item.seriesId}
                      onContextMenu={(e) => {
                        e.preventDefault();
                        setMenu({
                          item,
                          anchor: {
                            x: e.clientX,
                            y: e.clientY,
                            trigger: e.currentTarget,
                          },
                        });
                      }}
                    >
                      <button
                        className="series-book cover-tile"
                        onClick={() => select(item.seriesId)}
                      >
                        <div
                          className={
                            "series-cover cover-image cover-fit-" + fit
                          }
                        >
                          {item.coverEditionId && item.coverRev ? (
                            <CoverPicture
                              key={item.coverEditionId + ":" + item.coverRev}
                              id={item.coverEditionId}
                              rev={item.coverRev}
                              title={item.name}
                              store={props.store}
                              preview={props.preview}
                            />
                          ) : (
                            <Icon name="series" />
                          )}
                        </div>
                        <span className="tile-label">
                          <span className="tile-title" title={item.name}>
                            <GlossTitle
                              text={
                                titleOnly === "true"
                                  ? cleanWorkTitle(item.name)
                                  : item.name
                              }
                            />
                          </span>
                          <span className="tile-meta">{item.workCount} 本</span>
                        </span>
                      </button>
                    </article>
                  ))}
          </div>
        </>
      )}
      {menu && (
        <ContextMenu
          label="系列操作"
          anchor={menu.anchor}
          onClose={() => setMenu(undefined)}
          items={[
            { label: "打开系列", run: () => select(menu.item.seriesId) },
            { label: "重命名系列", run: () => edit(menu.item) },
            { label: "更换封面", run: () => setChoosing(menu.item) },
            { label: "删除系列", run: () => setRemoving(menu.item) },
          ]}
        />
      )}
      {removing && (
        <Modal
          title="删除系列"
          className="confirm-dialog"
          onClose={() => {
            if (!busy) setRemoving(undefined);
          }}
        >
          <p>
            确认解散「{removing.name}」？仅移除系列关联，不删除作品或硬盘文件。
          </p>
          <div className="dialog-actions">
            <button disabled={busy} onClick={() => setRemoving(undefined)}>
              取消
            </button>
            <button disabled={busy} onClick={() => void change(removing)}>
              确认删除
            </button>
          </div>
        </Modal>
      )}
      {choosing && (
        <Modal
          title="更换封面"
          className="series-picker"
          onClose={() => {
            if (!busy) setChoosing(undefined);
          }}
        >
          <div className="dialog-actions">
            <button disabled={busy} onClick={() => void change(choosing, null)}>
              恢复默认
            </button>
            <button disabled={busy} onClick={() => setChoosing(undefined)}>
              取消
            </button>
          </div>
          <Members
            {...props}
            seriesId={choosing.seriesId}
            picker
            setCover={(id) => void change(choosing, id)}
          />
        </Modal>
      )}
      {editing && (
        <Modal
          title="重命名系列"
          className="confirm-dialog"
          onClose={() => {
            if (!busy) setEditing(undefined);
          }}
        >
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void save();
            }}
          >
            <label>
              系列名
              <input value={name} onChange={(e) => setName(e.target.value)} />
            </label>
            {error && <p role="alert">{error}</p>}
            <div className="dialog-actions">
              <button
                type="button"
                disabled={busy}
                onClick={() => setEditing(undefined)}
              >
                取消
              </button>
              <button
                className="primary"
                disabled={
                  busy || !name.trim() || Array.from(name.trim()).length > 128
                }
              >
                保存
              </button>
            </div>
          </form>
        </Modal>
      )}
    </section>
  );
}

function Members({
  seriesId,
  store,
  open,
  openViewer,
  preview,
  refresh,
  pendingRatings,
  openPage,
  picker,
  suspended,
  setCover,
  changed,
}: Props & {
  seriesId: number;
  picker?: boolean;
  suspended?: boolean;
  setCover: (edition: EditionId) => void;
  changed?: () => void;
}) {
  const [search, setSearch] = useState("");
  const [sort, setSort] = useState<SortKey | "ordinal">("ordinal");
  const [density] = useUiPref("gridDensity");
  const [selected, setSelected] = useState(new Set<WorkId>());
  const [multi, setMulti] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [revision, reload] = useState(0);
  const anchor = useRef<WorkId>(undefined);
  const [menu, setMenu] = useState<{ id: WorkId; anchor: MenuAnchor }>();
  async function remove(id: WorkId) {
    if (removing) return;
    const targets = selected.has(id)
      ? ids.filter((x) => selected.has(x))
      : [id];
    const removed = new Set<WorkId>();
    setRemoving(true);
    try {
      for (const workId of targets) {
        await commands.workRemoveSeries({ seriesId, workId });
        removed.add(workId);
      }
    } catch (e) {
      report(e);
    } finally {
      setIds((old) => old.filter((work) => !removed.has(work)));
      setSelected(
        (old) => new Set([...old].filter((work) => !removed.has(work))),
      );
      setRemoving(false);
      reload((n) => n + 1);
      changed?.();
    }
  }
  function choose(id: WorkId) {
    const card = store.getCard(id);
    if (card?.status === "ok") setCover(card.primaryEditionId);
  }
  const [ids, setIds] = useState<WorkId[]>([]);
  const [active, setActive] = useState(0);
  const [quick, setQuick] = useState<Quick>();
  const closeQuick = useCallback(() => setQuick(undefined), [setQuick]);
  if (quick && !ids.includes(quick.card.id)) setQuick(undefined);
  const { report } = useFeedback();
  useEffect(() => {
    let live = true;
    async function query() {
      const text = search.trim();
      if (!text && sort === "ordinal")
        return commands.seriesMembers({ seriesId });
      const result = await commands.libraryQuery({
        ...defaultLibraryQuery,
        seriesId,
        text: text || null,
        sort: sort === "ordinal" ? "title" : sort,
        descending: sort === "rating" || sort === "added",
      });
      if (sort !== "ordinal") return result.ids;
      const matches = new Set(result.ids);
      return (await commands.seriesMembers({ seriesId })).filter((id) =>
        matches.has(id),
      );
    }
    const timer = setTimeout(
      () =>
        void query().then(
          (items) => {
            if (live) {
              setIds(items);
              setSelected((old) => new Set(items.filter((id) => old.has(id))));
            }
          },
          (e) => {
            if (live) report(e);
          },
        ),
      search ? 200 : 0,
    );
    return () => {
      clearTimeout(timer);
      live = false;
    };
  }, [seriesId, refresh, report, search, sort, revision]);
  const { full, lineHeight, glossTop } = useTitleLayout();
  const [titleOnly] = useUiPref("display.titleOnly");
  const grid = useVirtualWindow(
    ids.length,
    TILE_HEIGHT - 32 + 2 * lineHeight + glossTop,
    TILE_WIDTH,
    TILE_GAP,
    density === "auto" ? undefined : Number(density),
    full ? ids : undefined,
    titleOnly,
  );
  const version = useSyncExternalStore(store.subscribe, store.getVersion);
  const { start, end } = grid;
  useEffect(() => {
    store.ensure(ids.slice(start, end));
  }, [store, ids, start, end, version]);
  const visible = ids
    .slice(grid.visibleStart, grid.visibleEnd)
    .map((id) => store.getCard(id)?.primaryEditionId)
    .filter(Boolean)
    .join(",");
  useEffect(() => {
    if (suspended) return;
    const timer = setTimeout(
      () => store.setViewport(visible ? visible.split(",").map(Number) : []),
      150,
    );
    return () => clearTimeout(timer);
  }, [visible, store, suspended]);
  useEffect(() => () => store.setViewport([]), [store]);
  function read(id: WorkId) {
    const card = store.getCard(id);
    if (card) openViewer(card.primaryEditionId, card.title, undefined, id);
  }
  function toggle(id: WorkId) {
    setSelected((old) => {
      const next = new Set(old);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }
  const clicks = useWorkClicks({
    open: picker ? choose : multi ? toggle : open,
    dismiss: () => open(undefined),
    activate: (id, event) => {
      if (picker) return;
      const from =
        anchor.current === undefined ? -1 : ids.indexOf(anchor.current);
      if (event.shiftKey && from >= 0) {
        const to = ids.indexOf(id);
        setSelected(
          new Set(ids.slice(Math.min(from, to), Math.max(from, to) + 1)),
        );
      } else {
        anchor.current = id;
        if (event.ctrlKey || event.shiftKey) toggle(id);
        else if (!multi) setSelected(new Set());
      }
    },
    read: picker ? choose : multi ? toggle : read,
  });
  const { cancel } = clicks;
  useLayoutEffect(() => cancel, [cancel, ids]);
  return (
    <>
      <div className="library-toolbar">
        <input
          aria-label="搜索系列作品"
          type="search"
          placeholder="搜索系列作品"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        <select
          aria-label="作品排序"
          value={sort}
          onChange={(e) => setSort(e.target.value as typeof sort)}
        >
          <option value="ordinal">系列顺序</option>
          <option value="title">标题</option>
          <option value="rating">评分</option>
          <option value="added">最近添加</option>
          <option value="page_count">页数</option>
        </select>
        {!picker && (
          <>
            <DisplayOptions />
            <button
              aria-pressed={multi}
              onClick={() => {
                setMulti(!multi);
                setSelected(new Set());
              }}
            >
              多选
            </button>
          </>
        )}
      </div>
      {menu && (
        <ContextMenu
          label="成员操作"
          anchor={menu.anchor}
          onClose={() => setMenu(undefined)}
          items={[
            { label: "阅读", run: () => read(menu.id) },
            { label: "作品详情", run: () => (openPage ?? open)(menu.id) },
            {
              label: "设为系列封面",
              disabled: store.getCard(menu.id)?.status !== "ok",
              run: () => choose(menu.id),
            },
            {
              label: "移出系列",
              disabled: removing,
              run: () => void remove(menu.id),
            },
          ]}
        />
      )}
      {!suspended && (
        <VirtualGrid
          cardVersion={version}
          window={{
            ...grid,
            onScroll: () => {
              closeQuick();
              grid.onScroll();
            },
          }}
          ids={ids}
          active={active}
          setActive={setActive}
          clicks={
            multi || picker
              ? {
                  ...clicks,
                  click: (event, id) => {
                    if (picker) {
                      choose(id);
                      return;
                    }
                    clicks.cancel();
                    if (event.ctrlKey || event.shiftKey)
                      clicks.click(event, id);
                    else {
                      anchor.current = id;
                      toggle(id);
                    }
                  },
                }
              : clicks
          }
          selected={selected}
          selectMode={multi}
          onMenu={(id, anchor) => {
            if (!picker) setMenu({ id, anchor });
          }}
          renderTile={(id) => (
            <Tile
              store={store}
              preview={preview}
              card={store.getCard(id)}
              actions={
                picker
                  ? undefined
                  : {
                      active: quick?.card.id,
                      show: (next) => {
                        if (pendingRatings.current.has(next.card.id)) return;
                        setQuick((old) =>
                          old?.trigger === next.trigger ? undefined : next,
                        );
                      },
                    }
              }
            />
          )}
        />
      )}
      {quick && (
        <QuickRating
          key={quick.card.id}
          quick={quick}
          pending={pendingRatings}
          close={closeQuick}
          saved={() => {
            setQuick((old) => (old === quick ? undefined : old));
            store.invalidate({
              updated: [quick.card.id],
              added: [],
              removed: [],
              reset: false,
            });
          }}
        />
      )}
    </>
  );
}
