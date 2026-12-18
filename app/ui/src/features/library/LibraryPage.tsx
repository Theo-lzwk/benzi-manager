import { useTitleLayout } from "./useTitleLayout";
import { GlossTitle } from "../../components/GlossTitle";
import {
  memo,
  useCallback,
  useEffect,
  useEffectEvent,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import { useEditionTrash, WorkMenu } from "./WorkMenu";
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
  type WorkCard,
  type WorkId,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import type { LibraryStore } from "../../state/libraryStore";
import { useResource } from "../../state/useResource";
import {
  defaultLibraryQuery,
  useListColumns,
  useUiPref,
} from "../../state/uiPrefs";
import { BatchActions } from "./BatchActions";
import {
  ActiveFilters,
  activeConditions,
  FilterBar,
  useLibraryFacets,
} from "./FilterBar";
import { useSearchAssist } from "./LibrarySearch";
import { LibraryToolbar, type LibraryView } from "./LibraryToolbar";
import { ListHeader, listColumnTemplate } from "./ListHeader";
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

export const Tile = memo(function Tile({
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
          <GlossTitle text={card.title} />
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

export type LibraryPosition = { view: LibraryView; top: number };

export function LibraryPage({
  readPosition,
  restorePosition,
  store,
  refresh,
  roots,
  filters,
  collectionActions,
  scanningFound,
  goToRoots,
  open,
  openPage,
  openViewer,
  preview,
}: {
  readPosition?: React.Ref<() => LibraryPosition>;
  restorePosition?: LibraryPosition;
  store: LibraryStore;
  refresh: number;
  roots?: RootDto[];
  filters: LibraryFilters;
  collectionActions?: (hasConditions: boolean) => React.ReactNode;
  scanningFound?: number;
  goToRoots: () => void;
  openPage?: (id: WorkId) => void;
  open: (id: WorkId | undefined) => void;
  openViewer: (id: EditionId, title: string) => void;
  preview?: PreviewCover;
}) {
  const { report } = useFeedback();
  const [view, setView] = useState<LibraryView>(() => {
    if (restorePosition) return restorePosition.view;
    try {
      return localStorage.getItem("benzi.ui.libraryView") === "list"
        ? "list"
        : "grid";
    } catch {
      return "grid";
    }
  });
  const section = useRef<HTMLElement>(null);
  useImperativeHandle(
    readPosition,
    () => () => ({
      view,
      top: section.current?.querySelector(".virtual-scroll")?.scrollTop ?? 0,
    }),
    [view],
  );
  const { query, ready, request } = filters;
  const { expandAliases } = query;
  const [search, setSearch] = useState(query.text ?? "");
  const assist = useSearchAssist(ready ? search : "", refresh);
  const [filterOpen, setFilterOpen] = useUiPref("filterBarOpen");
  const [hideMissing, setHideMissing] = useUiPref("hideMissing");
  const [, setFullTitles] = useUiPref("display.fullTitles");
  const filterId = useId();
  const counts = useLibraryFacets(
    request,
    ready && filterOpen === "true",
    refresh,
  );
  const facets = counts?.value;
  const hasRoots = roots && roots.length > 0;
  const [active, setActive] = useState(0);
  const [menu, setMenu] = useState<{ id: WorkId; anchor: MenuAnchor }>();
  const [blankMenu, setBlankMenu] = useState<MenuAnchor>();
  const closeMenu = useCallback(() => {
    setMenu(undefined);
    setBlankMenu(undefined);
  }, []);
  const pendingOpen = useRef<ReturnType<typeof commands.workGet>>(undefined);
  useLayoutEffect(
    () => () => {
      pendingOpen.current = undefined;
    },
    [],
  );

  function openDetail(id: WorkId, showPage = false) {
    pendingOpen.current = undefined;
    clearSelection(id);
    if (showPage && openPage) openPage(id);
    else open(id);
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
    setBlankMenu(undefined);
    setMenu({ id, anchor });
  }

  const queryLibrary = useCallback(
    async () => ({
      query: request,
      data: await commands.libraryQuery(request),
    }),
    [request],
  );
  const result = useResource(
    queryLibrary,
    refresh,
    ready ? store.scheduleQuery : skipQuery,
  );
  const ids = result.value?.data.ids ?? emptyIds;
  const trash = useEditionTrash(result.reload);
  const currentResults = result.value?.query === request;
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
    dismiss: () => open(undefined),
  });
  const { cancel: cancelClick } = clicks;
  useLayoutEffect(() => cancelClick, [cancelClick, ids, query, view]);
  const grid = view === "grid";
  const { full, lineHeight, glossTop, titleProps } = useTitleLayout();
  const [density] = useUiPref("gridDensity");
  const [visibleColumns, setColumns] = useListColumns();
  // 网格基准高度含两行 16px 的标题，列表多行时另留上下边距。
  const tileHeight = TILE_HEIGHT - 32 + 2 * lineHeight + glossTop;
  const listHeight = full ? 3 * lineHeight + 16 + glossTop : LIST_ROW_HEIGHT;
  const window = useVirtualWindow(
    ids.length,
    grid ? tileHeight : listHeight,
    grid ? TILE_WIDTH : undefined,
    TILE_GAP,
    grid && density !== "auto" ? Number(density) : undefined,
    grid && full ? ids : undefined,
  );
  const { start, end, visibleStart, visibleEnd, top, columns, setTop, rowTop } =
    window;
  const previous = useRef({
    value: result.value,
    visibleStart,
    offset: top - rowTop(visibleStart / columns),
  });

  // 历史位置只用于初始查询。等虚拟列表按实际视口宽度算好总高度再定位；
  // 完整标题模式在行高测量后总高度可能增长，若暂估高度截断了偏移则随高度增长补定位。
  const pendingPosition = useRef({
    query,
    view,
    top: restorePosition?.top,
    applied: undefined as number | undefined,
    tries: 0,
  });
  useLayoutEffect(() => {
    const pending = pendingPosition.current;
    if (query !== pending.query || view !== pending.view)
      pending.top = undefined;
    setTop(0);
  }, [query, view, setTop]);
  useLayoutEffect(() => {
    const pending = pendingPosition.current;
    if (!currentResults || !pending.top) return;
    const frame = requestAnimationFrame(() => {
      const target = pending.top;
      if (!target) return;
      const scroller = section.current?.querySelector(".virtual-scroll");
      if (
        pending.applied !== undefined &&
        scroller &&
        Math.abs(scroller.scrollTop - pending.applied) > 2
      ) {
        pending.top = undefined;
        return;
      }
      setTop(target);
      const actual = scroller?.scrollTop ?? target;
      pending.applied = actual;
      if (!grid || !full || actual >= target - 1 || pending.tries >= 6) {
        pending.top = undefined;
      } else {
        pending.tries += 1;
      }
    });
    return () => cancelAnimationFrame(frame);
  }, [currentResults, full, grid, query, view, setTop, window.height]);

  useLayoutEffect(() => {
    const { value: old, visibleStart: firstIndex, offset } = previous.current;
    const current = result.value;
    previous.current = {
      value: current,
      visibleStart,
      offset: top - rowTop(visibleStart / columns),
    };
    if (
      !top ||
      !old ||
      !current ||
      old === current ||
      old.query !== current.query ||
      current.query !== request
    )
      return;

    // 同一查询更新时，以原视口首行的作品作为滚动锚点。
    const first = old.data.ids[firstIndex];
    const index = current.data.ids.indexOf(first);
    if (index >= 0) setTop(rowTop(Math.floor(index / columns)) + offset);
  }, [columns, request, result.value, rowTop, setTop, top, visibleStart]);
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

  function changeView(next: LibraryView) {
    if (next === view) return;
    resetNavigation();
    window.reset();
    setView(next);
    try {
      localStorage.setItem("benzi.ui.libraryView", next);
    } catch {
      // 存储不可用时，仍保留本页的视图选择。
    }
  }

  function toggleFilters() {
    setFilterOpen(filterOpen === "true" ? "false" : "true");
  }

  const applySearch = useEffectEvent((text: string | null) => {
    update({ text });
  });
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

  return (
    <section
      ref={section}
      className="library-page"
      {...titleProps}
      onKeyDown={selectionKeys}
      onContextMenu={(event) => {
        const target = event.target;
        if (
          event.defaultPrevented ||
          !(target instanceof Element) ||
          !event.currentTarget.contains(target) ||
          target.closest(
            '[role="option"], [role="row"], .cover-tile, .work-row, input, textarea, select, button, a, [contenteditable]',
          ) ||
          (target !== event.currentTarget &&
            !target.closest(
              ".virtual-scroll, .virtual-table, .empty-state, .loading",
            ))
        )
          return;
        event.preventDefault();
        pendingOpen.current = undefined;
        setMenu(undefined);
        setBlankMenu({
          x: event.clientX,
          y: event.clientY,
          trigger: target.closest<HTMLElement>(".virtual-scroll"),
        });
      }}
    >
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
          assist={assist}
          search={search}
          setSearch={setSearch}
          update={update}
          view={view}
          filterId={filterId}
          filterOpen={filterOpen === "true"}
          filterCount={conditions.length}
          toggleFilters={toggleFilters}
          setView={changeView}
        />
      )}
      {ready && expandAliases && !!assist?.related.length && (
        <div
          className="muted"
          style={{ marginBottom: 12, overflowWrap: "anywhere" }}
        >
          已包括：{assist.related.join("、")}{" "}
          <button
            type="button"
            className="library-link"
            onClick={() => {
              update({ text: search, expandAliases: false });
            }}
          >
            只搜原词
          </button>
        </div>
      )}
      {ready && (
        <ActiveFilters
          actions={collectionActions?.(conditions.length > 0)}
          conditions={conditions}
          update={update}
          open={() => setFilterOpen("true")}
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
            gridTemplateColumns={listColumnTemplate(visibleColumns)}
            minWidth={200 + 80 * (visibleColumns.length - 1)}
            header={
              <ListHeader
                columns={visibleColumns}
                setColumns={setColumns}
                query={query}
                update={update}
              />
            }
            renderRow={(id) => {
              const card = store.getCard(id);
              if (!card)
                return (
                  <div
                    role="gridcell"
                    className="muted"
                    style={{ gridColumn: "1 / -1" }}
                  >
                    {card === null ? "作品已移除" : "正在读取…"}
                  </div>
                );
              const cells = {
                title: (
                  <button
                    className="row-title"
                    type="button"
                    title={card.title}
                  >
                    <GlossTitle text={card.title} />
                  </button>
                ),
                rating:
                  card.rating === null ? (
                    "—"
                  ) : (
                    <RatingCaption value={card.rating} />
                  ),
                page_count: card.pageCount,
                format: formatLabels[card.format],
                added: displayDate(card.addedAt),
                last_read: displayDate(card.lastReadAt),
                status: statusLabels[card.status],
              };
              return visibleColumns.map((id) => (
                <div
                  key={id}
                  role="gridcell"
                  className={
                    id === "status" ? "status-" + card.status : undefined
                  }
                >
                  {cells[id]}
                </div>
              ));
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
      {trash.dialog}
      {blankMenu && (
        <ContextMenu
          label="资料库快捷操作"
          anchor={blankMenu}
          onClose={closeMenu}
          items={[
            {
              label: hideMissing === "true" ? "显示失效文件" : "隐藏失效文件",
              run: () =>
                setHideMissing(hideMissing === "true" ? "false" : "true"),
            },
            { label: "刷新资料库", run: result.reload },
            {
              label: grid ? "切换到文字列表" : "切换到封面墙",
              run: () => changeView(grid ? "list" : "grid"),
            },
            {
              label: filterOpen === "true" ? "收起筛选栏" : "展开筛选栏",
              run: toggleFilters,
            },
            {
              label: full ? "精简标题" : "显示完整标题",
              run: () => setFullTitles(full ? "false" : "true"),
            },
            {
              label: "清除全部筛选",
              disabledReason: conditions.length
                ? undefined
                : "当前没有筛选条件",
              run: () =>
                update({
                  ...defaultLibraryQuery,
                  text: query.text,
                  expandAliases,
                  sort: query.sort,
                  descending: query.descending,
                  randomSeed: query.randomSeed,
                }),
            },
          ]}
        />
      )}
      {menu && (
        <WorkMenu
          trash={trash.request}
          anchor={menu.anchor}
          card={store.getCard(menu.id)}
          close={closeMenu}
          open={() => openDetail(menu.id, true)}
          read={() => void read(menu.id)}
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
