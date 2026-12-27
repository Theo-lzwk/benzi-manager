import { displayVersion } from "./displayVersion";
import { useAccent } from "../theme/accent";
import { materialIconPaths } from "../components/materialIcons";
import {
  captureScrollMemory,
  PageContent,
  type PageMemory,
} from "../state/pageMemory";
import { SeriesPage } from "../pages/SeriesPage";
import { CollectionsPage } from "../pages/CollectionsPage";
import { LibraryExtras } from "../components/ToolbarPopover";
import "../styles/desktop.css";
import { UpdateView, useUpdates } from "./UpdateSection";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  useCallback,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import appIcon from "../assets/app-icon.png";
import type { PreviewCover } from "../components/Cover";
import { suppressBrowserMenu } from "../components/editable";
import { reportFailure, Toasts, type Notice } from "../components/Feedback";
import { Icon } from "../components/Icon";
import { WorkCountWidth } from "../components/WorkCount";
import { DetailPage } from "../features/detail/DetailPage";
import { DetailDrawer } from "../features/detail/DetailDrawer";
import { FoldersPage } from "../features/folders/FoldersPage";
import { FavoritesPage } from "../features/favorites/FavoritesPage";
import { HomePage } from "../features/history/HomePage";
import { HistoryPage } from "../features/history/HistoryPage";
import { useCollections } from "../features/library/Collections";
import {
  LibraryPage,
  type LibraryPosition,
} from "../features/library/LibraryPage";
import {
  useLibraryFilters,
  syncFilterTag,
  type TagChange,
} from "../features/library/useLibraryFilters";
import { RootsPage } from "../features/roots/RootsPage";
import { DuplicatesPage } from "../features/duplicates/DuplicatesPage";
import { StatsPage } from "../features/stats/StatsPage";
import { SuggestionsPage } from "../features/suggestions/SuggestionsPage";
import { TagSettingsPage } from "../features/tags/TagSettingsPage";
import { setThumbLoadingPaused } from "../components/thumbCache";
import { Viewer, type ViewerHandle } from "../features/viewer/Viewer";
import {
  commands,
  EVENTS,
  type EditionId,
  type JobId,
  type JobsSummary,
  type LibraryChanged,
  type ScanProgress,
  type ServicesStatus,
  type WorkCard,
  type WorkId,
  syncCaption,
} from "../ipc";
import { FeedbackContext, useFeedback } from "../state/feedback";
import { LibraryStore } from "../state/libraryStore";
import {
  expandSettingsGroups,
  useUiPref,
  useSidebarGroup,
  writeUiPref,
} from "../state/uiPrefs";
import { refreshGloss } from "../components/GlossTitle";
import { useIpcEvent } from "../state/useIpcEvent";
import { useResource } from "../state/useResource";
import { IndexCopyPrompt } from "./IndexCopyPrompt";
import { RemoteQuickPopover } from "./RemoteQuickPopover";
import { SettingsPage } from "./SettingsPage";
import { StatusBar } from "./StatusBar";
import { WindowClose } from "./WindowClose";

let nextNoticeId = 0;
const resetLibrary: LibraryChanged = {
  added: [],
  updated: [],
  removed: [],
  reset: true,
};

function nextFrames(count: number, callback: () => void) {
  let cancelled = false;
  let frame: number | undefined;
  function advance() {
    if (cancelled) return;
    if (count-- === 0) callback();
    else if (typeof requestAnimationFrame === "function")
      frame = requestAnimationFrame(advance);
    else queueMicrotask(advance);
  }
  advance();
  return () => {
    cancelled = true;
    if (frame !== undefined) cancelAnimationFrame(frame);
  };
}

function WindowControls() {
  const { report } = useFeedback();
  const [maximized, setMaximized] = useState(false);
  const current = useMemo(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    try {
      return getCurrentWindow();
    } catch {
      // 仅模拟 IPC 的环境没有窗口元数据。
      return undefined;
    }
  }, []);
  useEffect(() => {
    if (!current) return;
    let revision = 0;
    let disposed = false;
    const refresh = async () => {
      const request = ++revision;
      try {
        const value = await current.isMaximized();
        if (!disposed && request === revision) setMaximized(value);
      } catch (error) {
        console.debug("无法读取窗口状态", error);
      }
    };
    const listener = current.onResized(refresh).catch((failure: unknown) => {
      if (!disposed) report(failure);
    });
    void listener.then(() => {
      if (!disposed) void refresh();
    });
    return () => {
      disposed = true;
      void listener.then((unlisten) => unlisten?.()).catch(console.debug);
    };
  }, [current, report]);
  return (
    <div className="window-controls">
      <button
        type="button"
        aria-label="最小化"
        onClick={() => void current?.minimize().catch(report)}
      >
        <Icon name="minimize" />
      </button>
      <button
        type="button"
        aria-label={maximized ? "还原" : "最大化"}
        onClick={() => void current?.toggleMaximize().catch(report)}
      >
        <Icon name={maximized ? "restore" : "maximize"} />
      </button>
      <button
        type="button"
        aria-label="关闭窗口"
        onClick={() => void current?.close().catch(report)}
      >
        <Icon name="close" />
      </button>
    </div>
  );
}

