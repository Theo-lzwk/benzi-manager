import { cleanWorkTitle } from "../../components/cleanTitle";
import { createPortal } from "react-dom";
import { Heart, Rating } from "../../components/Rating";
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
  type PointerEvent,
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

export type Quick = { card: WorkCard; trigger: HTMLButtonElement };
type QuickActions = { active?: WorkId; show: (next: Quick) => void };

function RatingCaption({
  card,
  actions,
}: {
  card: WorkCard;
  actions?: QuickActions;
}) {
  const caption = (
    <span className="rating-caption">
      <Heart fill={card.rating === null ? 0 : 1} />
      {card.rating}
    </span>
  );
  if (!actions) return card.rating === null ? null : caption;
  return (
    <button
      type="button"
      className="quick-trigger"
      title="快捷评分"
      aria-label="快捷评分"
      data-empty={card.rating === null}
      aria-expanded={actions.active === card.id}
      onKeyDown={(event) => event.stopPropagation()}
      onDoubleClick={(event) => event.stopPropagation()}
      onClick={(event) => {
        event.stopPropagation();
        actions.show({ card, trigger: event.currentTarget });
      }}
    >
      {caption}
    </button>
  );
}

export function QuickRating({
  quick,
  close,
  saved,
  pending,
}: {
  quick: Quick;
  close: () => void;
  saved: () => void;
  pending: React.RefObject<Set<WorkId>>;
}) {
  const { card, trigger } = quick;
  const panel = useRef<HTMLDivElement>(null);
  const [busy, setBusy] = useState(false);
  const { report } = useFeedback();
  useLayoutEffect(() => {
    const popup = panel.current!;
    const rect = trigger.getBoundingClientRect();
    const { width, height } = popup.getBoundingClientRect();
    popup.style.left =
      Math.max(8, Math.min(rect.left, innerWidth - width - 8)) + "px";
    popup.style.top =
      Math.max(
        8,
        rect.bottom + height + 12 > innerHeight
          ? rect.top - height - 4
          : rect.bottom + 4,
      ) + "px";
    popup.querySelector("button")?.focus({ preventScroll: true });
    function outside(event: Event) {
      if (
        event.target instanceof Node &&
        !trigger.contains(event.target) &&
        !popup.contains(event.target)
      )
        close();
    }
    function escape(event: globalThis.KeyboardEvent) {
      if (event.key === "Escape") {
        event.stopPropagation();
        close();
        trigger.focus({ preventScroll: true });
      }
    }
    document.addEventListener("keydown", escape, true);
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("click", outside, true);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("keydown", escape, true);
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("click", outside, true);
      window.removeEventListener("resize", close);
    };
  }, [trigger, close]);
  async function save(rating: number | null) {
    if (pending.current.has(card.id)) return;
    pending.current.add(card.id);
    setBusy(true);
    try {
      await commands.workSetRating({ workId: card.id, rating });
      saved();
    } catch (error) {
      report(error);
      setBusy(false);
    } finally {
      pending.current.delete(card.id);
    }
  }
  return createPortal(
    <div
      ref={panel}
      className="quick-rating"
      role="group"
      aria-label="快捷评分"
    >
      <Rating
        disabled={busy}
        value={card.rating}
        onChange={(value) => void save(value)}
      />
      <button
        type="button"
        className="icon-action"
        title="清除评分"
        aria-label="清除评分"
        disabled={busy}
        onClick={() => void save(null)}
      >
        <Icon name="broom" />
      </button>
    </div>,
    document.body,
  );
}

export const Tile = memo(function Tile({
  card,
  store,
  preview,
  actions,
}: {
  actions?: QuickActions;
  card?: WorkCard | null;
  store: LibraryStore;
  preview?: PreviewCover;
}) {
  const [titleOnly] = useUiPref("display.titleOnly");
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
          <GlossTitle
            text={
              titleOnly === "true" ? cleanWorkTitle(card.title) : card.title
            }
          />
        </span>
        <span className="tile-meta">
          <span>
            {formatLabels[card.format]} <span aria-hidden="true">·</span>{" "}
            {card.pageCount} 页
          </span>
          <RatingCaption card={card} actions={actions} />
        </span>
      </div>
    </>
  );
});

export type LibraryPosition = { view: LibraryView; top: number };

export function LibraryPage({
  readPosition,
  pendingRatings,
  restorePosition,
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
  readPosition?: React.Ref<() => LibraryPosition>;
  pendingRatings: React.RefObject<Set<WorkId>>;
  restorePosition?: LibraryPosition;
  reading?: boolean;
  topRequest?: number;
  previousCard?: WorkCard;
  revealWorkId?: {
    id: WorkId;
    nonce: number;
    ready: boolean;
  };
  cancelReveal?: () => void;
  store: LibraryStore;
  refresh: number;
  roots?: RootDto[];
  filters: LibraryFilters;
  collectionActions?: (hasConditions: boolean) => React.ReactNode;
  scanningFound?: number;
  goToRoots: () => void;
  openPage?: (id: WorkId) => void;
  open: (id: WorkId | undefined) => void;
  openViewer: (
    id: EditionId,
    title: string,
    startPage?: number,
    workId?: WorkId,
  ) => void;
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
  const result = useResource(
    queryLibrary,
    refresh,
    ready ? store.scheduleQuery : skipQuery,
  );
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
      document.querySelector("dialog[open], [role=menu]") ||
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
  const listHeight = full ? 3 * lineHeight + 16 + glossTop : LIST_ROW_HEIGHT;
  const window = useVirtualWindow(
    ids.length,
    grid ? tileHeight : listHeight,
    grid ? TILE_WIDTH : undefined,
    TILE_GAP,
    grid && density !== "auto" ? Number(density) : undefined,
    grid && full ? ids : undefined,
    titleOnly,
  );
  const { start, end, visibleStart, visibleEnd, top, columns, setTop, rowTop } =
    window;
  useLayoutEffect(() => {
    hovered.current = null;
  }, [ids, query, view, reading]);
  const previous = useRef({
    value: result.value,
    ids,
    visibleEnd,
    visibleStart,
    offset: top - rowTop(visibleStart / columns),
  });

  // 历史位置只用于初始查询。等虚拟列表按实际视口宽度算好总高度再定位；
  // 完整标题模式在行高测量后总高度可能增长，若暂估高度截断了偏移则随高度增长补定位。
  const initialTopRequest = useRef(topRequest);
  const pendingPosition = useRef({
    query,
    view,
    top: restorePosition?.top,
    applied: undefined as number | undefined,
    tries: 0,
  });
  useLayoutEffect(() => {
    const pending = pendingPosition.current;
    if (
      query !== pending.query ||
      view !== pending.view ||
      topRequest !== initialTopRequest.current
    )
      pending.top = undefined;
    setTop(0);
  }, [query, view, setTop, topRequest]);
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
    if (result.error) {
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
    result.error,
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

  return (
    <section
      ref={section}
      data-select-mode={selectMode}
      onClickCapture={(event) => {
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
      onPointerUpCapture={cancelPress}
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
      onWheelCapture={stopPositioning}
      onPointerDownCapture={beginPress}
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
        {result.value && (
          <span className="collection-total">
            {result.value.data.total.toLocaleString("zh-CN")} 部作品
          </span>
        )}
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
