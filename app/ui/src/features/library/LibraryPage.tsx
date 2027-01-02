import { useGridZoom } from "../../components/CardScale";
import { cleanWorkTitle } from "../../components/cleanTitle";
import {
  Tile,
  QuickRating,
  RatingCaption,
  type Quick,
  type QuickActions,
  type WorkListProps,
} from "../../components/WorkTile";

import { useTitleLayout } from "./useTitleLayout";
import { GlossTitle } from "../../components/GlossTitle";
import {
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
  type PointerEvent,
} from "react";
import { useEditionTrash, WorkMenu } from "./WorkMenu";
import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import { Cover } from "../../components/Cover";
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
  type LibraryQuery,
  type RootDto,
  type WorkCard,
  type WorkId,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";

import { useResource } from "../../state/useResource";
import {
  defaultLibraryQuery,
  useListColumns,
  useUiPref,
} from "../../state/uiPrefs";
import { BatchActions, useBatchTagInput } from "./BatchActions";
import { useTagInputGuardWithMenu } from "../tags/useTagInputGuard";
import {
  ActiveFilters,
  activeConditions,
  FilterBar,
  useLibraryFacets,
} from "./FilterBar";
import { clearedConditions } from "./ActiveFilters";
import { LibraryToolbar, type LibraryView } from "./LibraryToolbar";
import { ListHeader, listColumnTemplate } from "./ListHeader";
import type { LibraryFilters } from "./useLibraryFilters";
import { prefKey } from "../../state/preferenceKeys";
import { isFrozen } from "../../ipc/desktop";

const emptyIds: WorkId[] = [];
const noSelection = new Set<WorkId>();
const skipQuery = () => undefined;

function PendingQuery({ previous }: { previous?: number }) {
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setSlow(true), 300);
    return () => clearTimeout(timer);
  }, []);
  if (!previous) return slow ? "正在检索…" : null;
  return slow
    ? "正在检索… 暂显示上次结果"
    : previous.toLocaleString("zh-CN") + " 部作品（上次结果）";
}

export type LibraryPosition = {
  search?: string;
  view: LibraryView;
  top: number;
  id?: WorkId;
  offset: number;
};

