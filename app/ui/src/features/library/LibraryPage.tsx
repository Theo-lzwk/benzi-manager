import {
  memo,
  useCallback,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import { Cover, type PreviewCover } from "../../components/Cover";
import {
  displayDate,
  formatLabels,
  statusLabels,
} from "../../components/displays";
import { EmptyState, errorMessage } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import { useVirtualWindow } from "../../components/useVirtualWindow";
import {
  TILE_GAP,
  TILE_HEIGHT,
  TILE_WIDTH,
  VirtualGrid,
} from "../../components/VirtualGrid";
import { LIST_ROW_HEIGHT, VirtualList } from "../../components/VirtualList";
import {
  commands,
  type EditionId,
  type LibraryQuery,
  type SortKey,
  type WorkCard,
  type WorkId,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import type { LibraryStore } from "../../state/libraryStore";
import { useResource } from "../../state/useResource";
import { useUiPref } from "../../state/uiPrefs";
import { LibraryToolbar, sortLabels, type LibraryView } from "./LibraryToolbar";

const initialQuery: LibraryQuery = {
  text: null,
  rootId: null,
  includeTags: [],
  excludeTags: [],
  ratingMin: null,
  ratingMax: null,
  unrated: false,
  formats: [],
  seriesId: null,
  status: "all",
  sort: "added",
  descending: true,
  randomSeed: null,
};
const emptyIds: WorkId[] = [];

const Tile = memo(function Tile({
  card,
  store,
  preview,
}: {
  card?: WorkCard | null;
  store: LibraryStore;
  preview?: PreviewCover;
}) {
  if (!card)
    return (
      <div
        className="tile-skeleton"
        aria-label={card === null ? "作品已移除" : "正在读取卡片"}
      />
    );
  return (
    <>
      <Cover card={card} store={store} preview={preview} />
      <div className="tile-label">
        <span className="tile-title" title={card.title}>
          {card.title}
        </span>
        <span className="tile-meta">
          <span>
            {formatLabels[card.format]} <span aria-hidden="true">·</span>{" "}
            {card.pageCount} 页
          </span>
          {card.rating !== null && (
            <span className="rating-caption">♥ {card.rating}</span>
          )}
        </span>
      </div>
    </>
  );
});

const listColumns: { label: string; sort?: SortKey }[] = [
  { label: sortLabels.title, sort: "title" },
  { label: sortLabels.rating, sort: "rating" },
  { label: sortLabels.page_count, sort: "page_count" },
  { label: "格式" },
  { label: sortLabels.added, sort: "added" },
  { label: sortLabels.last_read, sort: "last_read" },
  { label: "状态" },
];

export function LibraryPage({
  store,
  refresh,
  hasRoots,
  scanningFound,
  goToRoots,
  open,
  openViewer,
  preview,
}: {
  store: LibraryStore;
  refresh: number;
  hasRoots: boolean | undefined;
  scanningFound?: number;
  goToRoots: () => void;
  open: (id: WorkId) => void;
  openViewer: (id: EditionId) => void;
  preview?: PreviewCover;
}) {
  const { report } = useFeedback();
  const [view, setView] = useState<LibraryView>("grid");
  const [query, setQuery] = useState(initialQuery);
  const [search, setSearch] = useState("");
  const [active, setActive] = useState(0);
  const [menu, setMenu] = useState<{ id: WorkId; anchor: MenuAnchor }>();
  const closeMenu = useCallback(() => setMenu(undefined), []);
  const pendingOpen = useRef<ReturnType<typeof commands.workGet>>(undefined);
  useLayoutEffect(
    () => () => {
      pendingOpen.current = undefined;
    },
    [],
  );

  function openDetail(id: WorkId) {
    pendingOpen.current = undefined;
    open(id);
  }

  async function read(id: WorkId) {
    pendingOpen.current = undefined;
    const card = store.getCard(id);
    if (card) {
      openViewer(card.primaryEditionId);
      return;
    }

    // 双击时卡片的批量请求可能尚未返回。
    const request = commands.workGet({ workId: id });
    pendingOpen.current = request;
    try {
      const work = await request;
      if (pendingOpen.current === request)
        openViewer(work.card.primaryEditionId);
    } catch (error) {
      if (pendingOpen.current === request) report(error);
    } finally {
      if (pendingOpen.current === request) pendingOpen.current = undefined;
    }
  }

  function openMenu(id: WorkId, anchor: MenuAnchor) {
    pendingOpen.current = undefined;
    setMenu({ id, anchor });
  }

  async function reveal(editionId: EditionId) {
    try {
      await commands.editionReveal({ editionId });
    } catch (error) {
      report(error);
    }
  }

  const queryLibrary = useCallback(
    async () => ({ query, data: await commands.libraryQuery(query) }),
    [query],
  );
  const result = useResource(queryLibrary, refresh, store.scheduleQuery);
  const ids = result.value?.data.ids ?? emptyIds;
  const grid = view === "grid";
  const [density] = useUiPref("gridDensity");
  const window = useVirtualWindow(
    ids.length,
    grid ? TILE_HEIGHT : LIST_ROW_HEIGHT,
    grid ? TILE_WIDTH : undefined,
    TILE_GAP,
    grid && density !== "auto" ? Number(density) : undefined,
  );
  const {
    start,
    end,
    visibleStart,
    visibleEnd,
    top,
    columns,
    setTop,
    rowHeight,
  } = window;
  const previous = useRef(result.value);

  useLayoutEffect(() => {
    const old = previous.current;
    const current = result.value;
    previous.current = current;
    if (
      !top ||
      !old ||
      !current ||
      old === current ||
      old.query !== current.query ||
      current.query !== query
    )
      return;

    // 同一查询更新时，以原视口首行的作品作为滚动锚点。
    const first = old.data.ids[Math.floor(top / rowHeight) * columns];
    const index = current.data.ids.indexOf(first);
    if (index >= 0)
      setTop(Math.floor(index / columns) * rowHeight + (top % rowHeight));
  }, [columns, query, result.value, rowHeight, setTop, top]);
  const cardVersion = useSyncExternalStore(store.subscribe, store.getVersion);

  function update(fields: Partial<LibraryQuery>) {
    pendingOpen.current = undefined;
    closeMenu();
    window.reset();
    setActive(0);
    setQuery((current) => ({ ...current, ...fields }));
  }

  const applySearch = useEffectEvent((text: string) =>
    update({ text: text || null }),
  );
  useEffect(() => {
    const text = search.trim();
    if ((query.text ?? "") === text) return;
    const timer = setTimeout(() => applySearch(text), 200);
    return () => clearTimeout(timer);
  }, [search, query.text]);

  useEffect(() => {
    store.ensure(ids.slice(start, end));
  }, [store, ids, start, end, cardVersion]);

  const visibleEditions = grid
    ? ids
        .slice(visibleStart, visibleEnd)
        .flatMap((id) => {
          const card = store.getCard(id);
          return card ? [card.primaryEditionId] : [];
        })
        .join(",")
    : "";

  useEffect(() => {
    if (!grid) return;
    const timer = setTimeout(() => {
      store.setViewport(
        visibleEditions ? visibleEditions.split(",").map(Number) : [],
      );
    }, 150);
    return () => clearTimeout(timer);
  }, [grid, store, top, visibleEditions]);

  useEffect(() => {
    if (grid) return () => store.setViewport([]);
  }, [grid, store]);

  const header = listColumns.map(({ label, sort }) => (
    <div
      role="columnheader"
      key={label}
      aria-sort={
        sort === query.sort
          ? query.descending
            ? "descending"
            : "ascending"
          : undefined
      }
    >
      {sort ? (
        <button
          type="button"
          onClick={() =>
            update({
              sort,
              descending: query.sort === sort ? !query.descending : false,
              randomSeed: null,
            })
          }
        >
          {label}
          {query.sort === sort && (
            <span aria-hidden="true"> {query.descending ? "↓" : "↑"}</span>
          )}
        </button>
      ) : (
        label
      )}
    </div>
  ));

  const menuCard = menu && store.getCard(menu.id);
  const revealDisabledReason = !menuCard
    ? menuCard === null
      ? "作品已移除"
      : "正在读取…"
    : menuCard.status === "offline"
      ? "资料库离线"
      : menuCard.status === "missing"
        ? "文件已失效"
        : undefined;

  return (
    <section className="library-page">
      <div className="page-heading">
        <h2>资料库</h2>
        {result.value && (
          <span className="collection-total">
            {result.value.data.total.toLocaleString("zh-CN")} 部作品
          </span>
        )}
      </div>
      <LibraryToolbar
        query={query}
        search={search}
        setSearch={setSearch}
        update={update}
        view={view}
        setView={(nextView) => {
          if (nextView !== view) {
            pendingOpen.current = undefined;
            closeMenu();
            window.reset();
            setActive(0);
            setView(nextView);
          }
        }}
      />
      {ids.length > 0 &&
        (grid ? (
          <VirtualGrid
            window={window}
            ids={ids}
            active={Math.min(active, ids.length - 1)}
            setActive={(index) => {
              pendingOpen.current = undefined;
              setActive(index);
            }}
            open={openDetail}
            read={(id) => void read(id)}
            onMenu={openMenu}
            renderTile={(id) => (
              <Tile card={store.getCard(id)} store={store} preview={preview} />
            )}
          />
        ) : (
          <VirtualList
            window={window}
            ids={ids}
            active={active}
            setActive={setActive}
            onMenu={openMenu}
            header={header}
            renderRow={(id) => {
              const card = store.getCard(id);
              return card ? (
                <>
                  <div role="cell">
                    <button
                      className="row-title"
                      title={card.title}
                      onClick={() => openDetail(id)}
                    >
                      {card.title}
                    </button>
                  </div>
                  <div role="cell">{card.rating ?? "—"}</div>
                  <div role="cell">{card.pageCount}</div>
                  <div role="cell">{formatLabels[card.format]}</div>
                  <div role="cell">{displayDate(card.addedAt)}</div>
                  <div role="cell">{displayDate(card.lastReadAt)}</div>
                  <div role="cell" className={"status-" + card.status}>
                    {statusLabels[card.status]}
                  </div>
                </>
              ) : (
                <div role="cell" className="muted">
                  {card === null ? "作品已移除" : "正在读取…"}
                </div>
              );
            }}
          />
        ))}
      {menu && (
        <ContextMenu
          anchor={menu.anchor}
          label="作品操作"
          onClose={closeMenu}
          items={[
            { label: "打开详情", run: () => openDetail(menu.id) },
            { label: "阅读", run: () => void read(menu.id) },
            {
              label: "在资源管理器中显示",
              disabledReason: revealDisabledReason,
              run: () => {
                if (menuCard) void reveal(menuCard.primaryEditionId);
              },
            },
          ]}
        />
      )}
      {ids.length === 0 &&
        (hasRoots === false ? (
          <EmptyState title="添加你的第一个资料库文件夹">
            <button type="button" className="primary" onClick={goToRoots}>
              <Icon name="plus" /> 添加根目录
            </button>
          </EmptyState>
        ) : result.error ? (
          <EmptyState title={errorMessage(result.error)}>
            {result.error.retryable && (
              <button type="button" onClick={result.reload}>
                重试
              </button>
            )}
          </EmptyState>
        ) : hasRoots && scanningFound !== undefined ? (
          <EmptyState
            title={"正在扫描资料库…已发现 " + scanningFound + " 本"}
          />
        ) : result.value ? (
          <EmptyState title="没有符合条件的作品" />
        ) : (
          <p className="loading" role="status">
            正在读取资料库…
          </p>
        ))}
    </section>
  );
}
