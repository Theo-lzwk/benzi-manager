import { useTitleLayout } from "../library/useTitleLayout";
import { useUiPref } from "../../state/uiPrefs";
import {
  useState,
  useEffect,
  useCallback,
  useLayoutEffect,
  useSyncExternalStore,
  type ComponentProps,
} from "react";
import { commands, toIpcError, type SeriesDto, type WorkId } from "../../ipc";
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

export function SeriesPage(props: Props) {
  const { titleProps } = useTitleLayout();
  const [rows, setRows] = useState<SeriesDto[]>();
  const [search, setSearch] = useState("");
  const [selected, select] = useState<number>();
  const current = rows?.find((r) => r.seriesId === selected);
  const [menu, setMenu] = useState<{ anchor: MenuAnchor; item: SeriesDto }>();
  const [editing, setEditing] = useState<SeriesDto>();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const { report } = useFeedback();
  useEffect(() => {
    let live = true;
    void commands.seriesList({ query: null, limit: 4294967295 }).then(
      (items) => {
        if (live) setRows(items);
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
  }, [props.refresh, report]);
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
            <button onClick={() => select(undefined)}>← 系列</button>
            <h2>{current.name}</h2>
            <span>{current.workCount} 本</span>
            <button onClick={() => edit(current)}>重命名</button>
          </div>
          <Members
            key={current.seriesId}
            {...props}
            seriesId={current.seriesId}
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
          <div className="series-wall">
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
                        className="series-book"
                        onClick={() => select(item.seriesId)}
                      >
                        <div className="series-cover">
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
                        <strong>{item.name}</strong>
                        <small>{item.workCount} 本</small>
                      </button>
                      <button
                        className="series-edit"
                        title="重命名系列"
                        onClick={() => edit(item)}
                      >
                        <Icon name="edit" />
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
          items={[{ label: "重命名系列", run: () => edit(menu.item) }]}
        />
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

const empty = new Set<WorkId>();
function Members({
  seriesId,
  store,
  open,
  openPage,
  openViewer,
  preview,
  refresh,
  pendingRatings,
}: Props & { seriesId: number }) {
  const [ids, setIds] = useState<WorkId[]>([]);
  const [active, setActive] = useState(0);
  const [quick, setQuick] = useState<Quick>();
  const closeQuick = useCallback(() => setQuick(undefined), []);
  if (quick && !ids.includes(quick.card.id)) setQuick(undefined);
  const { report } = useFeedback();
  useEffect(() => {
    let live = true;
    void commands.seriesMembers({ seriesId }).then(
      (items) => {
        if (live) setIds(items);
      },
      (e) => {
        if (live) report(e);
      },
    );
    return () => {
      live = false;
    };
  }, [seriesId, refresh, report]);
  const { full, lineHeight, glossTop } = useTitleLayout();
  const [titleOnly] = useUiPref("display.titleOnly");
  const grid = useVirtualWindow(
    ids.length,
    TILE_HEIGHT - 32 + 2 * lineHeight + glossTop,
    TILE_WIDTH,
    TILE_GAP,
    undefined,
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
    const timer = setTimeout(
      () => store.setViewport(visible ? visible.split(",").map(Number) : []),
      150,
    );
    return () => clearTimeout(timer);
  }, [visible, store]);
  useEffect(() => () => store.setViewport([]), [store]);
  const clicks = useWorkClicks({
    open,
    dismiss: () => open(undefined),
    activate: () => {},
    read: (id) => {
      const card = store.getCard(id);
      if (card) openViewer(card.primaryEditionId, card.title, undefined, id);
    },
  });
  const { cancel } = clicks;
  useLayoutEffect(() => cancel, [cancel, ids]);
  return (
    <>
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
        clicks={clicks}
        selected={empty}
        onMenu={(id) => (openPage ?? open)(id)}
        renderTile={(id) => (
          <Tile
            store={store}
            preview={preview}
            card={store.getCard(id)}
            actions={{
              active: quick?.card.id,
              show: (next) => {
                if (pendingRatings.current.has(next.card.id)) return;
                setQuick((old) =>
                  old?.trigger === next.trigger ? undefined : next,
                );
              },
            }}
          />
        )}
      />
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
