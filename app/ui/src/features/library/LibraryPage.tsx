import {
  memo,
  useCallback,
  useEffect,
  useEffectEvent,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type MouseEvent,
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
import { useWorkClicks } from "../../components/useWorkClicks";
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
  type RootDto,
  type SortKey,
  type WorkCard,
  type WorkId,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import type { LibraryStore } from "../../state/libraryStore";
import { useResource } from "../../state/useResource";
import { useUiPref } from "../../state/uiPrefs";
import { BatchActions } from "./BatchActions";
import { activeConditions, FilterBar, useLibraryFacets } from "./FilterBar";
import { LibraryToolbar, sortLabels, type LibraryView } from "./LibraryToolbar";
import type { LibraryFilters } from "./useLibraryFilters";

const emptyIds: WorkId[] = [];
const noSelection = new Set<WorkId>();
const skipQuery = () => undefined;

function RatingCaption({ value }: { value: number }) {
  return (
    <span className="rating-caption">
      <span aria-hidden="true">♥</span> {value}
    </span>
  );
}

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
          {card.rating !== null && <RatingCaption value={card.rating} />}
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
  roots,
  filters,
  scanningFound,
  goToRoots,
  open,
  openViewer,
  preview,
}: {
  store: LibraryStore;
  refresh: number;
  roots?: RootDto[];
  filters: LibraryFilters;
  scanningFound?: number;
  goToRoots: () => void;
  open: (id: WorkId) => void;
  openViewer: (id: EditionId, title: string) => void;
  preview?: PreviewCover;
}) {
  const { report } = useFeedback();
  const [view, setView] = useState<LibraryView>("grid");
  const { query, ready } = filters;
  const [search, setSearch] = useState(query.text ?? "");
  const [filterOpen, setFilterOpen] = useUiPref("filterBarOpen");
  const filterId = useId();
  const counts = useLibraryFacets(
    query,
    ready && filterOpen === "true",
    refresh,
  );
  const facets = counts?.value;
  const hasRoots = roots && roots.length > 0;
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
    clearSelection(id);
    open(id);
  }

  async function read(id: WorkId) {
    pendingOpen.current = undefined;
    const card = store.getCard(id);
    if (card) {
      openViewer(card.primaryEditionId, card.title);
      return;
    }

    // 双击时卡片的批量请求可能尚未返回。
    const request = commands.workGet({ workId: id });
    pendingOpen.current = request;
    try {
      const work = await request;
      if (pendingOpen.current === request)
        openViewer(work.card.primaryEditionId, work.card.title);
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
  const result = useResource(
    queryLibrary,
    refresh,
    ready ? store.scheduleQuery : skipQuery,
  );
  const ids = result.value?.data.ids ?? emptyIds;
  const currentResults = result.value?.query === query;
  const [selection, setSelection] = useState({
    resultIds: ids,
    selected: noSelection,
    anchor: undefined as WorkId | undefined,
  });
  if (selection.resultIds !== ids) {
    const available = new Set(ids);
    const selected = [...selection.selected].filter((id) => available.has(id));
    setSelection({
      resultIds: ids,
      selected:
        selected.length === selection.selected.size
          ? selection.selected
          : new Set(selected),
      anchor:
        selection.anchor !== undefined && available.has(selection.anchor)
          ? selection.anchor
          : undefined,
    });
  }
  const workIds = useMemo(() => [...selection.selected], [selection.selected]);

  function clearSelection(anchor?: WorkId) {
    setSelection({ resultIds: ids, selected: noSelection, anchor });
  }

  function activate(id: WorkId, event: MouseEvent) {
    if (!event.ctrlKey && !event.shiftKey) {
      clearSelection(id);
      return;
    }
    if (!currentResults) return;
    setSelection((current) => {
      const start =
        current.anchor === undefined ? -1 : ids.indexOf(current.anchor);
      if (event.shiftKey && start !== -1) {
        const end = ids.indexOf(id);
        const range = ids.slice(Math.min(start, end), Math.max(start, end) + 1);
        return {
          ...current,
          selected: new Set(
            event.ctrlKey ? [...current.selected, ...range] : range,
          ),
        };
      }
      const selected = event.ctrlKey
        ? new Set(current.selected)
        : new Set<WorkId>();
      if (selected.has(id)) selected.delete(id);
      else selected.add(id);
      return { resultIds: ids, selected, anchor: id };
    });
  }

  function selectionKeys(event: KeyboardEvent<HTMLElement>) {
    if (event.defaultPrevented || event.nativeEvent.isComposing) return;
    if (event.key === "Escape" && workIds.length) {
      cancelClick();
      clearSelection();
      window.focus();
      event.preventDefault();
    } else if (
      event.ctrlKey &&
      event.key.toLowerCase() === "a" &&
      event.target instanceof HTMLElement &&
      event.target.closest(".virtual-scroll")
    ) {
      cancelClick();
      if (currentResults) {
        setSelection({
          resultIds: ids,
          selected: new Set(ids),
          anchor: ids[active],
        });
      }
      event.preventDefault();
    }
  }
  const clicks = useWorkClicks({
    open: openDetail,
    read: (id: WorkId) => void read(id),
    activate,
  });
  const { cancel: cancelClick } = clicks;
  useLayoutEffect(() => cancelClick, [cancelClick, ids, query, view]);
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

  useLayoutEffect(() => setTop(0), [query, setTop]);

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

  function resetNavigation() {
    pendingOpen.current = undefined;
    closeMenu();
    setActive(0);
  }

  function update(fields: Partial<LibraryQuery>) {
    resetNavigation();
    filters.update(fields);
  }

  const applySearch = useEffectEvent((text: string | null) => update({ text }));
  useEffect(() => {
    const text = search.trim() ? search : null;
    if (!ready || query.text === text) return;
    const timer = setTimeout(() => applySearch(text), 200);
    return () => clearTimeout(timer);
  }, [search, query.text, ready]);

  function clearText() {
    setSearch("");
    if (query.text !== null) update({ text: null });
  }

  function setTag(...args: Parameters<LibraryFilters["setTag"]>) {
    resetNavigation();
    filters.setTag(...args);
  }

  function setSeries(...args: Parameters<LibraryFilters["setSeries"]>) {
    resetNavigation();
    filters.setSeries(...args);
  }

  const tagLabels = [
    ...filters.tags,
    ...(facets?.tags.map(({ tag }) => tag) ?? []),
  ];
  const rootName = roots?.find((root) => root.id === query.rootId)?.displayName;
  const seriesName =
    filters.seriesName ??
    facets?.series.find(({ seriesId }) => seriesId === query.seriesId)?.name;
  const conditions = activeConditions(query, tagLabels, rootName, seriesName);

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
    <section className="library-page" onKeyDown={selectionKeys}>
      <div className="page-heading">
        <h2>资料库</h2>
        {result.value && (
          <span className="collection-total">
            {result.value.data.total.toLocaleString("zh-CN")} 部作品
          </span>
        )}
      </div>
      {ready && (
        <LibraryToolbar
          query={query}
          search={search}
          setSearch={setSearch}
          update={update}
          view={view}
          filterId={filterId}
          filterOpen={filterOpen === "true"}
          filterCount={conditions.length}
          toggleFilters={() =>
            setFilterOpen(filterOpen === "true" ? "false" : "true")
          }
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
      )}
      {ready && filterOpen === "true" && (
        <FilterBar
          id={filterId}
          query={query}
          tags={tagLabels}
          roots={roots}
          seriesName={seriesName}
          facets={facets}
          allStatuses={counts?.allStatuses}
          conditions={conditions}
          update={update}
          setTag={setTag}
          setSeries={setSeries}
          clearText={clearText}
        />
      )}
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
            clicks={clicks}
            selected={selection.selected}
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
            clicks={clicks}
            selected={selection.selected}
            onMenu={openMenu}
            header={header}
            renderRow={(id) => {
              const card = store.getCard(id);
              return card ? (
                <>
                  <div role="gridcell">
                    <button
                      className="row-title"
                      type="button"
                      title={card.title}
                    >
                      {card.title}
                    </button>
                  </div>
                  <div role="gridcell">
                    {card.rating === null ? (
                      "—"
                    ) : (
                      <RatingCaption value={card.rating} />
                    )}
                  </div>
                  <div role="gridcell">{card.pageCount}</div>
                  <div role="gridcell">{formatLabels[card.format]}</div>
                  <div role="gridcell">{displayDate(card.addedAt)}</div>
                  <div role="gridcell">{displayDate(card.lastReadAt)}</div>
                  <div role="gridcell" className={"status-" + card.status}>
                    {statusLabels[card.status]}
                  </div>
                </>
              ) : (
                <div role="gridcell" className="muted">
                  {card === null ? "作品已移除" : "正在读取…"}
                </div>
              );
            }}
          />
        ))}
      <BatchActions
        workIds={currentResults ? workIds : emptyIds}
        refresh={refresh}
        clear={() => {
          clearSelection();
          window.focus();
        }}
      />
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
