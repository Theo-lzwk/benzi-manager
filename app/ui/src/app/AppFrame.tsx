import { displayVersion } from "./displayVersion";
import { desktop } from "../ipc/desktop";
import type { StartupResult } from "../state/desktopStartup";
import {
  deferNoteNavigation,
  readScene,
  useLibraryScene,
} from "../state/departure";
import {
  LibraryProvider,
  LibraryChoices,
  LibraryMenu,
  useLibraryCatalog,
} from "../features/libraries/LibraryMenu";
import { forgetRoots, requestedRoots } from "../features/libraries/catalog";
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

import type { PreviewCover } from "../components/Cover";
import { suppressBrowserMenu } from "../components/editable";
import {
  Modal,
  reportFailure,
  Toasts,
  type Notice,
} from "../components/Feedback";
import { Icon } from "../components/Icon";
import { WorkCountWidth } from "../components/WorkCount";
import { DetailPage } from "../features/detail/DetailPage";
import {
  createNoteSession,
  NoteRecovery,
} from "../features/detail/NoteRecovery";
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
import { useBlockWrites } from "../features/tags/BlockWrites";
import { TagSettingsPage } from "../features/tags/TagSettingsPage";
import { setThumbLoadingPaused } from "../components/thumbCache";
import { Viewer, type ViewerHandle } from "../features/viewer/Viewer";
import {
  commands,
  EVENTS,
  type EditionId,
  type AppInfo,
  type IpcError,
  type JobId,
  type JobsSummary,
  type LibraryChanged,
  type ScanProgress,
  type ServicesStatus,
  type WorkCard,
  type WorkId,
  syncCaption,
} from "../ipc";
import { activeLayer, dismissLayer } from "../components/activeLayer";
import {
  createModalStack,
  FeedbackContext,
  useFeedback,
} from "../state/feedback";
import { LibraryStore } from "../state/libraryStore";
import {
  defaultLibraryQuery,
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

export function AppFrame({
  preview,
  startup,
}: {
  preview?: PreviewCover;
  startup?: StartupResult;
}) {
  useEffect(() => {
    document.addEventListener("contextmenu", suppressBrowserMenu);
    return () =>
      document.removeEventListener("contextmenu", suppressBrowserMenu);
  }, []);
  const [notices, setNotices] = useState<Notice[]>([]);
  const [host, setHost] = useState<HTMLElement>();
  const addNotice = useCallback(
    (message: string, error?: Notice["error"], source?: object) => {
      const notice = { id: ++nextNoticeId, message, error, source };
      setNotices((current) => [
        ...current
          .filter(
            // 指定来源的短提示只按同一请求替换，不能按文案合并不同请求。
            (existing) =>
              source || existing.source
                ? source !== existing.source
                : existing.message !== message ||
                  existing.error?.detail !== error?.detail,
          )
          .slice(-3),
        notice,
      ]);
    },
    [],
  );
  const dismiss = useCallback((id: number | object) => {
    setNotices((current) =>
      current.filter((item) => item.id !== id && item.source !== id),
    );
  }, []);
  const feedback = useMemo(() => {
    // 切库或退出可能再次转报同一笔显式登记过的写入失败。只认当前
    // 反馈上下文收到的那个对象，一次性消费，其他 report 保持原样。
    const reported = new WeakSet<object>();
    return {
      report: (failure: unknown) => {
        if (failure && typeof failure === "object" && reported.delete(failure))
          return;
        reportFailure(failure, addNotice);
      },
      reportFrom: (failure: unknown, source: object) =>
        reportFailure(failure, (message, error) => {
          reported.add(error);
          addNotice(message, error, source);
        }),
      notify: (message: string, source?: object) =>
        addNotice(message, undefined, source),
      dismissNotice: dismiss,
      ...createModalStack(setHost),
    };
  }, [addNotice, dismiss]);
  const toasts = <Toasts notices={notices} dismiss={dismiss} />;
  const initial = desktop();
  const fault = startup?.fault ?? initial.fault;

  return (
    <FeedbackContext.Provider value={feedback}>
      {!initial.context || fault ? (
        <LibraryProvider fault={!!fault}>
          <StartupPage error={fault} />
        </LibraryProvider>
      ) : (
        <Workspace
          preview={preview}
          initial={startup?.info}
          warning={startup?.warning}
        />
      )}
      {host ? createPortal(toasts, host) : toasts}
    </FeedbackContext.Provider>
  );
}

function TitleBar({ version }: { version?: string }) {
  return (
    <header className="top-bar" data-tauri-drag-region="">
      <LibraryMenu />
      <div className="brand" data-tauri-drag-region="deep">
        <h1>
          本子管理器 <span className="version">{displayVersion(version)}</span>
        </h1>
      </div>
      <WindowControls />
    </header>
  );
}

function startupTitle(
  error: IpcError | null,
  blocked: IpcError | undefined,
  canChoose: boolean | undefined,
) {
  if (error?.code === "db_too_new") return "请升级本子管理器";
  if (blocked) return "无法核实资料库列表";
  if (error) return "无法打开资料库";
  if (canChoose === undefined) return "正在读取资料库…";
  return canChoose ? "选择资料库" : "暂无可用资料库";
}

function StartupPage({ error }: { error: IpcError | null }) {
  const { report } = useFeedback();
  const viewer = useRef<ViewerHandle>(null);
  const { version, updateUnavailable, context } = desktop();
  const choices = useLibraryCatalog();
  const blocked = choices?.error;
  const libraries = choices?.list?.libraries;
  const canChoose = libraries?.some(
    (entry) => !entry.unavailable && entry.libraryUid !== context?.libraryUid,
  );
  const title = startupTitle(error, blocked, canChoose);
  return (
    <div className="app-frame">
      <TitleBar version={version} />
      <div className="workspace catalog-startup">
        <section
          className="empty-state startup-blocked"
          aria-label={error || blocked ? "启动错误" : title}
        >
          <Icon name={error || blocked ? "alert" : "folder"} />
          <h2>{title}</h2>
          {error && (
            <>
              <span role="alert">{error.message}</span>
              {error.detail && (
                <p
                  style={{
                    userSelect: "text",
                    overflowWrap: "anywhere",
                    whiteSpace: "pre-wrap",
                  }}
                >
                  {error.detail}
                </p>
              )}
            </>
          )}
          {blocked && (
            <div className="startup-guide" role="alert">
              {(blocked.message !== error?.message ||
                blocked.detail !== error?.detail) && (
                <div style={{ userSelect: "text", overflowWrap: "anywhere" }}>
                  {blocked.message}
                  {blocked.detail && <div>{blocked.detail}</div>}
                </div>
              )}
              请查看日志并确认数据目录可访问。若资料库登记损坏，请先退出并保留现有文件，修复登记后再启动。
            </div>
          )}
          {libraries && (
            <>
              {error && canChoose && <span>选择其他资料库</span>}
              <LibraryChoices />
            </>
          )}
          {updateUnavailable && (
            <div className="startup-guide">{updateUnavailable}</div>
          )}
          <div className="dialog-actions">
            {(error || blocked) && (
              <button
                type="button"
                onClick={() =>
                  void navigator.clipboard
                    .writeText(
                      [
                        error?.message,
                        error?.detail,
                        blocked?.message,
                        blocked?.detail,
                      ]
                        .filter(Boolean)
                        .join("\n"),
                    )
                    .catch(report)
                }
              >
                复制错误详情
              </button>
            )}
            {!blocked && error?.retryable && (
              <button type="button" onClick={() => window.location.reload()}>
                重试
              </button>
            )}
            <button
              type="button"
              onClick={() => void commands.appOpenLogs().catch(report)}
            >
              打开日志文件夹
            </button>
            <button
              type="button"
              onClick={() => void commands.appOpenDataDir().catch(report)}
            >
              打开数据目录
            </button>
            <button
              type="button"
              onClick={() =>
                void commands.appWindowClose({ action: "exit" }).catch(report)
              }
            >
              退出
            </button>
          </div>
        </section>
      </div>
      <WindowClose viewer={viewer} />
    </div>
  );
}

// 给原有文字操作提供本地图标，路径与 Icon 共用同一份 Material 资源。
const desktopIcons = Object.fromEntries(
  (
    [
      "save",
      "edit",
      "eraser",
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

function Workspace({
  preview,
  initial,
  warning,
}: {
  preview?: PreviewCover;
  initial?: AppInfo;
  warning?: string | null;
}) {
  const { report, notify, activeModal } = useFeedback();
  const loadInfo = useCallback(
    () => (initial ? Promise.resolve(initial) : commands.appInfo()),
    [initial],
  );
  const info = useResource(loadInfo);
  const [services, setServices] = useState<ServicesStatus>();
  const roots = useResource(commands.rootsList);
  const filters = useLibraryFilters(notify);
  const initialJobs = useResource(commands.jobsSummary);
  const [jobs, setJobs] = useState<JobsSummary>();
  const [{ scans, idleClears }, setScanState] = useState(() => ({
    scans: new Map<JobId, ScanProgress>(),
    // 同一批次收到进度和空闲摘要时，也记录本次清理以刷新根目录。
    idleClears: 0,
  }));
  const [store] = useState(() => new LibraryStore(report));
  const blockWrites = useBlockWrites();
  const [noteSession] = useState(createNoteSession);
  useEffect(() => store.watchSelection(), [store]);
  const pendingRatings = useRef(new Set<WorkId>());
  const [seriesId, selectSeries] = useState<number>();
  const [page, changePage] = useState<Page>(() =>
    requestedRoots() ? "roots" : readScene().page,
  );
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
  const loadSummary = useCallback(
    async () => ({
      summary: await commands.suggestionsSummary(),
      revision: suggestionsRevision,
    }),
    [suggestionsRevision],
  );
  const suggestions = useResource(loadSummary);
  const summary =
    suggestions.value?.revision === suggestionsRevision
      ? suggestions.value.summary
      : undefined;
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
  const suggestionTotal = summary?.total ?? 0;

  const [favoritesRevision, setFavoritesRevision] = useState(0);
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
  const [restorePosition, setRestorePosition] = useState<
    LibraryPosition | undefined
  >(() => readScene().position);
  const [topRequest, setTopRequest] = useState(0);
  const queryKey = JSON.stringify([
    filters.request,
    filters.snapshot.collectionId,
  ]);
  const lastLibraryPosition = useRef<
    { queryKey: string; position: LibraryPosition } | undefined
  >(undefined);
  useLibraryScene(
    page,
    readPosition,
    restorePosition,
    filters,
    lastLibraryPosition,
  );
  useEffect(forgetRoots, []);
  const [memory, setMemory] = useState<PageMemory>(() => readScene().memory);
  type Entry = {
    memory: PageMemory;
    seriesId?: number;
    page: Page;
    snapshot: typeof filters.snapshot;
    debouncedTo?: string;
    position?: LibraryPosition;
    libraryFilterCollapsed?: boolean;
  };
  function captureRegularPosition() {
    const scroll = document.querySelector<HTMLElement>(
      ".main-area :is(.collage-wall,.favorites-page,.home-scroll,.history-page,.detail-page,.tag-settings-page)",
    );
    if (scroll) captureScrollMemory(memory, scroll);
  }
  function currentEntry(snapshot = filters.historySnapshot()): Entry {
    // 尚在显示旧查询的作品时，其滚动位置不能用于新词。
    const changed = snapshot.query.text !== filters.query.text;
    const position = changed ? undefined : readPosition.current?.();
    captureRegularPosition();
    if (changed) lastLibraryPosition.current = undefined;
    else if (position) lastLibraryPosition.current = { queryKey, position };
    cancelReveal();
    return {
      page,
      seriesId,
      memory,
      snapshot,
      position,
      libraryFilterCollapsed,
    };
  }
  const back = useRef<Entry[]>([]);
  const forward = useRef<Entry[]>([]);

  const syncChangedTag = useEffectEvent((change: TagChange) => {
    filters.syncTag(change);
    if (!change.to) {
      for (const history of [
        memory,
        ...back.current.map((entry) => entry.memory),
        ...forward.current.map((entry) => entry.memory),
      ]) {
        const values = history.values;
        if (values.nameDraft?.sourceId === change.from.id)
          delete values.nameDraft;
        if (values.expandedTag?.id === change.from.id)
          delete values.expandedTag;
        if (history.scrollAnchor?.id === "tag-" + change.from.id)
          delete history.scrollAnchor;
      }
    }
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
  function remember(
    snapshot?: Entry["snapshot"],
    source?: "debounce" | "exact",
  ) {
    setReturnToTags(page === "tags");
    const entry = currentEntry(snapshot);
    forward.current = [];
    // 防抖已保存同一前词时，转为精确条件直接沿用那一步及其原滚动锚点。
    // 只核对刚提交当前查找词的相邻一步，其他停顿、手动操作和页面切换各自保留。
    const last = back.current.at(-1);
    if (
      source === "exact" &&
      last &&
      last.debouncedTo === filters.query.text &&
      entry.snapshot.query.text !== filters.query.text &&
      last.page === entry.page &&
      last.memory === entry.memory &&
      last.seriesId === entry.seriesId &&
      last.libraryFilterCollapsed === entry.libraryFilterCollapsed &&
      JSON.stringify(last.snapshot) === JSON.stringify(entry.snapshot)
    )
      return;
    if (source === "debounce") entry.debouncedTo = filters.search;
    back.current.push(entry);
    if (back.current.length > 20) back.current.shift();
  }

  function setPage(next: Page, force = false, collapseFilterBar = false) {
    if (filters.removing) return;
    if (next === page && !force && seriesId === undefined) return;
    if (deferNoteNavigation(() => setPage(next, force, collapseFilterBar)))
      return;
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

  function navigate(button: number, viaTagSidebar = false) {
    if (filters.removing) return;
    if (
      button === 3 &&
      !viaTagSidebar &&
      dismissLayer(activeLayer(activeModal?.()))
    )
      return;
    if (
      button === 4 &&
      document.querySelector(
        'dialog[open],.context-menu,.quick-rating,.toolbar-popover [aria-expanded="true"],.top-status [aria-expanded="true"],.tag-suggestions',
      )
    )
      return;
    if (deferNoteNavigation(() => navigate(button, viaTagSidebar))) return;
    const [from, to] = button === 3 ? [back, forward] : [forward, back];
    const entry = from.current.pop();
    if (!entry) return;
    to.current.push(currentEntry());
    setReturnToTags(back.current.at(-1)?.page === "tags");
    setMemory(entry.memory);
    setRestorePosition(entry.position);
    setDetail(undefined);
    // 侧栏切页复用 Tag 管理现场，保留资料库当前条件和未防抖的输入。
    if (!viaTagSidebar) filters.restoreSnapshot(entry.snapshot);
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
      if (event.type === "pointerdown") {
        // 不能让底层浮层把侧键当成外点。保留默认行为，后续 mousedown 才负责返回。
        if (document.querySelector("dialog[open]")) event.stopPropagation();
        return;
      }
      event.preventDefault();
      // 阅读器可能在按下时卸载，松开时只屏蔽 WebView 默认导航。
      if (event.type === "mousedown") navigateFromMouse(event.button);
    }
    const events = ["pointerdown", "mousedown", "mouseup", "auxclick"] as const;
    for (const type of events) window.addEventListener(type, intercept, true);
    return () => {
      for (const type of events)
        window.removeEventListener(type, intercept, true);
    };
  }, [reading]);

  const collections = useCollections(
    filters,
    libraryRefresh,
    page === "library",
    page === "collections",
    roots.value,
    (id) => {
      filters.forgetCollection(id);
      for (const entry of [...back.current, ...forward.current]) {
        if (entry.snapshot.collectionId === id)
          entry.snapshot = { ...entry.snapshot, collectionId: undefined };
      }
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
    if (!("seriesId" in target) && !filters.allowFilter(target)) return;
    filters.showOnly(target);
    if (!collapse) writeUiPref("filterBarOpen", "true");
    // 从更新后的筛选快照重新挂载，保留标签跳转前的检索现场。
    setJump((value) => value + 1);
    setDetail(undefined);
    setPage("library", true, collapse);
  }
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
        aria-current={page === id ? "page" : undefined}
        onClick={() => {
          if (id === "roots") roots.reload();
          if (id === "tags" && page === "library" && returnToTags) {
            navigate(3, true);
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
        {id === "duplicates" && duplicateCount > 0 && (
          <span className="sidebar-count">{duplicateCount}</span>
        )}
      </button>
    );
  }

  const workspace = (
    <div className="app-frame" data-narrow={collapsed} style={desktopIcons}>
      {filters.removing && (
        <Modal
          title="删除正式标签"
          className="confirm-dialog tag-settings-dialog"
          onClose={() => {}}
        >
          <h2>删除正式标签</h2>
          <p role="status">
            正在删除，请稍候。若 30 秒内没有收到结果，将重新读取列表供核对。
          </p>
          <div className="dialog-actions">
            <button disabled>取消</button>
          </div>
        </Modal>
      )}
      {/* Tauri 在拖动区处理单击拖动和双击最大化，自动跳过按钮。 */}
      <TitleBar version={info.value?.version} />
      <NoteRecovery session={noteSession} />
      {warning && (
        <div className="database-banner" role="alert">
          <Icon name="alert" />
          {warning}
        </div>
      )}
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
            {link("collections", "合集", "collections")}
            {link("favorites", "收藏", "bookmark")}
            {link("tags", "Tag 管理", "tag")}
            {!collapsed && (
              <button
                type="button"
                title="文件夹"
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
                    onShortcut={(target) => {
                      if (target === "series") {
                        setPage("series");
                        return;
                      }
                      if (target === "authors" || target === "tags") {
                        setTagSelection([]);
                        setPage("tags");
                        setMemory({
                          values: {
                            tagTab: "已有 Tag",
                            tagNamespace:
                              target === "authors" ? "author" : null,
                          },
                        });
                        return;
                      }
                      filters.restoreSnapshot({
                        query: {
                          ...defaultLibraryQuery,
                          expandAliases: filters.query.expandAliases,
                          sort:
                            target === "high"
                              ? "rating"
                              : target === "explore"
                                ? "random"
                                : "added",
                          randomSeed: target === "explore" ? Date.now() : null,
                        },
                        tags: [],
                        ready: true,
                      });
                      setPage("library", true);
                    }}
                    openPage={openDetail}
                    store={store}
                    preview={preview}
                    refresh={libraryRefresh + historyRefresh}
                    showLibrary={() => setPage("library")}
                    showHistory={() => setPage("history")}
                    open={setDetail}
                    openViewer={openViewer}
                  />
                </div>
              )}
              {page === "collections" && (
                <CollectionsPage
                  store={store}
                  preview={preview}
                  collections={collections}
                  choose={(item) => {
                    if (!item.tags.every(filters.allowFilter)) return;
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
                        commitSearch() {
                          // 只有防抖到期回到上个提交，显式操作均回到点击时的输入。
                          remember(filters.snapshot, "debounce");
                          filters.commitSearch();
                        },
                        update(fields) {
                          // 默认不扩展时，切到「只搜原词」也改变了本次搜索的选择。
                          const previous = {
                            ...filters.query,
                            expandAliases: filters.snapshot.aliasOverride,
                          };
                          if (
                            Object.entries(fields).some(
                              ([key, value]) =>
                                value !==
                                previous[key as keyof typeof previous],
                            )
                          )
                            remember();
                          filters.update(fields);
                        },
                        setTag(...args) {
                          if (!filters.allowFilter(args[0])) return;
                          remember(
                            filters.historySnapshot(args[2]),
                            args[2] ? "exact" : undefined,
                          );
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
              {page === "tags" && (
                <TagSettingsPage
                  writes={blockWrites}
                  prepareRemoval={filters.prepareTagRemoval}
                  pendingCount={suggestionTotal}
                  pendingPage={
                    <SuggestionsPage
                      summary={summary}
                      summaryFailed={!!suggestions.error}
                      revision={suggestionsRevision}
                      refresh={refreshSuggestions}
                      openDetail={setDetail}
                      preview={preview}
                    />
                  }
                  key={jump}
                  openReadingLink={(section) => {
                    // 仅阅读页的跨区链接建历史。普通页签、筛选和表内编辑仍留在本条目。
                    remember();
                    setMemory({
                      values: {
                        tagTab: section ? "词库与规则" : "自动打 Tag",
                        tagDictionary: section,
                      },
                    });
                    setJump((value) => value + 1);
                  }}
                  returnToReading={() => {
                    const previous = back.current.at(-1);
                    if (
                      previous?.page !== "tags" ||
                      previous.memory.values.tagTab !== "阅读中标签"
                    )
                      return false;
                    navigate(3);
                    return true;
                  }}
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
                  noteSession={noteSession}
                  readingVisible={!readingActive && detail === undefined}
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
                  onOpenTags={(tab) => {
                    setTagSelection([]);
                    setPage("tags");
                    if (tab) setMemory({ values: { tagTab: tab } });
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
          readingVisible={!readingActive}
          workId={detail}
          store={store}
          refresh={detailRefresh}
          suggestionsRevision={suggestionsRevision}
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
            suggestionsRevision,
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
  return (
    <LibraryProvider
      navigate={(target) => {
        setReading(undefined);
        setDetail(undefined);
        if (target === "roots") {
          roots.reload();
          setPage("roots");
          return;
        }
        expandSettingsGroups(["backup"]);
        setPage("settings", true);
        requestAnimationFrame(() =>
          document
            .querySelector('.settings-page [data-group="backup"]')
            ?.scrollIntoView?.({ block: "start" }),
        );
      }}
    >
      {workspace}
    </LibraryProvider>
  );
}
