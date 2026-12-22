import {
  useRef,
  useLayoutEffect,
  useEffect,
  useState,
  type ReactNode,
} from "react";
import {
  type Detail,
  type Card,
  type Identity,
  ApiError,
  createApi,
} from "./api";
import {
  scanQr,
  isNativeAndroid,
  notifyTheme,
  deviceIdentity,
  savePairing,
  waitNativeReady,
} from "./native";
import {
  Context,
  useCleanTitle,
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
import { MineView } from "./MineView";
import { usePosture } from "./posture";
import type { Series } from "./api";
import { WorkDetailView } from "./WorkDetailView";

import { Glyph, IconButton } from "./Icon";
import { version } from "../../package.json";
const tabs = ["书架", "收藏", "历史", "我的"] as const;
export function MobileShell({
  tab,
  select,
  children,
  theme = "system",
  cycle,
  status = "连接",
  detail = false,
  insideSeries = false,
  shelf,
}: {
  tab: number;
  select: (n: number) => void;
  children: ReactNode;
  theme?: Settings["theme"];
  status?: "连接" | "离线" | "异常";
  detail?: boolean;
  insideSeries?: boolean;
  shelf?: ReactNode;
  cycle?: () => void;
}) {
  const posture = usePosture();
  const shelfRoot = useRef<HTMLElement>(null);
  const lastTap = useRef(0);
  const [positions] = useState(
    () =>
      new WeakMap<
        HTMLElement,
        { top: number; distance: number; lockedUntil: number }
      >(),
  );
  const pressed = useRef(false);
  const gesture = useRef({ x: 0, y: 0, until: 0, moved: false });
  function start(x: number, y: number) {
    Object.assign(gesture.current, { x, y, moved: false });
  }
  function move(x: number, y: number) {
    const g = gesture.current;
    if (Math.hypot(g.x - x, g.y - y) > 10) {
      g.moved = true;
      g.until = Date.now() + 160;
    }
  }
  function lockToolbar(target: Element) {
    if (
      !target.closest(".tools,.pageBar,.segments,.shelfSurface h1,.seriesTitle")
    )
      return;
    const main = target.closest("main");
    if (!main) return;
    main.removeAttribute("data-collapsed");
    positions.set(main, {
      top: main.scrollTop,
      distance: 0,
      lockedUntil: Date.now() + 400,
    });
  }
  function goTop() {
    shelfRoot.current?.scrollTo?.({ top: 0, behavior: "smooth" });
  }
  function scroll(node: HTMLElement) {
    const top = Math.max(0, node.scrollTop);
    const p = positions.get(node) ?? { top: 0, distance: 0, lockedUntil: 0 };
    positions.set(node, p);
    if (top === p.top) return;
    gesture.current.until = Date.now() + 160;
    const locked = Date.now() < p.lockedUntil;
    p.distance = top > p.top && !locked ? p.distance + top - p.top : 0;
    if (top <= 56 || top < p.top || locked)
      node.removeAttribute("data-collapsed");
    else if (p.distance >= 48) node.dataset.collapsed = "true";
    p.top = top;
  }
  return (
    <div
      className="shell"
      data-posture={posture}
      onPointerDownCapture={(e) => {
        pressed.current = true;
        start(e.clientX, e.clientY);
        lockToolbar(e.target as Element);
      }}
      onPointerUpCapture={() => {
        pressed.current = false;
        if (gesture.current.moved) gesture.current.until = Date.now() + 160;
      }}
      onPointerCancelCapture={() => {
        pressed.current = false;
      }}
      onPointerMoveCapture={(e) => {
        if (pressed.current) move(e.clientX, e.clientY);
      }}
      onTouchStartCapture={(e) => {
        const t = e.touches[0];
        if (t) start(t.clientX, t.clientY);
        if (e.touches.length > 1) {
          gesture.current.moved = true;
          gesture.current.until = Date.now() + 160;
        }
      }}
      onTouchMoveCapture={(e) => {
        const t = e.touches[0];
        if (t) move(t.clientX, t.clientY);
      }}
      onTouchEndCapture={(e) => {
        const t = e.changedTouches?.[0];
        if (t) move(t.clientX, t.clientY);
        if (gesture.current.moved) gesture.current.until = Date.now() + 160;
      }}
      onScrollCapture={(e) => {
        const el = e.target as HTMLElement;
        if (detail)
          el.closest("main")?.style.setProperty(
            "--raised",
            String(Math.max(0, Math.min(1, el.scrollTop / 120))),
          );
        if (el.matches("main,.searchLayer")) {
          if (el.classList.contains("searchLayer"))
            gesture.current.until = Date.now() + 160;
          else if (!detail || el.querySelector(".authorPage")) scroll(el);
        }
      }}
      onChangeCapture={(e) => lockToolbar(e.target as Element)}
      onClickCapture={(e) => {
        const el = e.target as Element;
        lockToolbar(el);
        if (el.closest(".card") && Date.now() < gesture.current.until) {
          e.preventDefault();
          e.stopPropagation();
        }
      }}
    >
      {shelf && (
        <main ref={shelfRoot} hidden={detail} inert={detail}>
          {shelf}
          {!detail && children}
        </main>
      )}
      {(!shelf || detail) && (
        <main
          key={detail ? "detail" : insideSeries ? "series" : tab}
          className={detail ? "workPage" : undefined}
        >
          {!detail && tab !== 0 && !insideSeries && (
            <h1 className="pageBar">{tabs[tab]}</h1>
          )}
          {children}
        </main>
      )}
      <MiniPlayerSlot />
      <nav>
        <div className="destinations">
          {tabs.map((name, i) =>
            i === 2 && posture === "outer-portrait" ? null : (
              <button
                key={name}
                className="destination"
                aria-label={name}
                aria-current={tab === i ? "page" : undefined}
                onDoubleClick={i === 0 ? goTop : undefined}
                onClick={(e) => {
                  if (i === 0) {
                    const now = Date.now();
                    if (
                      lastTap.current &&
                      now - lastTap.current < 330 &&
                      e.detail !== 2
                    )
                      goTop();
                    lastTap.current = now;
                    if (tab === 0 && !detail) return;
                  } else lastTap.current = 0;
                  select(i);
                }}
              >
                <Glyph icon={name} active={tab === i} />
                <span>{name}</span>
              </button>
            ),
          )}
        </div>
        {posture.startsWith("inner") && (
          <div className="utilities">
            <IconButton
              icon={theme}
              label={"切换主题 · " + themes[theme]}
              onClick={cycle}
            />
            <IconButton icon="设置" onClick={() => select(4)} />
            <span
              role="status"
              className="connection"
              data-state={status}
              aria-label={
                { 连接: "已连接", 离线: "未连接", 异常: "连接异常" }[status]
              }
            >
              <Glyph icon={status} />
            </span>
          </div>
        )}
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
  useLayoutEffect(() => {
    const background = dark ? "#1c1d1f" : "#e9e9e6";
    document.body.style.backgroundColor = background;
    document.documentElement.style.backgroundColor = background;
    document.documentElement.style.colorScheme = dark ? "dark" : "light";
    notifyTheme(dark);
    document
      .querySelector('meta[name="theme-color"]')
      ?.setAttribute("content", background);
  }, [dark, theme]);
  return dark ? "dark" : "light";
}
export default function App() {
  const [settings, setSettings] = useState(preferences);
  const theme = useTheme(settings.theme);
  useEffect(() => {
    const root = document.documentElement;
    function pointer() {
      root.dataset.pointer = "true";
    }
    function keyboard() {
      delete root.dataset.pointer;
    }
    window.addEventListener("pointerdown", pointer, true);
    window.addEventListener("keydown", keyboard, true);
    return () => {
      window.removeEventListener("pointerdown", pointer, true);
      window.removeEventListener("keydown", keyboard, true);
      keyboard();
    };
  }, []);
  const [panel, setPanel] = useState(false);
  const [backLayers] = useState(() => new Map<BackLayer, () => void>());
  const [serverVersion, setVersion] = useState("");
  const [name, setName] = useState("本子管理器");
  const [identity, remember] = useState<Identity>({});
  const [online, network] = useState(navigator.onLine);
  useEffect(() => {
    function sync() {
      network(navigator.onLine);
    }
    window.addEventListener("online", sync);
    window.addEventListener("offline", sync);
    return () => {
      window.removeEventListener("online", sync);
      window.removeEventListener("offline", sync);
    };
  }, []);
  const cleanTitle = useCleanTitle();
  const [logged, setLogged] = useState<boolean>();
  const [series, setSeries] = useState<Series>();
  const [segment, setSegment] = useState(0);
  const [tab, setTab] = useState(0);
  const [filter, filterBy] = useState<{
    collectionId?: number;
    includeTags?: number[];
    label?: string;
  }>({});
  const [detail, setDetail] = useState<number>();
  const [preview, setPreview] = useState<{
    card: Card;
    sync: (work: Detail) => void;
  }>();
  const [shelfVersion, reloadShelf] = useState(0);
  const [revision, refresh] = useState(0);
  const [reader, open] = useState<Target>();
  const [error, report] = useState("");
  const [lockedUntil, lock] = useState(0);
  const [now, setNow] = useState(Date.now);
  const seconds = Math.max(0, Math.ceil((lockedUntil - now) / 1000));
  const [busy, setBusy] = useState(false);
  const [reachable, setReachable] = useState(true);
  function reset() {
    setPreview(undefined);
    remember({});
    setPanel(false);
    report("");
    setLogged(false);
    setDetail(undefined);
    open(undefined);
    setSeries(undefined);
    setSegment(0);
    setTab(0);
    filterBy({});
  }
  const [api] = useState(() => createApi(reset, setReachable));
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
        if (token) await waitNativeReady();
        if (!active) return;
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
        remember({
          role: server.role === undefined ? "admin" : server.role,
          userId: server.userId ?? 1,
        });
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
      if (!logged && !panel) return false;
      if (reader) {
        if (backLayers.has("menu")) backLayers.get("menu")?.();
        else exitReader();
      } else if (panel) {
        if (backLayers.has("settings")) backLayers.get("settings")?.();
        else setPanel(false);
      } else if (backLayers.has("drawer")) backLayers.get("drawer")?.();
      else if (backLayers.has("work")) backLayers.get("work")?.();
      else if (detail !== undefined) setDetail(undefined);
      else if (backLayers.has("library")) backLayers.get("library")?.();
      else if (
        tab === 2 &&
        window.innerWidth < 600 &&
        window.innerWidth <= window.innerHeight
      )
        select(3);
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
  function chooseSeries(seriesId: number, label: string) {
    select(1);
    setSegment(1);
    setSeries({ seriesId, name: label, workCount: 0 });
  }
  function logout() {
    return api.logout().then(reset, (e) => {
      setPanel(false);
      report(e.message);
    });
  }
  const status = !online
    ? "离线"
    : !reachable || error || seconds
      ? "异常"
      : logged
        ? "连接"
        : "离线";
  function select(n: number) {
    if (n === 4) {
      setPanel(true);
      return;
    }
    setPreview(undefined);
    setDetail(undefined);
    filterBy({});
    setSeries(undefined);
    setSegment(0);
    setTab(n);
  }
  return (
    <div className="mobile" data-theme={theme}>
      <Context.Provider
        value={{
          ...cleanTitle,
          identity,
          api,
          settings,
          update,
          open,
          backLayers,
        }}
      >
        <MediaPlayerProvider>
          <div inert={panel || !!reader} style={{ height: "100%" }}>
            <MobileShell
              insideSeries={tab === 1 && !!series}
              theme={settings.theme}
              cycle={() =>
                update({
                  theme: (
                    { system: "light", light: "dark", dark: "system" } as const
                  )[settings.theme],
                })
              }
              detail={online && detail !== undefined}
              shelf={
                logged && online && tab === 0 ? (
                  <LibraryView
                    key={JSON.stringify(filter) + ":" + shelfVersion}
                    initial={filter}
                    clear={() => filterBy({})}
                    hidden={detail !== undefined}
                    detail={(id, card, sync) => {
                      setPreview({ card, sync });
                      setDetail(id);
                    }}
                  />
                ) : undefined
              }
              status={status}
              tab={tab}
              select={(n) => {
                if ((logged && (online || n === 3)) || n === 4) select(n);
              }}
            >
              {logged === undefined ? (
                <p>正在连接…</p>
              ) : !logged || (!online && tab !== 3) ? (
                <form
                  className="login options"
                  onSubmit={async (e) => {
                    e.preventDefault();
                    if (busy || Date.now() < lockedUntil) return;
                    const address = String(
                      new FormData(e.currentTarget).get("address"),
                    ).trim();
                    if (address) {
                      try {
                        const url = new URL(address);
                        if (
                          !["http:", "https:"].includes(url.protocol) ||
                          url.username ||
                          url.password
                        )
                          throw Error();
                        if (url.origin !== location.origin) {
                          location.assign(url.origin + "/mobile/");
                          return;
                        }
                      } catch {
                        report("请输入有效的 HTTP 或 HTTPS 地址");
                        return;
                      }
                    }
                    const password = String(
                      new FormData(e.currentTarget).get("password"),
                    );
                    if (!online) return;
                    if (!password) {
                      report("请输入密码或 PIN");
                      return;
                    }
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
                      remember({
                        role: server.role === undefined ? "admin" : server.role,
                        userId: server.userId ?? 1,
                      });
                      setLogged(true);
                    } catch (err) {
                      fail(err);
                    } finally {
                      setBusy(false);
                    }
                  }}
                >
                  <h2>{name}</h2>
                  {!online && (
                    <p role="alert">网络已断开，请检查连接或切换服务器</p>
                  )}
                  {isNativeAndroid() && (
                    <button type="button" onClick={scanQr}>
                      <Glyph icon="扫码" /> 扫码连接
                    </button>
                  )}
                  <label>
                    服务器地址
                    <input
                      type="url"
                      name="address"
                      defaultValue={location.origin}
                    />
                  </label>
                  <label>
                    密码或 PIN
                    <input
                      name="password"
                      type="password"
                      autoComplete="current-password"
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
                  <small>更换地址后将先打开目标服务器，请在那里登录。</small>
                  <SwitchServer />
                </form>
              ) : (
                <>
                  {error && <p role="alert">{error}</p>}
                  {detail !== undefined ? (
                    <WorkDetailView
                      revision={revision}
                      id={detail}
                      deleted={(message) => {
                        setPreview(undefined);
                        setDetail(undefined);
                        reloadShelf((n) => n + 1);
                        if (message) report(message);
                      }}
                      {...(tab === 0 ? preview : {})}
                      back={() => setDetail(undefined)}
                      series={chooseSeries}
                      tag={(t) => {
                        select(0);
                        filterBy({ includeTags: [t.id], label: t.name });
                      }}
                    />
                  ) : tab === 0 ? null : tab === 1 ? (
                    <CollectionsView
                      segment={segment}
                      change={setSegment}
                      selected={series}
                      select={setSeries}
                      detail={setDetail}
                      choose={(c) => {
                        select(0);
                        filterBy({ collectionId: c.id, label: c.name });
                      }}
                    />
                  ) : tab === 2 ? (
                    <HistoryView key={revision} />
                  ) : (
                    <MineView
                      name={name}
                      status={status}
                      history={() => select(2)}
                      settings={() => select(4)}
                      logout={logout}
                    />
                  )}
                </>
              )}
            </MobileShell>
          </div>
          {panel && (
            <MobileSettingsView
              name={name}
              version={
                serverVersion ? "服务端 " + serverVersion : "应用 " + version
              }
              close={() => setPanel(false)}
              logout={logged ? logout : undefined}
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
    </div>
  );
}