function activeScanJobs(summary: JobsSummary) {
  return summary.phases.reduce(
    (count, { phase, running, queued }) =>
      phase === "scan" || phase === "verify" ? count + running + queued : count,
    0,
  );
}

export function AppFrame({ preview }: { preview?: PreviewCover }) {
  useEffect(() => {
    document.addEventListener("contextmenu", suppressBrowserMenu);
    return () =>
      document.removeEventListener("contextmenu", suppressBrowserMenu);
  }, []);
  const [notices, setNotices] = useState<Notice[]>([]);
  const [toastHosts, setToastHosts] = useState<HTMLElement[]>([]);
  const addNotice = useCallback((message: string, error?: Notice["error"]) => {
    const notice = { id: ++nextNoticeId, message, error };
    setNotices((current) => [
      ...current
        .filter(
          (existing) =>
            existing.message !== message ||
            existing.error?.detail !== error?.detail,
        )
        .slice(-3),
      notice,
    ]);
  }, []);
  const dismiss = useCallback((id: number) => {
    setNotices((current) => current.filter((item) => item.id !== id));
  }, []);
  const feedback = useMemo(
    () => ({
      report: (failure: unknown) => reportFailure(failure, addNotice),
      notify: (message: string) => addNotice(message),
      mountToasts: (host: HTMLElement) => {
        setToastHosts((hosts) => [...hosts, host]);
        return () =>
          setToastHosts((hosts) => hosts.filter((entry) => entry !== host));
      },
    }),
    [addNotice],
  );
  const toasts = <Toasts notices={notices} dismiss={dismiss} />;
  const host = toastHosts.at(-1);

  return (
    <FeedbackContext.Provider value={feedback}>
      <Workspace preview={preview} />
      {host ? createPortal(toasts, host) : toasts}
    </FeedbackContext.Provider>
  );
}

// 菜单和补全复用各自的 Escape 处理，原生对话框通过 cancel 关闭。
function dismissLayer() {
  const dialogs = document.querySelectorAll("dialog[open]");
  const root = dialogs.length ? dialogs[dialogs.length - 1] : document;
  const layer =
    root.querySelector(".quick-rating") ??
    Array.from(root.querySelectorAll(".context-menu")).at(-1) ??
    root.querySelector(".tag-suggestions")?.previousElementSibling ??
    root.querySelector('.top-status [aria-expanded="true"]') ??
    root.querySelector('.toolbar-popover [aria-expanded="true"]');
  if (layer) {
    layer.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "Escape",
        bubbles: true,
        cancelable: true,
      }),
    );
    return true;
  }
  if (root === document) {
    const back = document.querySelector<HTMLButtonElement>(".comparison-back");
    back?.click();
    return !!back;
  }
  root.dispatchEvent(new Event("cancel", { cancelable: true }));
  return true;
}

// 给原有文字操作提供本地图标，路径与 Icon 共用同一份 Material 资源。
const desktopIcons = Object.fromEntries(
  (
    [
      "save",
      "refresh",
      "reset",
      "history",
      "library",
      "filterFunnel",
      "tag",
      "heart",
      "search",
    ] as const
  ).map((name) => [
    "--glyph-" + name,
    'path("' + materialIconPaths[name] + '")',
  ]),
) as React.CSSProperties;

type Page =
  | { workId: WorkId }
  | "home"
  | "library"
  | "suggestions"
  | "tags"
  | "roots"
  | "folders"
  | "series"
  | "collections"
  | "favorites"
  | "history"
  | "duplicates"
  | "stats"
  | "settings";

