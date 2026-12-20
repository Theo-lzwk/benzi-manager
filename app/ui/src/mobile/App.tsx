import { useEffect, useState, type ReactNode } from "react";
import { ApiError, createApi } from "./api";
import { isNativeAndroid, savePairing } from "./native";
import {
  Context,
  defaults,
  Resource,
  type Settings,
  type Target,
} from "./shared";
import { MediaPlayerProvider, MiniPlayerSlot } from "./media/MiniPlayerSlot";
import { MediaViewerRouter } from "./media/MediaViewerRouter";
import { MobileSettingsView, SwitchServer } from "./MobileSettingsView";
import { LibraryView } from "./LibraryView";
import { CollectionsView } from "./CollectionsView";
import { HistoryView } from "./HistoryView";
import { FavoritesView } from "./FavoritesView";
import { WorkDetailView } from "./WorkDetailView";

const tabs = ["书架", "合集", "历史", "收藏", "设置"];
const paths = [
  "M3 4h4v16H3zM10 4v16M14 5l4-1 4 15-4 1z",
  "M3 7h18v14H3zM6 3h12M9 12h6",
  "M3 12a9 9 0 1 0 3-7L3 8m0-5v5h5m4-1v6l3 2",
  "M12 21 3 12C-2 4 7 0 12 7c5-7 14-3 9 5Z",
  "M3 6h5m4 0h9M3 17h10m4 0h4M8 4h4v4H8zM13 15h4v4h-4z",
];
export function MobileShell({
  tab,
  select,
  children,
}: {
  tab: number;
  select: (n: number) => void;
  children: ReactNode;
}) {
  return (
    <div className="shell">
      <main key={tab}>
        <h1>{tabs[tab]}</h1>
        {children}
      </main>
      <MiniPlayerSlot />
      <nav>
        {tabs.map((name, i) => (
          <button
            key={name}
            aria-current={tab === i ? "page" : undefined}
            onClick={() => select(i)}
          >
            <svg viewBox="0 0 24 24" aria-hidden>
              <path d={paths[i]} />
            </svg>
            {name}
          </button>
        ))}
      </nav>
    </div>
  );
}
function preferences(): Settings {
  try {
    return {
      ...defaults,
      ...JSON.parse(localStorage.getItem("mobile.settings") || "{}"),
    };
  } catch {
    return defaults;
  }
}
const device = () => (isNativeAndroid() ? "Android" : "移动浏览器");
export default function App() {
  const [settings, setSettings] = useState(preferences);
  const [name, setName] = useState("本子管理器");
  const [logged, setLogged] = useState<boolean>();
  const [tab, setTab] = useState(0);
  const [filter, filterBy] = useState<{
    collectionId?: number;
    includeTags?: number[];
    label?: string;
  }>({});
  const [detail, setDetail] = useState<number>();
  const [revision, refresh] = useState(0);
  const [reader, open] = useState<Target>();
  const [error, report] = useState("");
  const [lockedUntil, lock] = useState(0);
  const [now, setNow] = useState(Date.now);
  const seconds = Math.max(0, Math.ceil((lockedUntil - now) / 1000));
  const [busy, setBusy] = useState(false);
  function reset() {
    report("");
    setLogged(false);
    setDetail(undefined);
    open(undefined);
    setTab(0);
    filterBy({});
  }
  const [api] = useState(() => createApi(reset));
  function fail(e: unknown) {
    setLogged(false);
    if (e instanceof ApiError && e.status === 429) {
      const time = Date.now();
      setNow(time);
      lock(time + (e.retryAfterSec || 60) * 1000);
      report("");
      return;
    }
    report(e instanceof Error ? e.message : "连接失败");
  }
  useEffect(() => {
    const params = new URLSearchParams(location.search);
    const token = params.get("pair");
    let active = true;
    async function start() {
      try {
        const server = await (token ? api.pair(token, device()) : api.me());
        if (!active) return;
        if (token) {
          history.replaceState(null, "", location.pathname + location.hash);
          savePairing(location.origin, params.get("name") || server.serverName);
        }
        setName(server.serverName);
        setLogged(true);
      } catch (e) {
        if (!active) return;
        if (!token && e instanceof ApiError && e.status === 401)
          setLogged(false);
        else {
          if (token)
            history.replaceState(null, "", location.pathname + location.hash);
          fail(e);
        }
        api
          .health()
          .then((s) => {
            if (active) setName(s.serverName);
          })
          .catch(() => {});
      }
    }
    void start();
    return () => {
      active = false;
    };
  }, [api]);
  useEffect(() => {
    if (!lockedUntil) return;
    const tick = () => {
      const time = Date.now();
      setNow(time);
      if (time >= lockedUntil) lock(0);
    };
    const id = setInterval(tick, 1000);
    window.addEventListener("focus", tick);
    return () => {
      clearInterval(id);
      window.removeEventListener("focus", tick);
    };
  }, [lockedUntil]);
  function update(p: Partial<Settings>) {
    const next = { ...settings, ...p };
    setSettings(next);
    try {
      localStorage.setItem("mobile.settings", JSON.stringify(next));
    } catch {
      /* 临时浏览模式仍保留内存设置 */
    }
  }
  function select(n: number) {
    setDetail(undefined);
    filterBy({});
    setTab(n);
  }
  return (
    <div className="mobile" data-theme={settings.light ? "light" : "dark"}>
      {logged === undefined ? (
        <p>正在连接…</p>
      ) : !logged ? (
        <form
          className="login options"
          onSubmit={async (e) => {
            e.preventDefault();
            if (busy || Date.now() < lockedUntil) return;
            const password = String(
              new FormData(e.currentTarget).get("password"),
            );
            setBusy(true);
            report("");
            try {
              const server = await api.login(password, device());
              setName(server.serverName);
              setLogged(true);
            } catch (err) {
              fail(err);
            } finally {
              setBusy(false);
            }
          }}
        >
          <h1>{name}</h1>
          <label>
            密码或 PIN
            <input
              name="password"
              type="password"
              autoComplete="current-password"
              required
            />
          </label>
          {seconds ? (
            <p role="alert">{seconds} 秒后可重试</p>
          ) : (
            error && <p role="alert">{error}</p>
          )}
          <button className="primary" disabled={busy || seconds > 0}>
            登录
          </button>
          <SwitchServer />
        </form>
      ) : (
        <Context.Provider value={{ api, settings, update, open }}>
          <MediaPlayerProvider>
            <MobileShell tab={tab} select={select}>
              {error && <p role="alert">{error}</p>}
              {detail !== undefined ? (
                <WorkDetailView
                  key={revision}
                  id={detail}
                  back={() => setDetail(undefined)}
                  tag={(t) => {
                    select(0);
                    filterBy({ includeTags: [t.id], label: t.name });
                  }}
                />
              ) : tab === 0 ? (
                <LibraryView
                  key={JSON.stringify(filter)}
                  initial={filter}
                  clear={() => filterBy({})}
                  detail={setDetail}
                />
              ) : tab === 1 ? (
                <CollectionsView
                  choose={(c) => {
                    select(0);
                    filterBy({ collectionId: c.id, label: c.name });
                  }}
                />
              ) : tab === 2 ? (
                <HistoryView key={revision} />
              ) : tab === 3 ? (
                <FavoritesView key={revision} />
              ) : (
                <MobileSettingsView
                  name={name}
                  logout={() =>
                    api.logout().then(reset, (e) => report(e.message))
                  }
                />
              )}
            </MobileShell>
            {reader && (
              <div className="viewer">
                <button onClick={() => open(undefined)}>返回</button>
                <Resource load={() => api.getWorkDetail(reader.workId)}>
                  {(work) => (
                    <MediaViewerRouter
                      work={work}
                      target={reader}
                      exit={() => {
                        open(undefined);
                        refresh((v) => v + 1);
                      }}
                    />
                  )}
                </Resource>
              </div>
            )}
          </MediaPlayerProvider>
        </Context.Provider>
      )}
    </div>
  );
}
