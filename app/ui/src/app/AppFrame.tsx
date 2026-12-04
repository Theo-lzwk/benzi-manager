import { useCallback, useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import type { PreviewCover } from "../components/Cover";
import { errorMessage, Toasts, type Notice } from "../components/Feedback";
import { Icon } from "../components/Icon";
import { DetailDrawer } from "../features/detail/DetailDrawer";
import { FoldersPage } from "../features/folders/FoldersPage";
import { LibraryPage } from "../features/library/LibraryPage";
import { RootsPage } from "../features/roots/RootsPage";
import {
  commands,
  EVENTS,
  toIpcError,
  type EditionId,
  type JobId,
  type JobsSummary,
  type LibraryChanged,
  type ScanProgress,
  type WorkId,
} from "../ipc";
import { FeedbackContext, useFeedback } from "../state/feedback";
import { LibraryStore } from "../state/libraryStore";
import { useIpcEvent } from "../state/useIpcEvent";
import { useResource } from "../state/useResource";
import { SettingsPage } from "./SettingsPage";
import { StatusBar } from "./StatusBar";

let nextNoticeId = 0;
const resetLibrary: LibraryChanged = {
  added: [],
  updated: [],
  removed: [],
  reset: true,
};

export function AppFrame({
  preview,
  openViewer,
}: {
  preview?: PreviewCover;
  openViewer?: (id: EditionId) => void;
}) {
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
      report: (failure: unknown) => {
        const error = toIpcError(failure);
        addNotice(errorMessage(error), error);
      },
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
      <Workspace preview={preview} openViewer={openViewer} />
      {host ? createPortal(toasts, host) : toasts}
    </FeedbackContext.Provider>
  );
}

type Page = "library" | "roots" | "folders" | "settings";

function Workspace({
  preview,
  openViewer,
}: {
  preview?: PreviewCover;
  openViewer?: (id: EditionId) => void;
}) {
  const { report, notify } = useFeedback();
  const info = useResource(commands.appInfo);
  const roots = useResource(commands.rootsList);
  const initialJobs = useResource(commands.jobsSummary);
  const [jobs, setJobs] = useState<JobsSummary>();
  const [scans, setScans] = useState<Map<JobId, ScanProgress>>(() => new Map());
  const [store] = useState(() => new LibraryStore(report));
  const [page, setPage] = useState<Page>("library");
  const [theme, setTheme] = useState<"dark" | "light">("dark");
  const [detail, setDetail] = useState<WorkId>();
  const [libraryRefresh, setLibraryRefresh] = useState(0);
  const [foldersRevision, setFoldersRevision] = useState(0);
  const [detailRefresh, setDetailRefresh] = useState(0);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);

  function changeLibrary(change: LibraryChanged) {
    store.invalidate(change);
    setLibraryRefresh((revision) => revision + 1);
    if (detail !== undefined) {
      if (change.removed.includes(detail)) setDetail(undefined);
      else if (change.reset || change.updated.includes(detail))
        setDetailRefresh((revision) => revision + 1);
    }
  }

  useIpcEvent(EVENTS.libraryChanged, changeLibrary);
  useIpcEvent(EVENTS.jobsSummary, setJobs);
  useIpcEvent(EVENTS.thumbReady, (payload) => store.ready(payload));
  useIpcEvent(EVENTS.scanProgress, (scan) => {
    setScans((current) => new Map(current).set(scan.jobId, scan));
  });
  useIpcEvent(EVENTS.scanFinished, (scan) => {
    setScans((current) => {
      const next = new Map(current);
      next.delete(scan.jobId);
      return next;
    });
    roots.reload();
    setFoldersRevision((revision) => revision + 1);
  });
  useIpcEvent(EVENTS.volumeChanged, () => {
    roots.reload();
    setFoldersRevision((revision) => revision + 1);
    changeLibrary(resetLibrary);
  });

  const databaseError =
    info.error &&
    ["database", "db_too_new", "migration_failed"].includes(info.error.code);
  const nav = [
    { id: "library", label: "资料库", icon: "library" },
    { id: "roots", label: "根目录", icon: "folder" },
    { id: "folders", label: "文件夹含义", icon: "meaning" },
    { id: "settings", label: "设置", icon: "settings" },
  ] as const;

  return (
    <div className="app-frame">
      <header className="top-bar">
        <div className="brand">
          <span className="brand-icon">
            <Icon name="library" />
          </span>
          <h1>
            本子管理器{" "}
            <span className="version">
              v{info.value?.version ?? __APP_VERSION__}
            </span>
          </h1>
        </div>
        <button
          type="button"
          className="theme-button"
          onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
        >
          <Icon name={theme === "dark" ? "light" : "dark"} />
          {theme === "dark" ? "切换到浅色" : "切换到深色"}
        </button>
      </header>
      {databaseError && (
        <div className="database-banner" role="alert">
          <Icon name="alert" />
          {info.error?.message}
        </div>
      )}
      <div className="workspace">
        <aside className="sidebar">
          <nav aria-label="主导航">
            {nav.map(({ id, label, icon }) => (
              <button
                key={id}
                type="button"
                aria-current={page === id ? "page" : undefined}
                onClick={() => setPage(id)}
              >
                <Icon name={icon} />
                {label}
              </button>
            ))}
          </nav>
        </aside>
        <main className="main-area">
          {page === "library" && (
            <LibraryPage
              store={store}
              refresh={libraryRefresh}
              hasRoots={roots.value && roots.value.length > 0}
              goToRoots={() => setPage("roots")}
              open={setDetail}
              preview={preview}
            />
          )}
          {page === "roots" && (
            <RootsPage
              roots={roots.value}
              error={roots.error}
              scanning={new Set([...scans.values()].map((scan) => scan.rootId))}
              reload={roots.reload}
              removed={() => changeLibrary(resetLibrary)}
            />
          )}
          {page === "folders" && (
            <FoldersPage roots={roots.value} revision={foldersRevision} />
          )}
          {page === "settings" && <SettingsPage info={info.value} />}
        </main>
      </div>
      <StatusBar
        scans={[...scans.values()]}
        jobs={jobs ?? initialJobs.value}
        roots={roots.value}
      />
      {detail !== undefined && (
        <DetailDrawer
          key={detail}
          workId={detail}
          store={store}
          refresh={detailRefresh}
          close={() => setDetail(undefined)}
          preview={preview}
          openViewer={openViewer ?? (() => notify("查看器尚未实现"))}
          onChanged={(id) => {
            store.invalidate({
              added: [],
              removed: [],
              updated: [id],
              reset: false,
            });
            setLibraryRefresh((revision) => revision + 1);
          }}
        />
      )}
    </div>
  );
}