function Workspace({ preview }: { preview?: PreviewCover }) {
  const { report, notify } = useFeedback();
  const info = useResource(commands.appInfo);
  const [services, setServices] = useState<ServicesStatus>();
  const roots = useResource(commands.rootsList);
  const filters = useLibraryFilters();
  const initialJobs = useResource(commands.jobsSummary);
  const [jobs, setJobs] = useState<JobsSummary>();
  const [{ scans, idleClears }, setScanState] = useState(() => ({
    scans: new Map<JobId, ScanProgress>(),
    // 同一批次收到进度和空闲摘要时，也记录本次清理以刷新根目录。
    idleClears: 0,
  }));
  const [store] = useState(() => new LibraryStore(report));
  const pendingRatings = useRef(new Set<WorkId>());
  const [seriesId, selectSeries] = useState<number>();
  const [page, changePage] = useState<Page>("home");
  const [theme, setTheme] = useUiPref("theme");
  const [accent] = useUiPref("accent");
  useAccent(accent, theme);
  const [sharpCorners] = useUiPref("sharpCorners");
  const [surface] = useUiPref("surfaceStyle");
  const [sidebar, setSidebar] = useUiPref("sidebar.collapsed");
  const collapsed = sidebar === "true";
  const sidebarLabel = collapsed ? "展开侧栏" : "收起侧栏";
  const themeLabel = theme === "dark" ? "切换到浅色" : "切换到深色";
  const [detail, setDetail] = useState<WorkId>();
  const [reading, setReading] = useState<{
    editionId: EditionId;
    workId?: WorkId;
    startPage?: number;
    title: string;
  }>();
  const readingActive = !!reading;
  useLayoutEffect(() => {
    if (!readingActive) return;
    setThumbLoadingPaused(true);
    return () => setThumbLoadingPaused(false);
  }, [readingActive]);
  const viewer = useRef<ViewerHandle>(null);
  const [lastSave, setLastSave] = useState<Promise<void>>();
  const [libraryRefresh, setLibraryRefresh] = useState(0);
  const [foldersRevision, setFoldersRevision] = useState(0);
  const [detailRefresh, setDetailRefresh] = useState(0);
  const [historyRefresh, setHistoryRefresh] = useState(0);
  const [suggestionsRevision, setSuggestionsRevision] = useState(0);
  const suggestions = useResource(
    commands.suggestionsSummary,
    suggestionsRevision,
  );
  const refreshSuggestions = useCallback(
    () => setSuggestionsRevision((revision) => revision + 1),
    [],
  );
  const showDuplicates = page === "duplicates";
  const loadDuplicates = useCallback(
    () =>
      commands.duplicatesList({ kind: null, includeIgnored: showDuplicates }),
    [showDuplicates],
  );
  const duplicates = useResource(loadDuplicates);
  const duplicateCount =
    duplicates.value?.filter((group) => !group.ignored).length ?? 0;
  const suggestionTotal = suggestions.value?.total ?? 0;

  const [favoritesRevision, setFavoritesRevision] = useState(0);
  const [collectionsRefresh, setCollectionsRefresh] = useState(0);
  useIpcEvent(EVENTS.glossUpdated, ({ texts }) => refreshGloss(texts));
  useIpcEvent(EVENTS.favoritesChanged, () =>
    setFavoritesRevision((n) => n + 1),
  );
  const nonce = useRef(0);
  const [revealWorkId, setRevealWorkId] = useState<{
    id: WorkId;
    nonce: number;
    ready: boolean;
  }>();
  const cancelReveal = useCallback(() => setRevealWorkId(undefined), []);
  function openViewer(
    editionId: EditionId,
    title: string,
    startPage?: number,
    workId = detail ?? (typeof page === "object" ? page.workId : undefined),
  ) {
    captureRegularPosition();
    cancelReveal();
    setDetail(undefined);
    setReading({ editionId, title, startPage, workId });
  }

  // 原生请求发出后即可能生效，连续切换时不能只看已更新的 DOM。
  const nativeRequested = useRef(false);
  useLayoutEffect(() => {
    const { dataset } = document.documentElement;
    dataset.theme = theme;
    dataset.sharpCorners = sharpCorners;
    const preference = window.matchMedia?.(
      "(prefers-reduced-transparency: reduce)",
    );
    let revision = 0;
    let cancelFrames: (() => void) | undefined;
    function synchronize() {
      cancelFrames?.();
      const request = ++revision;
      const effectiveSurface = preference?.matches ? "solid" : surface;
      const dark = theme === "dark";
      const sharp = sharpCorners === "true";
      dataset.surface = effectiveSurface;
      if (effectiveSurface === "solid" || effectiveSurface === "gradient") {
        const wait =
          nativeRequested.current || dataset.nativeBackdrop === "true";
        dataset.nativeBackdrop = "false";
        // 先让 WebView 提交不透明底色，再撤掉窗口材质。
        const disable = () => {
          nativeRequested.current = false;
          void syncCaption(dark, effectiveSurface, sharp);
        };
        if (wait) cancelFrames = nextFrames(2, disable);
        else disable();
        return;
      }
      nativeRequested.current = true;
      void syncCaption(dark, effectiveSurface, sharp).then((applied) => {
        if (request !== revision) return;
        if (!applied) {
          dataset.nativeBackdrop = "false";
          return;
        }
        cancelFrames = nextFrames(1, () => {
          if (request === revision) dataset.nativeBackdrop = "true";
        });
      });
    }
    synchronize();
    preference?.addEventListener?.("change", synchronize);
    return () => {
      revision++;
      cancelFrames?.();
      preference?.removeEventListener?.("change", synchronize);
    };
  }, [theme, surface, sharpCorners]);

  useLayoutEffect(() => {
    const { dataset } = document.documentElement;
    return () => {
      delete dataset.sharpCorners;
      delete dataset.surface;
      delete dataset.nativeBackdrop;
    };
  }, []);

  // 保存进度的更新事件和关闭回调可能先后抵达，重复失效时保留第一份可见卡片。
  const [previousCard, setPreviousCard] = useState<WorkCard>();
  useEffect(
    () =>
      store.subscribe(() => {
        setPreviousCard((previous) =>
          previous && store.getCard(previous.id) !== undefined
            ? undefined
            : previous,
        );
      }),
    [store],
  );
  function invalidateCards(change: LibraryChanged) {
    const id =
      change.updated.length === 1 && !change.reset
        ? change.updated[0]
        : undefined;
    if (id !== undefined && !change.removed.includes(id)) {
      const cached = store.getCard(id);
      setPreviousCard(
        (previous) => cached ?? (previous?.id === id ? previous : undefined),
      );
    } else setPreviousCard(undefined);
    store.invalidate(change);
  }
  function changeLibrary(change: LibraryChanged) {
    if (change.reset) roots.reload();
    invalidateCards(change);
    setLibraryRefresh((revision) => revision + 1);
    if (change.reset || change.removed.length > 0) refreshSuggestions();
    if (detail !== undefined && change.removed.includes(detail))
      setDetail(undefined);
    const visibleWork = typeof page === "object" ? page.workId : detail;
    if (
      change.reset ||
      reading ||
      (visibleWork !== undefined &&
        (change.updated.includes(visibleWork) ||
          change.removed.includes(visibleWork)))
    )
      setDetailRefresh((revision) => revision + 1);
  }

  useIpcEvent(EVENTS.libraryChanged, changeLibrary);
  useIpcEvent(
    EVENTS.suggestionsChanged,
    refreshSuggestions,
    true,
    refreshSuggestions,
  );
  useIpcEvent(
    EVENTS.appServices,
    setServices,
    info.value !== undefined,
    (active) => {
      if (info.value?.services.state !== "starting") return;
      // 启动可能在首次读取与订阅建立之间完成。
      void commands.appInfo().then(
        (latest) => {
          if (active()) setServices((current) => current ?? latest.services);
        },
        (error: unknown) => {
          if (active()) report(error);
        },
      );
    },
  );
  const currentJobs = jobs ?? initialJobs.value;
  function applySummary(summary: JobsSummary) {
    if (activeScanJobs(summary) === 0)
      setScanState((current) =>
        current.scans.size
          ? { scans: new Map(), idleClears: current.idleClears + 1 }
          : current,
      );
    setJobs(summary);
  }
  useIpcEvent(EVENTS.jobsSummary, applySummary);
  // 初始请求可能晚于事件返回，只在尚未收到摘要时采纳一次。
  if (!jobs && initialJobs.value) applySummary(initialJobs.value);

  const active = currentJobs ? activeScanJobs(currentJobs) : undefined;
  const running = currentJobs?.phases.reduce(
    (count, phase) =>
      phase.phase === "scan" || phase.phase === "verify"
        ? count + phase.running
        : count,
    0,
  );
  const hasScanningRoot = roots.value?.some((root) => root.scanning) ?? false;
  const previousScanState = useRef<{
    active: number;
    running: number;
    hasScanningRoot: boolean;
    idleClears: number;
  }>(undefined);
  const reloadRoots = roots.reload;
  useEffect(() => {
    if (active === undefined || running === undefined) return;
    const previous = previousScanState.current;
    const changed =
      previous !== undefined &&
      (previous.active !== active || previous.running !== running);
    const staleRoot =
      active === 0 &&
      hasScanningRoot &&
      (!previous?.hasScanningRoot || previous.idleClears !== idleClears);
    previousScanState.current = {
      active,
      running,
      hasScanningRoot,
      idleClears,
    };
    // 根目录标志对应运行中的任务；其他任务摘要变化不重复刷新陈旧标志。
    if (changed || staleRoot) reloadRoots();
  }, [active, running, hasScanningRoot, idleClears, reloadRoots]);
  useIpcEvent(EVENTS.thumbReady, (payload) => store.ready(payload));
  useIpcEvent(EVENTS.scanProgress, (scan) => {
    setScanState((current) => ({
      ...current,
      scans: new Map(current.scans).set(scan.jobId, scan),
    }));
  });
  useIpcEvent(EVENTS.scanFinished, (scan) => {
    duplicates.reload();
    setScanState((current) => {
      const next = new Map(current.scans);
      next.delete(scan.jobId);
      return { ...current, scans: next };
    });
    roots.reload();
    setFoldersRevision((revision) => revision + 1);
  });
  useIpcEvent(EVENTS.volumeChanged, () => {
    setFoldersRevision((revision) => revision + 1);
    changeLibrary(resetLibrary);
    setHistoryRefresh((revision) => revision + 1);
  });

  const scanProgress = [...scans.values()];
  const directoryScans = scanProgress.filter((scan) => scan.mode !== "verify");
  const scanningLibrary =
    directoryScans.length > 0 ||
    currentJobs?.phases.some(
      ({ phase, running, queued }) => phase === "scan" && running + queued > 0,
    );
  const scanningFound =
    scanningLibrary && roots.value?.every((root) => root.editionCount === 0)
      ? directoryScans.reduce((count, scan) => count + scan.editionsFound, 0)
      : undefined;
  const databaseError =
    info.error &&
    ["database", "db_too_new", "migration_failed"].includes(info.error.code);
  const startup =
    services ??
    info.value?.services ??
    (info.error?.code === "db_too_new"
      ? { state: "failed" as const, error: info.error }
      : undefined);
  const [automatic] = useUiPref("app.autoCheckUpdate");
  const updates = useUpdates(
    startup?.state === "ready" && automatic === "true",
  );
  const [tagSelection, setTagSelection] = useState<WorkId[]>([]);
  const [foldersOpen, toggleFolders] = useSidebarGroup("folders");
  const [jump, setJump] = useState(0);
  const [libraryFilterCollapsed, setLibraryFilterCollapsed] = useState(false);
  const readPosition = useRef<() => LibraryPosition>(null);
  const [restorePosition, setRestorePosition] = useState<LibraryPosition>();
  const [topRequest, setTopRequest] = useState(0);
  const queryKey = JSON.stringify([
    filters.request,
    filters.snapshot.collectionId,
  ]);
  const lastLibraryPosition = useRef<
    { queryKey: string; position: LibraryPosition } | undefined
  >(undefined);
  const [memory, setMemory] = useState<PageMemory>({ values: {} });
  type Entry = {
    memory: PageMemory;
    seriesId?: number;
    page: Page;
    snapshot: typeof filters.snapshot;
    position?: LibraryPosition;
    libraryFilterCollapsed?: boolean;
  };
  function captureRegularPosition() {
    const scroll = document.querySelector<HTMLElement>(
      ".main-area :is(.collage-wall,.favorites-page,.home-scroll,.history-page,.detail-page,.tag-settings-page)",
    );
    if (scroll) captureScrollMemory(memory, scroll);
  }
  function currentEntry(): Entry {
    const position = readPosition.current?.();
    captureRegularPosition();
    if (position) lastLibraryPosition.current = { queryKey, position };
    cancelReveal();
    return {
      page,
      seriesId,
      memory,
      snapshot: filters.snapshot,
      position,
      libraryFilterCollapsed,
    };
  }
  const back = useRef<Entry[]>([]);
  const forward = useRef<Entry[]>([]);

  const syncChangedTag = useEffectEvent((change: TagChange) => {
    filters.syncTag(change);
    for (const entry of [...back.current, ...forward.current]) {
      entry.snapshot = syncFilterTag(entry.snapshot, change);
    }
  });
  useEffect(() => {
    function onTagChanged(event: Event) {
      syncChangedTag((event as CustomEvent<TagChange>).detail);
    }
    window.addEventListener("benzi:tag-changed", onTagChanged);
    return () => window.removeEventListener("benzi:tag-changed", onTagChanged);
  }, []);

  function resetFilters() {
    lastLibraryPosition.current = undefined;
    setLibraryFilterCollapsed(false);
    const initial = filters.reset();
    // 保留页面顺序，避免前进或后退把已重置的筛选重新写入偏好。
    for (const entry of [...back.current, ...forward.current]) {
      entry.snapshot = initial;
      entry.position = undefined;
      entry.libraryFilterCollapsed = false;
    }
  }

  const [returnToTags, setReturnToTags] = useState(false);
  function remember() {
    setReturnToTags(page === "tags");
    back.current.push(currentEntry());
    if (back.current.length > 20) back.current.shift();
    forward.current = [];
  }

  function setPage(next: Page, force = false, collapseFilterBar = false) {
    if (next === page && !force && seriesId === undefined) return;
    remember();
    setMemory({ values: {} });
    const last = lastLibraryPosition.current;
    setRestorePosition(
      !force && next === "library" && last?.queryKey === queryKey
        ? last.position
        : undefined,
    );

    setLibraryFilterCollapsed(collapseFilterBar);
    selectSeries(undefined);
    changePage(next);
  }

  function openDetail(workId: WorkId) {
    setDetail(undefined);
    if (typeof page !== "object" || page.workId !== workId) setPage({ workId });
  }

  function navigate(button: number) {
    if (button === 3 && dismissLayer()) return;
    if (
      button === 4 &&
      document.querySelector(
        'dialog[open],.context-menu,.quick-rating,.toolbar-popover [aria-expanded="true"],.top-status [aria-expanded="true"],.tag-suggestions',
      )
    )
      return;
    const [from, to] = button === 3 ? [back, forward] : [forward, back];
    const entry = from.current.pop();
    if (!entry) return;
    to.current.push(currentEntry());
    setReturnToTags(back.current.at(-1)?.page === "tags");
    setMemory(entry.memory);
    setRestorePosition(entry.position);
    setDetail(undefined);
    filters.restoreSnapshot(entry.snapshot);
    setLibraryFilterCollapsed(Boolean(entry.libraryFilterCollapsed));
    setJump((value) => value + 1);
    selectSeries(entry.seriesId);
    changePage(entry.page);
  }
  const navigateFromMouse = useEffectEvent(navigate);

  useEffect(() => {
    if (reading) return;
    function intercept(event: MouseEvent) {
      if (event.button !== 3 && event.button !== 4) return;
      event.preventDefault();
      // 阅读器可能在按下时卸载，松开时只屏蔽 WebView 默认导航。
      if (event.type === "mousedown") navigateFromMouse(event.button);
    }
    const events = ["mousedown", "mouseup", "auxclick"] as const;
    for (const type of events) window.addEventListener(type, intercept, true);
    return () => {
      for (const type of events)
        window.removeEventListener(type, intercept, true);
    };
  }, [reading]);

  const collections = useCollections(
    filters,
    libraryRefresh + collectionsRefresh,
    page === "library",
    page === "collections",
    () => setPage("collections"),
    () => {
      setJump((value) => value + 1);
      setDetail(undefined);
      setPage("library", true);
    },
  );
  function showOnly(
    target: Parameters<typeof filters.showOnly>[0],
    options?: { collapseAuthorFilter?: boolean },
  ) {
    const collapse =
      !("seriesId" in target) &&
      target.namespace === "author" &&
      options?.collapseAuthorFilter !== false;
    filters.showOnly(target);
    if (!collapse) writeUiPref("filterBarOpen", "true");
    // 重新挂载以取消尚未提交的搜索及其防抖计时器。
    setJump((value) => value + 1);
    setDetail(undefined);
    setPage("library", true, collapse);
  }
  const count = suggestionTotal > 0 && (
    <span className="sidebar-count">{suggestionTotal}</span>
  );
  function link(
    id: Extract<Page, string>,
    label: string,
    icon: React.ComponentProps<typeof Icon>["name"],
  ) {
    return (
      <button
        type="button"
        title={id === "library" && !collapsed ? "双击回到顶部" : label}
        onDoubleClick={
          id === "library"
            ? () => {
                setPage("library");
                lastLibraryPosition.current = undefined;
                cancelReveal();
                setRestorePosition(undefined);
                setTopRequest((value) => value + 1);
              }
            : undefined
        }
        aria-label={collapsed ? label : undefined}
        aria-current={
          page === id && !(id === "library" && collections.highlighted)
            ? "page"
            : undefined
        }
        onClick={() => {
          if (id === "roots") roots.reload();
          if (id === "tags" && page === "library" && returnToTags) {
            navigate(3);
            return;
          }
          if (id === "tags" && page !== "tags") {
            setTagSelection([]);
          }
          setPage(id);
        }}
      >
        <Icon name={icon} />
        {!collapsed && label}
        {id === "suggestions" && count}
        {id === "duplicates" && duplicateCount > 0 && (
          <span className="sidebar-count">{duplicateCount}</span>
        )}
      </button>
    );
  }

  return (
    <div className="app-frame" data-narrow={collapsed} style={desktopIcons}>
      {/* Tauri 在拖动区处理单击拖动和双击最大化，自动跳过按钮。 */}
      <header className="top-bar" data-tauri-drag-region="">
        <div className="brand" data-tauri-drag-region="deep">
          <span className="brand-icon">
            <img src={appIcon} alt="" />
          </span>
          <h1>
            本子管理器{" "}
            <span className="version">
              {displayVersion(info.value?.version)}
            </span>
          </h1>
        </div>
        <WindowControls />
      </header>
      {databaseError && (
        <div className="database-banner" role="alert">
          <Icon name="alert" />
          {info.error?.message}
        </div>
      )}
      {collections.dialog}
      <div className="workspace">
        <aside className="sidebar" data-collapsed={collapsed}>
          <nav aria-label="主导航">
            {link("home", "主页", "home")}
            {link("library", "资料库", "library")}
            {link("history", "阅读历史", "history")}
            {link("series", "系列", "series")}
            {collections.sidebar}
            {link("favorites", "收藏", "bookmark")}
            {link("tags", "Tag 管理", "tag")}
            {link("suggestions", "待确认", "list")}
            {!collapsed && (
              <button
                type="button"
                aria-expanded={foldersOpen}
                aria-current={
                  !foldersOpen && (page === "roots" || page === "folders")
                    ? "page"
                    : undefined
                }
                onClick={toggleFolders}
              >
                <Icon name="chevron" />
                文件夹
              </button>
            )}
            {(collapsed || foldersOpen) && (
              <div className="sidebar-children">
                {link("roots", "根目录", "folder")}
                {link("folders", "文件夹含义", "meaning")}
              </div>
            )}
            {link("stats", "数据统计", "stats")}
            {link("duplicates", "重复作品", "duplicates")}
          </nav>
          <button
            type="button"
            className="sidebar-edge-toggle"
            aria-label={sidebarLabel}
            title={sidebarLabel}
            onClick={() => setSidebar(collapsed ? "false" : "true")}
          >
            <Icon name={collapsed ? "next" : "previous"} />
          </button>
          <div className="sidebar-actions">
            <button
              type="button"
              aria-label={themeLabel}
              title={themeLabel}
              onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
            >
              <Icon name={theme === "dark" ? "light" : "dark"} />
            </button>
            {startup?.state === "ready" && (
              <RemoteQuickPopover
                openSettings={() => {
                  expandSettingsGroups(["remote"]);
                  setPage("settings");
                  requestAnimationFrame(() =>
                    document
                      .querySelector('.settings-page [data-group="remote"]')
                      ?.closest(".settings-group")
                      ?.scrollIntoView?.({
                        behavior: "smooth",
                        block: "start",
                      }),
                  );
                }}
              />
            )}
            <button
              type="button"
              className="nav-settings"
              aria-label="设置"
              title="设置"
              aria-current={page === "settings" ? "page" : undefined}
              onClick={() => setPage("settings")}
            >
              <Icon name="settings" />
              {updates.result?.status === "available" && (
                <span className="nav-update-dot" title="发现新版本" />
              )}
            </button>
            <StatusBar
              scans={scanProgress}
              jobs={currentJobs}
              roots={roots.value}
              services={startup}
            />
          </div>
        </aside>
        <PageContent memory={memory}>
          {startup?.state === "failed" && (
            <section
              className="empty-state startup-blocked"
              aria-label="启动错误"
            >
              <Icon name="alert" />
              <h2>
                {startup.error?.code === "db_too_new"
                  ? "请升级本子管理器"
                  : "无法打开数据目录：" +
                    (startup.error?.message ?? "未知错误")}
              </h2>
              {startup.error?.detail && (
                <p
                  style={{
                    userSelect: "text",
                    overflowWrap: "anywhere",
                    whiteSpace: "pre-wrap",
                  }}
                >
                  {startup.error.detail}
                </p>
              )}
              <div className="startup-guide">
                {startup.error?.code === "db_too_new"
                  ? "此数据库由更高版本的程序创建。请升级后重新打开，保留现有数据目录。"
                  : "请检查数据目录的访问权限，或升级程序后重试。"}
              </div>
              <UpdateView {...updates} blocked />
              <div>
                <button
                  type="button"
                  onClick={() => void commands.appOpenDataDir().catch(report)}
                >
                  打开数据目录
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void commands
                      .appWindowClose({ action: "exit" })
                      .catch(report)
                  }
                >
                  退出
                </button>
              </div>
            </section>
          )}
          {startup?.state !== "failed" && (
            <>
              {page === "home" && (
                <div className="home-scroll">
                  <HomePage
                    openPage={openDetail}
                    store={store}
                    preview={preview}
                    refresh={libraryRefresh + historyRefresh}
                    showLibrary={() => setPage("library")}
                    showHistory={() => setPage("history")}
                    open={setDetail}
                    openViewer={openViewer}
                  />
                  <section className="recommend-queue" aria-label="推荐队列">
                    <h2>
                      <Icon name="star" />
                      推荐队列
                    </h2>
                    <p className="muted">
                      推荐功能尚未开放，未来的阅读推荐会显示在这里。
                    </p>
                  </section>
                </div>
              )}
              {page === "collections" && (
                <CollectionsPage
                  store={store}
                  preview={preview}
                  refresh={libraryRefresh + collectionsRefresh}
                  onChanged={() => setCollectionsRefresh((n) => n + 1)}
                  choose={(item) => {
                    filters.restoreSnapshot({
                      query: item.query,
                      aliasOverride: item.query.expandAliases,
                      collectionId: item.id,
                      tags: item.tags,
                      seriesName: item.seriesName ?? undefined,
                      ready: true,
                    });
                    for (const label of item.missingTags)
                      notify("合集里的 Tag「" + label + "」已不存在，已忽略");
                    setJump((n) => n + 1);
                    setPage("library", true);
                  }}
                />
              )}
              {page === "series" && (
                <SeriesPage
                  key={seriesId ?? "all"}
                  selected={seriesId}
                  deleted={(id) => {
                    for (const stack of [back, forward])
                      stack.current = stack.current.filter(
                        (entry) => entry.seriesId !== id,
                      );
                    if (seriesId === id) {
                      if (back.current.at(-1)?.page === "series")
                        back.current.pop();
                      selectSeries(undefined);
                    }
                  }}
                  select={(id) => {
                    if (id === undefined) navigate(3);
                    else {
                      setPage("series", true);
                      selectSeries(id);
                    }
                  }}
                  store={store}
                  pendingRatings={pendingRatings}
                  refresh={libraryRefresh}
                  preview={preview}
                  open={setDetail}
                  openPage={openDetail}
                  openViewer={openViewer}
                />
              )}
              {page === "library" && (
                <WorkCountWidth>
                  <LibraryExtras.Provider
                    value={{
                      reset: () => {
                        setLibraryFilterCollapsed(false);
                        filters.reset();
                        setJump((n) => n + 1);
                      },
                    }}
                  >
                    <LibraryPage
                      backToTags={returnToTags ? () => navigate(3) : undefined}
                      autoTag={(ids) => {
                        setTagSelection(ids);
                        setPage("tags");
                      }}
                      readPosition={readPosition}
                      pendingRatings={pendingRatings}
                      reading={readingActive}
                      topRequest={topRequest}
                      previousCard={previousCard}
                      revealWorkId={revealWorkId}
                      cancelReveal={cancelReveal}
                      restorePosition={restorePosition}
                      filterBarCollapsed={libraryFilterCollapsed}
                      clearFilterBarCollapsed={() =>
                        setLibraryFilterCollapsed(false)
                      }
                      openPage={openDetail}
                      key={jump}
                      store={store}
                      refresh={libraryRefresh}
                      roots={roots.value}
                      filters={{
                        ...filters,
                        update(fields) {
                          if (
                            Object.entries(fields).some(
                              ([key, value]) =>
                                value !==
                                filters.query[
                                  key as keyof typeof filters.query
                                ],
                            )
                          )
                            remember();
                          filters.update(fields);
                        },
                        setTag(...args) {
                          remember();
                          filters.setTag(...args);
                        },
                        setSeries(...args) {
                          if (args[0] !== filters.query.seriesId) remember();
                          filters.setSeries(...args);
                        },
                      }}
                      collectionActions={collections.actions}
                      scanningFound={scanningFound}
                      goToRoots={() => setPage("roots")}
                      open={setDetail}
                      openViewer={openViewer}
                      preview={preview}
                    />
                  </LibraryExtras.Provider>
                </WorkCountWidth>
              )}
              {page === "roots" && (
                <RootsPage
                  roots={roots.value}
                  error={roots.error}
                  scanning={new Set(scanProgress.map((scan) => scan.rootId))}
                  reload={roots.reload}
                  removed={() => changeLibrary(resetLibrary)}
                />
              )}
              {page === "suggestions" && (
                <SuggestionsPage
                  summary={suggestions.value}
                  revision={suggestionsRevision}
                  refresh={refreshSuggestions}
                  openDetail={setDetail}
                  preview={preview}
                />
              )}
              {page === "tags" && (
                <TagSettingsPage
                  selected={tagSelection}
                  onFilterTag={showOnly}
                  libraryRevision={libraryRefresh}
                  refreshSuggestions={refreshSuggestions}
                />
              )}
              {page === "folders" && (
                <FoldersPage roots={roots.value} revision={foldersRevision} />
              )}
              {page === "favorites" && (
                <FavoritesPage
                  revision={favoritesRevision + libraryRefresh}
                  openViewer={openViewer}
                  openDetail={openDetail}
                />
              )}
              {page === "history" && (
                <HistoryPage
                  key={historyRefresh}
                  openViewer={openViewer}
                  openDetail={openDetail}
                  preview={preview}
                />
              )}
              {page === "stats" && (
                <StatsPage
                  filterTag={(tag) =>
                    showOnly(tag, { collapseAuthorFilter: false })
                  }
                  openViewer={openViewer}
                />
              )}
              {showDuplicates && (
                <DuplicatesPage
                  store={store}
                  groups={duplicates.value}
                  error={duplicates.error}
                  reload={duplicates.reload}
                  onTrashed={(id) =>
                    changeLibrary({
                      ...resetLibrary,
                      reset: false,
                      updated: [id],
                    })
                  }
                  openViewer={openViewer}
                  openDetail={setDetail}
                  preview={preview}
                />
              )}
              {typeof page === "object" && (
                <DetailPage
                  key={page.workId}
                  workId={page.workId}
                  store={store}
                  refresh={detailRefresh}
                  suggestionsRevision={suggestionsRevision}
                  refreshSuggestions={refreshSuggestions}
                  close={() => navigate(3)}
                  onFilterTag={showOnly}
                  onFilterSeries={showOnly}
                  preview={preview}
                  openViewer={openViewer}
                  onChanged={(id) =>
                    changeLibrary({
                      added: [],
                      removed: [],
                      updated: [id],
                      reset: false,
                    })
                  }
                />
              )}
              {page === "settings" && (
                <SettingsPage
                  onOpenTags={() => {
                    setTagSelection([]);
                    setPage("tags");
                  }}
                  updates={<UpdateView {...updates} />}
                  info={info.value}
                  onReset={resetFilters}
                />
              )}
            </>
          )}
        </PageContent>
      </div>
      <IndexCopyPrompt roots={roots.value} reload={roots.reload} />
      {detail !== undefined && (
        <DetailDrawer
          key={detail}
          workId={detail}
          store={store}
          refresh={detailRefresh}
          close={() => setDetail(undefined)}
          onFilterTag={showOnly}
          preview={preview}
          openDetail={openDetail}
          openViewer={openViewer}
        />
      )}
      {reading !== undefined && (
        <Viewer
          key={`viewer-${reading.editionId}`}
          ref={viewer}
          drawer={{
            store,
            preview,
            refresh: detailRefresh,
            openDetail,
            onFilterTag: showOnly,

            onChanged: (id) =>
              changeLibrary({
                added: [],
                removed: [],
                updated: [id],
                reset: false,
              }),
          }}
          editionId={reading.editionId}
          title={reading.title}
          startPage={reading.startPage}
          favoritesRevision={favoritesRevision}
          openFavorites={() => {
            setDetail(undefined);
            setPage("favorites");
          }}
          previousSave={lastSave}
          onClose={(save) => {
            if (save) setLastSave(save);
            setReading(undefined);
            const token = ++nonce.current;
            if (page === "library" && reading.workId !== undefined)
              setRevealWorkId({
                id: reading.workId,
                nonce: token,
                ready: false,
              });
            void Promise.resolve(save).then(() => {
              setRevealWorkId((pending) =>
                pending?.nonce === token
                  ? { ...pending, ready: true }
                  : pending,
              );
              if (reading.workId !== undefined) {
                invalidateCards({
                  ...resetLibrary,
                  reset: false,
                  updated: [reading.workId],
                });
                store.ensure([reading.workId]);
              }
              setLibraryRefresh((revision) => revision + 1);
              setDetailRefresh((revision) => revision + 1);
              setHistoryRefresh((revision) => revision + 1);
            });
          }}
        />
      )}
      <WindowClose viewer={viewer} />
    </div>
  );
}
