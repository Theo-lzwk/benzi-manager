import { useEffect, useState, type ReactNode } from "react";
import { ApiError, createApi } from "./api";
import { notifyTheme, deviceIdentity, savePairing } from "./native";
import {
  Context,
  themes,
  defaults,
  Resource,
  type BackLayer,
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

import { IconButton } from "./Icon";
import { version } from "../../package.json";
const tabs = ["书架", "合集", "历史", "收藏"] as const;
export function MobileShell({
  tab,
  select,
  children,
  theme = "system",
  cycle,
}: {
  tab: number;
  select: (n: number) => void;
  children: ReactNode;
  theme?: Settings["theme"];
  cycle?: () => void;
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
          <IconButton
            key={name}
            icon={name}
            aria-current={tab === i ? "page" : undefined}
            onClick={() => select(i)}
          />
        ))}
        <span className="spacer" />
        <IconButton
          icon={theme}
          label={"切换主题 · " + themes[theme]}
          onClick={cycle}
        />
        <IconButton icon="设置" onClick={() => select(4)} />
      </nav>
    </div>
  );
}
function preferences(): Settings {
  try {
    const { light, ...saved } = JSON.parse(
      localStorage.getItem("mobile.settings") || "{}",
    );
    return {
      ...defaults,
      ...saved,
      theme: Object.hasOwn(themes, saved.theme)
        ? saved.theme
        : light == null
          ? "system"
          : light
            ? "light"
            : "dark",
    };
  } catch {
    return defaults;
  }
}
function useTheme(theme: Settings["theme"]) {
  const [media] = useState(() =>
    window.matchMedia?.("(prefers-color-scheme: dark)"),
  );
  const [systemDark, set] = useState(media?.matches ?? true);
  useEffect(() => {
    const change = () => set(media?.matches ?? true);
    media?.addEventListener("change", change);
    return () => media?.removeEventListener("change", change);
  }, [media]);
  const dark = theme === "system" ? systemDark : theme === "dark";
  useEffect(() => {
    notifyTheme(dark);
    document
      .querySelector('meta[name="theme-color"]')
      ?.setAttribute("content", dark ? "#0d0e12" : "#f7f8fa");
  }, [dark, theme]);
  return dark ? "dark" : "light";
}
export default function App() {
  const [settings, setSettings] = useState(preferences);
  const theme = useTheme(settings.theme);
  const [panel, setPanel] = useState(false);
  const [backLayers] = useState(() => new Map<BackLayer, () => void>());
  const [serverVersion, setVersion] = useState("");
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
    setPanel(false);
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
        const identity = token ? deviceIdentity() : undefined;
        const server = await (token && identity
          ? api.pair(token, identity.deviceName, identity.deviceId)
          : api.me());
        if (!active) return;
        if (token) {
          history.replaceState(null, "", location.pathname + location.hash);
          savePairing(location.origin, params.get("name") || server.serverName);
        }
        if ("appVersion" in server && typeof server.appVersion === "string")
          setVersion(server.appVersion);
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
            if (active) {
              setName(s.serverName);
              setVersion(s.appVersion);
            }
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
  function exitReader() {
    open(undefined);
    refresh((v) => v + 1);
  }
  useEffect(() => {
    function back() {
      if (!logged) return false;
      if (reader) {
        if (backLayers.has("menu")) backLayers.get("menu")?.();
        else exitReader();
      } else if (panel) {
        if (backLayers.has("settings")) backLayers.get("settings")?.();
        else setPanel(false);
      } else if (backLayers.has("drawer")) backLayers.get("drawer")?.();
      else if (detail !== undefined) setDetail(undefined);
      else if (backLayers.has("library")) backLayers.get("library")?.();
      else if (tab !== 0 || filter.label) select(0);
      else return false;
      return true;
    }
    function pressed(event: Event) {
      if (back()) event.preventDefault();
    }
    window.__BenziHandleBack = back;
    window.addEventListener("benzi:backPressed", pressed);
    return () => {
      delete window.__BenziHandleBack;
      window.removeEventListener("benzi:backPressed", pressed);
    };
  });
  function select(n: number) {
    if (n === 4) {
      setPanel(true);
      return;
    }
    setDetail(undefined);
    filterBy({});
    setTab(n);
  }
  return (
    <div className="mobile" data-theme={theme}>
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
              const identity = deviceIdentity();
              const server = await api.login(
                password,
                identity.deviceName,
                identity.deviceId,
              );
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
        <Context.Provider value={{ api, settings, update, open, backLayers }}>
          <MediaPlayerProvider>
            <MobileShell
              theme={settings.theme}
              cycle={() =>
                update({
                  theme: (
                    { system: "light", light: "dark", dark: "system" } as const
                  )[settings.theme],
                })
              }
              tab={tab}
              select={select}
            >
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
              ) : (
                <FavoritesView key={revision} />
              )}
            </MobileShell>
            {panel && (
              <MobileSettingsView
                name={name}
                version={
                  serverVersion ? "服务端 " + serverVersion : "应用 " + version
                }
                close={() => setPanel(false)}
                logout={() =>
                  api.logout().then(reset, (e) => {
                    setPanel(false);
                    report(e.message);
                  })
                }
              />
            )}

            {reader && (
              <div className="viewer">
                <IconButton icon="返回" label="退出查看" onClick={exitReader} />
                <Resource load={() => api.getWorkDetail(reader.workId)}>
                  {(work) => (
                    <MediaViewerRouter
                      work={work}
                      target={reader}
                      exit={exitReader}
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