export function LibraryPage({
  autoTag,
  readPosition,
  pendingRatings,
  restorePosition,
  filterBarCollapsed = false,
  clearFilterBarCollapsed,
  reading,
  topRequest,
  previousCard,
  revealWorkId,
  cancelReveal,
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
  autoTag?: (ids: WorkId[]) => void;
  readPosition?: React.Ref<() => LibraryPosition>;

  restorePosition?: LibraryPosition;
  filterBarCollapsed?: boolean;
  clearFilterBarCollapsed?: () => void;
  reading?: boolean;
  topRequest?: number;
  previousCard?: WorkCard;
  revealWorkId?: {
    id: WorkId;
    nonce: number;
    ready: boolean;
  };
  cancelReveal?: () => void;

  roots?: RootDto[];
  filters: LibraryFilters;
  collectionActions?: (hasConditions: boolean) => React.ReactNode;
  scanningFound?: number;
  goToRoots: () => void;
} & WorkListProps) {
  const { report } = useFeedback();
  const [view, setView] = useState<LibraryView>(() => {
    if (restorePosition) return restorePosition.view;
    try {
      return localStorage.getItem(prefKey("libraryView")) === "list"
        ? "list"
        : "grid";
    } catch {
      return "grid";
    }
  });
  const section = useRef<HTMLElement>(null);
  const batchInput = useBatchTagInput();
  const { guard } = batchInput;
  // 搜索建议和条件在点击后就可能消失。只保护由这里开始的手势，接住下层作品上的后续点击。
  const { guard: searchGuard } = useTagInputGuardWithMenu(
    ".library-search, .condition-scroll, .clear-conditions, .popular-row",
    ".work-row",
  );
  const { query, ready, request } = filters;
  const { search, setSearch, defaultExpand } = filters;
  const [prefFilterOpen, setPrefFilterOpen] = useUiPref("filterBarOpen");
  const filterOpen = !filterBarCollapsed && prefFilterOpen === "true";
  const [hideMissing, setHideMissing] = useUiPref("hideMissing");
  const [, setFullTitles] = useUiPref("display.fullTitles");
  const filterId = useId();
  const counts = useLibraryFacets(request, ready && filterOpen, refresh);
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
      openViewer(card.primaryEditionId, card.title, undefined, id);
      return;
    }

    // 双击时卡片的批量请求可能尚未返回。
    const request = commands.workGet({ workId: id });
    pendingOpen.current = request;
    try {
      const work = await request;
      if (pendingOpen.current === request)
        openViewer(work.card.primaryEditionId, work.card.title, undefined, id);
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
      refresh,
      data: await commands.libraryQuery(request),
    }),
    [request, refresh],
  );
  const schedule = useCallback(
    (run: () => Promise<void>) => store.scheduleQuery(request, run),
    [store, request],
  );
  const result = useResource(
    queryLibrary,
    refresh,
    ready ? schedule : skipQuery,
  );
  const queryError = result.currentError;
  const querying =
    ready &&
    !queryError &&
    (result.value?.query !== request || result.value?.refresh !== refresh);
  const retryQuery = result.reload;
  const incoming = result.value?.data.ids ?? emptyIds;
  const [stable, setStable] = useState({ incoming, ids: incoming });
  if (stable.incoming !== incoming) {
    const same =
      incoming.length === stable.ids.length &&
      incoming.every((id, i) => id === stable.ids[i]);
    setStable({ incoming, ids: same ? stable.ids : incoming });
  }
  const ids = stable.ids;
  const trash = useEditionTrash(result.reload);
  const currentResults = result.value?.query === request;
  const [selectMode, setSelectMode] = useState(false);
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
    setSelectMode(false);
    setSelection({ resultIds: ids, selected: noSelection, anchor });
  }

  function activate(id: WorkId, event: MouseEvent) {
    if (!selectMode && !event.ctrlKey && !event.shiftKey) {
      clearSelection(id);
      return;
    }
    if (!currentResults) return;
    setSelectMode(true);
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
      const selected =
        selectMode || event.ctrlKey
          ? new Set(current.selected)
          : new Set<WorkId>();
      if (selected.has(id)) selected.delete(id);
      else selected.add(id);
      return { resultIds: ids, selected, anchor: id };
    });
  }

  function selectionKeys(event: KeyboardEvent<HTMLElement>) {
    if (event.defaultPrevented || event.nativeEvent.isComposing) return;
    if (event.key === "Escape" && (selectMode || workIds.length)) {
      cancelPress();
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
        setSelectMode(true);
        setSelection({
          resultIds: ids,
          selected: new Set(ids),
          anchor: ids[active],
        });
      }
      event.preventDefault();
    }
  }
  const normalClicks = useWorkClicks({
    open: openDetail,
    read: (id: WorkId) => void read(id),
    activate,
    dismiss: () => open(undefined),
  });
  const { cancel: cancelClick } = normalClicks;
  const clicks = selectMode
    ? {
        ...normalClicks,
        click: (event: MouseEvent, id: WorkId) => activate(id, event),
        doubleClick: cancelClick,
      }
    : normalClicks;
  const press = useRef<
    | {
        timer: ReturnType<typeof setTimeout>;
        x: number;
        y: number;
        pointer: number;
      }
    | undefined
  >(undefined);
  const held = useRef<Element | null>(null);
  const cancelPress = useCallback(() => {
    clearTimeout(press.current?.timer);
    press.current = undefined;
  }, []);
  useLayoutEffect(() => cancelPress, [cancelPress, ids, view, reading]);
  useEffect(() => {
    globalThis.window.addEventListener("blur", cancelPress);
    return () => globalThis.window.removeEventListener("blur", cancelPress);
  }, [cancelPress]);
  function beginPress(event: PointerEvent<HTMLElement>) {
    stopPositioning();
    cancelPress();
    held.current = null;
    if (
      selectMode ||
      !currentResults ||
      event.button !== 0 ||
      event.isPrimary === false ||
      event.ctrlKey ||
      event.shiftKey ||
      !(event.target instanceof Element) ||
      event.target.closest(".quick-trigger")
    )
      return;
    const tile = event.target.closest<HTMLElement>(
      ".cover-tile[id],.work-row[id]",
    );
    if (!tile) return;
    const id = Number(tile.id.slice(5));
    press.current = {
      x: event.clientX,
      y: event.clientY,
      pointer: event.pointerId,
      timer: setTimeout(() => {
        if (!tile.isConnected) return;
        cancelClick();
        pendingOpen.current = undefined;
        held.current = tile;
        setSelectMode(true);
        setSelection((current) => ({
          resultIds: ids,
          selected: new Set([...current.selected, id]),
          anchor: id,
        }));
        window.focus();
      }, 450),
    };
  }
  useLayoutEffect(() => cancelClick, [cancelClick, ids, query, view]);
  const [quick, setQuick] = useState<
    Quick & { ids: WorkId[]; view: LibraryView }
  >();
  if (
    quick &&
    (!currentResults || reading || quick.ids !== ids || quick.view !== view)
  )
    setQuick(undefined);
  const closeQuick = useCallback(() => setQuick(undefined), [setQuick]);
  const showQuick = useCallback(
    (next: Quick) => {
      if (pendingRatings.current.has(next.card.id)) return;
      setQuick((old) =>
        old?.trigger === next.trigger ? undefined : { ...next, ids, view },
      );
    },
    [ids, view, setQuick, pendingRatings],
  );
  const actions = useMemo<QuickActions>(
    () => ({
      active: quick?.card.id,
      show: showQuick,
    }),
    [quick?.card.id, showQuick],
  );
  const hovered = useRef<{ tile: Element; x: number; y: number } | null>(null);
  function trackHover(event: PointerEvent<HTMLElement>) {
    const tile =
      event.target instanceof Element && event.pointerType !== "touch"
        ? event.target.closest(".cover-tile[id],.work-row[id]")
        : null;
    hovered.current = tile
      ? { tile, x: event.clientX, y: event.clientY }
      : null;
  }
  const deleteHovered = useEffectEvent((event: globalThis.KeyboardEvent) => {
    const hover = hovered.current;
    const tile = hover?.tile;
    const editing =
      "input,textarea,select,[contenteditable]:not([contenteditable=false])";
    if (
      event.key !== "Delete" ||
      event.defaultPrevented ||
      event.repeat ||
      event.isComposing ||
      event.keyCode === 229 ||
      event.ctrlKey ||
      event.metaKey ||
      event.altKey ||
      event.shiftKey ||
      reading ||
      !currentResults ||
      !tile?.isConnected ||
      quick ||
      menu ||
      blankMenu ||
      // 刷新可能卸载已聚焦的候选，焦点落到 body 时仍以在场的浮层为准。
      document.querySelector(
        "dialog[open], [role=menu], [role=dialog], .tag-suggestions",
      ) ||
      document.activeElement?.closest(editing) ||
      (event.target instanceof Element && event.target.closest(editing))
    )
      return;
    // 虚拟列表重新排列后，旧悬停节点可能仍存在，但已不在指针下方。
    if (!hover || !tile.contains(document.elementFromPoint(hover.x, hover.y)))
      return;
    const card = store.getCard(Number(tile.id.slice(5)));
    if (card?.status !== "ok") return;
    event.preventDefault();
    cancelClick();
    pendingOpen.current = undefined;
    trash.request(card.primaryEditionId, card.title);
  });
  useEffect(() => {
    const handle = (event: globalThis.KeyboardEvent) => deleteHovered(event);
    const clear = () => {
      hovered.current = null;
    };
    document.addEventListener("keydown", handle);
    globalThis.addEventListener("blur", clear);
    return () => {
      document.removeEventListener("keydown", handle);
      globalThis.removeEventListener("blur", clear);
    };
  }, []);
  const grid = view === "grid";
  const { full, lineHeight, glossTop, titleProps } = useTitleLayout();
  const [titleOnly] = useUiPref("display.titleOnly");
  const [density] = useUiPref("gridDensity");
  const [visibleColumns, setColumns] = useListColumns();
  // 网格基准高度含两行 16px 的标题，列表多行时另留上下边距。
  const tileHeight = TILE_HEIGHT - 32 + 2 * lineHeight + glossTop;
  const listHeight = full
    ? Math.max(LIST_ROW_HEIGHT, 3 * lineHeight + 16 + glossTop)
    : LIST_ROW_HEIGHT;
  const window = useVirtualWindow(
    ids.length,
    grid ? tileHeight : listHeight,
    grid ? TILE_WIDTH : undefined,
    TILE_GAP,
    grid && density !== "auto" ? Number(density) : undefined,
    grid && full ? ids : undefined,
    titleOnly,
  );
  useGridZoom(window, ids, grid && !reading);
  const { start, end, visibleStart, visibleEnd, top, columns, setTop, rowTop } =
    window;
  useLayoutEffect(() => {
    hovered.current = null;
  }, [ids, query, view, reading]);
  // 历史位置只用于初始查询；切换视图时保留当前可见首项/选中项位置。
  const initialTopRequest = useRef(topRequest);
  const pendingViewAnchor = useRef<number | undefined>(undefined);
  const pendingPosition = useRef({
    query,
    view,
    waiting: !ready,
    top: restorePosition?.top,
    applied: undefined as number | undefined,
    tries: 0,
  });
  useImperativeHandle(
    readPosition,
    () => () => {
      // 在初次查询或定位帧结束之前再次切库时，保留尚未应用的旧锚点。
      if (restorePosition && pendingPosition.current.top !== undefined)
        return { ...restorePosition, search };
      const actual =
        section.current?.querySelector(".virtual-scroll")?.scrollTop ?? top;
      // 滚动事件尚未进入下一帧时，以实际像素位置计算锚点所在行。
      const row = window.rowAt(actual);
      return {
        view,
        top: actual,
        search,
        id: currentResults ? ids[row * columns] : undefined,
        offset: actual - rowTop(row),
      };
    },
    [
      columns,
      ids,
      rowTop,
      top,
      view,
      window,
      search,
      currentResults,
      restorePosition,
    ],
  );
  const previous = useRef({
    value: result.value,
    ids,
    visibleEnd,
    visibleStart,
    offset: top - rowTop(visibleStart / columns),
  });

  useLayoutEffect(() => {
    const pending = pendingPosition.current;
    // 根目录、系列和标签需要异步核验，首次就绪时仍属于同一份现场。
    if (pending.waiting && ready) {
      pending.query = query;
      pending.waiting = false;
    }
    if (
      query !== pending.query ||
      view !== pending.view ||
      topRequest !== initialTopRequest.current
    )
      pending.top = undefined;
    if (pendingViewAnchor.current !== undefined) return;
    setTop(0);
  }, [query, view, setTop, topRequest, ready]);
  useLayoutEffect(() => {
    const anchor = pendingViewAnchor.current;
    if (anchor === undefined || !ids.length) return;
    pendingViewAnchor.current = undefined;
    const clamped = Math.max(0, Math.min(ids.length - 1, anchor));
    const targetTop = rowTop(Math.floor(clamped / columns));
    setTop(targetTop);
  }, [view, columns, rowTop, ids.length, setTop]);
  useLayoutEffect(() => {
    const pending = pendingPosition.current;
    if (
      !currentResults ||
      pending.top === undefined ||
      (!pending.top && restorePosition?.id === undefined)
    )
      return;
    const frame = requestAnimationFrame(() => {
      if (pending.top === undefined) return;
      const index =
        restorePosition?.id === undefined
          ? -1
          : ids.indexOf(restorePosition.id);
      const target =
        index < 0
          ? restorePosition?.id === undefined
            ? pending.top
            : 0
          : rowTop(Math.floor(index / columns)) +
            (restorePosition?.offset ?? 0);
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
  }, [
    currentResults,
    full,
    grid,
    query,
    view,
    setTop,
    window.height,
    ids,
    columns,
    rowTop,
    restorePosition,
  ]);

  useLayoutEffect(() => {
    const old = previous.current;
    previous.current = {
      value: result.value,
      ids,
      visibleStart,
      visibleEnd,
      offset: top - rowTop(visibleStart / columns),
    };
    if (
      !top ||
      reading ||
      revealWorkId ||
      !currentResults ||
      old.value?.query !== request ||
      old.value === result.value
    )
      return;
    const limit = Math.max(0, window.height - window.viewportHeight);
    // 视口之前未变时，保留实际像素位置，避免首行删项后先回退到估算行高。
    if (
      old.ids === ids ||
      old.ids.slice(0, old.visibleStart).every((id, i) => id === ids[i])
    ) {
      if (top > limit) setTop(limit);
      return;
    }
    const available = new Set(ids);
    const anchor = old.ids
      .slice(old.visibleStart, old.visibleEnd)
      .find((id) => available.has(id));
    const index =
      anchor === undefined
        ? Math.min(old.visibleStart, ids.length - 1)
        : ids.indexOf(anchor);
    setTop(
      Math.max(
        0,
        Math.min(limit, rowTop(Math.floor(index / columns)) + old.offset),
      ),
    );
  }, [
    columns,
    currentResults,
    ids,
    reading,
    request,
    result.value,
    revealWorkId,
    rowTop,
    setTop,
    top,
    visibleStart,
    visibleEnd,
    window.height,
    window.viewportHeight,
  ]);
  const cardVersion = useSyncExternalStore(store.subscribe, store.getVersion);

  const expectedTop = useRef<number | undefined>(undefined);
  const reveal = useEffectEvent((index: number) => {
    window.reveal(index, grid ? TILE_GAP : 0);
    expectedTop.current =
      section.current?.querySelector(".virtual-scroll")?.scrollTop;
  });
  const revealIndex = useMemo(
    () => (revealWorkId ? ids.indexOf(revealWorkId.id) : -1),
    [ids, revealWorkId],
  );
  function displayCard(id: WorkId) {
    const card = store.getCard(id);
    return card === undefined && previousCard?.id === id ? previousCard : card;
  }
  const revealCard = revealWorkId && store.getCard(revealWorkId.id);
  const cardReady = !!revealCard;
  const cardMissing = revealCard === null;
  useLayoutEffect(() => {
    if (!revealWorkId) {
      expectedTop.current = undefined;
      return;
    }
    if (queryError) {
      cancelReveal?.();
      return;
    }
    if (
      !revealWorkId.ready ||
      !currentResults ||
      result.value?.refresh !== refresh
    )
      return;
    if (revealIndex < 0 || cardMissing) {
      cancelReveal?.();
      return;
    }
    reveal(revealIndex);
    if (!cardReady) return;
    // 等待完整标题的 ResizeObserver 更新行高后再复核。
    let frame = requestAnimationFrame(() => {
      reveal(revealIndex);
      frame = requestAnimationFrame(() => {
        reveal(revealIndex);
        cancelReveal?.();
      });
    });
    return () => cancelAnimationFrame(frame);
  }, [
    revealWorkId,
    currentResults,
    result.value,
    refresh,
    revealIndex,
    cardReady,
    cardMissing,
    cancelReveal,
    queryError,
  ]);
  function stopPositioning() {
    pendingPosition.current.top = undefined;
    if (revealWorkId) cancelReveal?.();
  }

  function resetNavigation() {
    stopPositioning();
    pendingOpen.current = undefined;
    closeMenu();
    setActive(0);
  }

  function update(fields: Partial<LibraryQuery>) {
    resetNavigation();
    filters.update(fields);
  }

  function changeView(next: LibraryView) {
    if (isFrozen() || next === view) return;
    const anchor =
      active >= visibleStart && active < visibleEnd ? active : visibleStart;
    pendingViewAnchor.current = ids.length ? anchor : undefined;
    stopPositioning();
    pendingOpen.current = undefined;
    closeMenu();
    setView(next);
    try {
      localStorage.setItem(prefKey("libraryView"), next);
    } catch {
      // 存储不可用时，仍保留本页的视图选择。
    }
  }

  function openFilters() {
    if (filterBarCollapsed) clearFilterBarCollapsed?.();
    if (prefFilterOpen !== "true") setPrefFilterOpen("true");
  }

  function toggleFilters() {
    if (filterBarCollapsed) {
      openFilters();
    } else {
      setPrefFilterOpen(prefFilterOpen === "true" ? "false" : "true");
    }
  }

  const pendingText = search.trim() ? search : null;
  const applySearch = useEffectEvent((text: string | null) => {
    if (!ready || text !== pendingText || text === query.text) return;
    resetNavigation();
    filters.commitSearch();
  });
  useEffect(() => {
    if (!ready || query.text === pendingText) return;
    const timer = setTimeout(() => applySearch(pendingText), 200);
    return () => clearTimeout(timer);
  }, [pendingText, query.text, ready]);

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
  }, [store, ids, start, end, cardVersion, result.value]);

  const visibleEditions = ids
    .slice(visibleStart, visibleEnd)
    .flatMap((id) => {
      const card = displayCard(id);
      return card ? [card.primaryEditionId] : [];
    })
    .join(",");

  useEffect(() => {
    const timer = setTimeout(() => {
      store.setViewport(
        visibleEditions ? visibleEditions.split(",").map(Number) : [],
      );
    }, 150);
    return () => clearTimeout(timer);
  }, [grid, store, top, visibleEditions]);

  useEffect(() => {
    return () => store.setViewport([]);
  }, [store]);

  const page = (
    <section
      ref={section}
      {...guard}
      data-select-mode={selectMode}
      onClickCapture={(event) => {
        guard.onClickCapture(event);
        if (event.isPropagationStopped()) return;
        if (
          held.current &&
          event.target instanceof Node &&
          held.current.contains(event.target)
        ) {
          held.current = null;
          event.preventDefault();
          event.stopPropagation();
          return;
        }
        if (
          event.target instanceof Element &&
          event.target.closest(".quick-trigger")
        ) {
          cancelClick();
          pendingOpen.current = undefined;
        }
      }}
      onPointerOver={trackHover}
      onPointerMove={(event) => {
        const start = press.current;
        if (
          start &&
          (start.pointer !== event.pointerId ||
            Math.hypot(event.clientX - start.x, event.clientY - start.y) > 6)
        )
          cancelPress();
        trackHover(event);
      }}
      onPointerUpCapture={(event) => {
        guard.onPointerUpCapture(event);
        cancelPress();
      }}
      onPointerCancel={cancelPress}
      onContextMenuCapture={(event) => {
        if (
          held.current &&
          event.target instanceof Node &&
          held.current.contains(event.target)
        ) {
          event.preventDefault();
          event.stopPropagation();
        }
      }}
      onPointerOut={(event) => {
        if (
          !(event.relatedTarget instanceof Node) ||
          !hovered.current?.tile.contains(event.relatedTarget)
        )
          hovered.current = null;
      }}
      onPointerLeave={() => {
        cancelPress();
        hovered.current = null;
      }}
      onWheelCapture={(event) => {
        guard.onWheelCapture(event);
        stopPositioning();
      }}
      onPointerDownCapture={(event) => {
        guard.onPointerDownCapture(event);
        if (!event.isPropagationStopped()) beginPress(event);
      }}
      onScrollCapture={(event) => {
        cancelPress();
        if (
          event.target instanceof HTMLElement &&
          event.target.matches(".virtual-scroll")
        ) {
          hovered.current = null;
          if (
            event.target.scrollTop !== expectedTop.current &&
            (revealWorkId ||
              event.target.scrollTop !== pendingPosition.current.applied)
          )
            stopPositioning();
          setQuick(undefined);
        }
      }}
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
        <span className="collection-total" role="status">
          {querying ? (
            <PendingQuery previous={result.value?.data.total} />
          ) : (
            result.value &&
            result.value.data.total.toLocaleString("zh-CN") + " 部作品"
          )}
        </span>
      </div>
      {ready && (
        <LibraryToolbar
          selectMode={selectMode}
          toggleSelectMode={() => {
            cancelClick();
            pendingOpen.current = undefined;
            if (selectMode) clearSelection();
            else setSelectMode(true);
          }}
          query={query}
          refresh={refresh}
          setTag={setTag}
          defaultExpand={defaultExpand}
          aliasOverride={filters.snapshot.aliasOverride}
          search={search}
          setSearch={setSearch}
          update={update}
          view={view}
          filterId={filterId}
          filterOpen={filterOpen}
          filterCount={conditions.length}
          toggleFilters={toggleFilters}
          setView={changeView}
          onReset={() => {
            update({
              ...defaultLibraryQuery,
              sort: query.sort,
              descending: query.descending,
              randomSeed: query.randomSeed,
            });
          }}
        />
      )}
      {ready && filterOpen && (
        <FilterBar
          id={filterId}
          query={query}
          roots={roots}
          seriesName={seriesName}
          facets={facets}
          allStatuses={counts?.allStatuses}
          update={update}
          setTag={setTag}
          setSeries={setSeries}
        />
      )}
      {ready && (
        <ActiveFilters
          actions={collectionActions?.(conditions.length > 0)}
          conditions={conditions}
          query={query}
          update={update}
          open={openFilters}
        />
      )}
      {ids.length > 0 &&
        (grid ? (
          <VirtualGrid
            selectMode={selectMode}
            cardVersion={cardVersion}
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
              <Tile
                actions={actions}
                card={displayCard(id)}
                store={store}
                preview={preview}
              />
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
              const card = displayCard(id);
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
                  <div className="row-book">
                    <Cover card={card} store={store} preview={preview} />
                    <button
                      className="row-title"
                      type="button"
                      title={card.title}
                    >
                      <GlossTitle
                        text={
                          titleOnly === "true"
                            ? cleanWorkTitle(card.title)
                            : card.title
                        }
                      />
                    </button>
                  </div>
                ),
                rating: <RatingCaption card={card} actions={actions} />,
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
        input={batchInput}
        autoTag={autoTag}
        workIds={currentResults ? workIds : emptyIds}
        refresh={refresh}
        clear={() => {
          clearSelection();
          window.focus();
        }}
      />
      {quick && (
        <QuickRating
          key={quick.card.id}
          quick={quick}
          close={closeQuick}
          pending={pendingRatings}
          saved={() => {
            setQuick((old) => (old === quick ? undefined : old));
            store.invalidate({
              updated: [quick.card.id],
              added: [],
              removed: [],
              reset: false,
            });
            result.reload();
          }}
        />
      )}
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
            { label: "刷新资料库", run: retryQuery },
            {
              label: grid ? "切换到文字列表" : "切换到封面墙",
              run: () => changeView(grid ? "list" : "grid"),
            },
            {
              label: filterOpen ? "收起筛选栏" : "展开筛选栏",
              run: toggleFilters,
            },
            {
              label: full ? "精简标题" : "显示完整标题",
              run: () => setFullTitles(full ? "false" : "true"),
            },
            {
              label: "清除全部筛选",
              icon: "eraser",
              disabledReason: conditions.length
                ? undefined
                : "当前没有筛选条件",
              run: () => update(clearedConditions),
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
        ) : queryError ? (
          <EmptyState title={errorMessage(queryError)}>
            {queryError.retryable && (
              <button type="button" onClick={retryQuery}>
                重试
              </button>
            )}
          </EmptyState>
        ) : hasRoots && scanningFound !== undefined ? (
          <EmptyState
            title={"正在扫描资料库…已发现 " + scanningFound + " 本"}
          />
        ) : querying ? null : result.value ? (
          <EmptyState title="没有符合条件的作品" />
        ) : (
          <p className="loading" role="status">
            正在读取资料库…
          </p>
        ))}
    </section>
  );
  return (
    <div style={{ display: "contents" }} {...searchGuard}>
      {page}
    </div>
  );
}
