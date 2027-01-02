import { readAccent, useAccent } from "../theme/accent";
import { tagLabel } from "./tags";
import { BackButton } from "./MobileParts";
import {
  useRef,
  useCallback,
  useSyncExternalStore,
  useLayoutEffect,
  useEffect,
  useState,
  type ReactNode,
} from "react";
import {
  type Detail,
  type Card,
  type Session,
  type LibraryOption,
  ApiError,
} from "./api";
import {
  scanQr,
  isNativeAndroid,
  notifyTheme,
  deviceIdentity,
  savePairing,
  waitNativeReady,
  subscribeQrResult,
} from "./native";
import {
  Context,
  themes,
  surfaces,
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
import {
  isShelf,
  Navigation,
  readingStart,
  Route,
  type Page,
  type SegmentIndex,
  type SegmentState,
} from "./navigation";
import { AuthorView } from "./LibraryView";
import {
  capture,
  hasAnchorCards,
  isScrollRestorePending,
  syncScrolledAttr,
  useScrollAnchor,
} from "./scrollAnchor";
import { ReadingTagsServer } from "./readingTags";
import { WorkDetailView } from "./WorkDetailView";

import { Glyph, IconButton } from "./Icon";
import {
  LibraryMenu,
  LibraryRecovery,
  MobileLibraries,
} from "./MobileLibraries";
import {
  MobileLibrarySession,
  type BoundLibrary,
} from "./MobileLibrarySession";
import {
  guardLeave,
  cancelLeave,
  clearDraft,
  LeaveDialog,
} from "./media/leave";
const tabs = ["书架", "收藏", "历史", "我的"] as const;
const pageTitles = ["书架", "收藏", "阅读历史", "我的"] as const;
const BAR_HIDE_MAX = 48;
// 主书架上栏在渐变结束后完整跟随 192px，继续上划 144px 才完全收起。
const SHELF_FOLLOW = 192;
const SHELF_HIDE_DISTANCE = 144;
type BarPosition = {
  top: number;
  hide: number;
  shelfHide?: number;
  revealing?: boolean;
  lockedUntil: number;
  snapTimer?: number;
};
function needsSnap(p: BarPosition) {
  return [p.hide, p.shelfHide ?? 0].some((v) => v > 0 && v < BAR_HIDE_MAX);
}
export function MobileShell({
  tab,
  select,
  children,
  theme = "system",
  cycle,
  status = "连接",
  detail = false,
  homeShelf,
  insideSeries = false,
  segment,
  pageKey,
  shelves = [],
}: {
  tab: number;
  select: (n: number) => void;
  children: ReactNode;
  theme?: Settings["theme"];
  status?: "连接" | "离线" | "异常";
  detail?: boolean;
  homeShelf?: boolean;
  insideSeries?: boolean;
  segment?: number;
  pageKey?: string;
  shelves?: { key: string; hidden: boolean; content: ReactNode }[];
  cycle?: () => void;
}) {
  const isHomeShelf = homeShelf ?? (tab === 0 && !detail);
  const posture = usePosture();
  const shellRef = useRef<HTMLDivElement>(null);
  const shelfRoot = useRef<HTMLElement>(null);
  const activeMain = useRef<HTMLElement | null>(null);
  const lastTap = useRef(0);
  const blockDblClickUntil = useRef(0);
  const [positions] = useState(() => new WeakMap<HTMLElement, BarPosition>());
  const pressed = useRef(false);
  const gesture = useRef({ x: 0, y: 0, until: 0, moved: false });
  function applyBarHide(node: HTMLElement, hide: number, toolbar = hide) {
    node.style.setProperty("--bar-hide", (toolbar / BAR_HIDE_MAX).toFixed(4));
    if (toolbar >= BAR_HIDE_MAX) node.dataset.collapsed = "true";
    else node.removeAttribute("data-collapsed");
    shellRef.current?.style.setProperty(
      "--bar-hide",
      (hide / BAR_HIDE_MAX).toFixed(4),
    );
  }
  function clearSnap(node: HTMLElement) {
    const p = positions.get(node);
    if (p?.snapTimer != null) {
      window.clearTimeout(p.snapTimer);
      p.snapTimer = undefined;
    }
    node.removeAttribute("data-bar-snap");
    shellRef.current?.removeAttribute("data-bar-snap");
  }
  function snapBar(node: HTMLElement | null) {
    if (!node || node.hidden || !node.isConnected) return;
    const p = positions.get(node);
    if (!p || !needsSnap(p)) return;
    p.hide = p.hide >= BAR_HIDE_MAX / 2 ? BAR_HIDE_MAX : 0;
    if (p.shelfHide !== undefined)
      p.shelfHide =
        !p.revealing && p.shelfHide >= BAR_HIDE_MAX * 0.75 ? BAR_HIDE_MAX : 0;
    node.dataset.barSnap = "true";
    shellRef.current?.setAttribute("data-bar-snap", "true");
    applyBarHide(node, p.hide, p.shelfHide);
    if (p.snapTimer != null) window.clearTimeout(p.snapTimer);
    p.snapTimer = window.setTimeout(() => {
      node.removeAttribute("data-bar-snap");
      shellRef.current?.removeAttribute("data-bar-snap");
      p.snapTimer = undefined;
    }, 240);
  }
  useLayoutEffect(() => {
    lastTap.current = 0;
    if (!isHomeShelf) blockDblClickUntil.current = Date.now() + 600;
    const shell = shellRef.current;
    if (!shell) return;
    shell.style.setProperty("--bar-hide", "0");
    shell.removeAttribute("data-bar-snap");
    const main = shell.querySelector(
      "main:not([hidden])",
    ) as HTMLElement | null;
    activeMain.current = main;
    if (main) {
      if (detail) main.style.removeProperty("--raised");
      const p = positions.get(main);
      if (p) {
        if (main !== shelfRoot.current) {
          p.hide = 0;
          if (segment !== undefined) p.lockedUntil = Date.now() + 400;
        }
        p.top = Math.max(0, main.scrollTop);
      } else if (segment !== undefined && main !== shelfRoot.current) {
        positions.set(main, {
          top: Math.max(0, main.scrollTop),
          hide: 0,
          lockedUntil: Date.now() + 400,
        });
      }
      applyBarHide(main, p?.hide ?? 0, p?.shelfHide);
      syncScrolledAttr(main);
    }
  }, [tab, detail, isHomeShelf, insideSeries, segment, pageKey, positions]);
  useEffect(() => {
    const main = activeMain.current;
    if (main) {
      const p = positions.get(main);
      const currentTop = Math.max(0, main.scrollTop);
      if (p) p.top = currentTop;
      else if (currentTop > 0)
        positions.set(main, { top: currentTop, hide: 0, lockedUntil: 0 });
      if (detail) {
        if (main.scrollTop > 0)
          main.style.setProperty(
            "--raised",
            String(Math.max(0, Math.min(1, main.scrollTop / 120))),
          );
        else main.style.removeProperty("--raised");
      }
    }
    syncScrolledAttr(main);
  }, [tab, detail, isHomeShelf, insideSeries, segment, pageKey, positions]);
  useEffect(() => {
    const shell = shellRef.current;
    if (!shell) return;
    const onScrollEnd = (e: Event) => {
      const el = e.target as HTMLElement | null;
      if (
        el?.matches?.("main:not([hidden])") &&
        (!detail || el.querySelector(".authorPage"))
      )
        snapBar(el);
    };
    shell.addEventListener("scrollend", onScrollEnd, true);
    return () => shell.removeEventListener("scrollend", onScrollEnd, true);
  });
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
    clearSnap(main);
    applyBarHide(main, 0);
    positions.set(main, {
      top: main.scrollTop,
      hide: 0,
      lockedUntil: Date.now() + 400,
    });
  }
  function goTop() {
    if (!isHomeShelf) return;
    shelfRoot.current?.scrollTo?.({ top: 0, behavior: "smooth" });
  }
  function scroll(node: HTMLElement, hideAfter?: number) {
    activeMain.current = node;
    const top = Math.max(0, node.scrollTop);
    const p: BarPosition = positions.get(node) ?? {
      top: 0,
      hide: 0,
      lockedUntil: 0,
    };
    positions.set(node, p);
    if (top === p.top) return;
    gesture.current.until = Date.now() + 160;
    const locked = Date.now() < p.lockedUntil;
    clearSnap(node);
    function advance(current: number, threshold: number, distance: number) {
      if (locked || top <= threshold) return 0;
      const delta = top - Math.max(p.top, threshold);
      const step = delta > 0 ? (delta * BAR_HIDE_MAX) / distance : delta;
      return Math.max(0, Math.min(BAR_HIDE_MAX, current + step));
    }
    // 底栏和其他页面沿用原触发点与速度。反向时上栏直接跟手恢复。
    p.hide =
      hideAfter === undefined && top <= 56
        ? 0
        : advance(p.hide, hideAfter ?? 0, BAR_HIDE_MAX);
    if (hideAfter !== undefined) {
      p.revealing = top < p.top;
      p.shelfHide = advance(
        p.shelfHide ?? 0,
        hideAfter + SHELF_FOLLOW,
        SHELF_HIDE_DISTANCE,
      );
    }
    applyBarHide(node, p.hide, p.shelfHide);
    p.top = top;
  }
  function scheduleSnap() {
    const node = activeMain.current;
    if (!node) return;
    const p = positions.get(node);
    if (!p || !needsSnap(p)) return;
    if (p.snapTimer != null) window.clearTimeout(p.snapTimer);
    p.snapTimer = window.setTimeout(() => snapBar(node), 110);
  }
  return (
    <div
      ref={shellRef}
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
        scheduleSnap();
      }}
      onPointerCancelCapture={() => {
        pressed.current = false;
        scheduleSnap();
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
        scheduleSnap();
      }}
      onScrollCapture={(e) => {
        const el = e.target as HTMLElement;
        if (el.closest("main[hidden]")) return;
        if (detail && el.matches("main"))
          el.style.setProperty(
            "--raised",
            String(Math.max(0, Math.min(1, el.scrollTop / 120))),
          );
        if (el.matches("main,.searchLayer")) {
          const hideAfter = syncScrolledAttr(el);
          if (el.classList.contains("searchLayer"))
            gesture.current.until = Date.now() + 160;
          else if (!detail || el.querySelector(".authorPage"))
            scroll(el, hideAfter);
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
      {shelves.map(({ key, hidden, content }) => (
        <main
          key={key}
          ref={hidden ? undefined : shelfRoot}
          data-home-shelf={(!hidden && isHomeShelf) || undefined}
          hidden={hidden}
          inert={hidden}
        >
          {content}
          {!hidden && children}
        </main>
      ))}
      {!shelves.some((item) => !item.hidden) && (
        <main
          key={detail ? "detail" : insideSeries ? "series" : tab}
          className={detail ? "workPage" : undefined}
        >
          {!detail && tab !== 0 && !insideSeries && (
            <h1 className="pageBar">{pageTitles[tab]}</h1>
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
                onDoubleClick={
                  i === 0
                    ? () => {
                        if (
                          !isHomeShelf ||
                          Date.now() < blockDblClickUntil.current
                        ) {
                          blockDblClickUntil.current = 0;
                          lastTap.current = 0;
                          return;
                        }
                        lastTap.current = 0;
                        goTop();
                      }
                    : undefined
                }
                onClick={(e) => {
                  if (i === 0) {
                    if (!isHomeShelf) {
                      lastTap.current = 0;
                      blockDblClickUntil.current = Date.now() + 600;
                      select(0);
                      return;
                    }
                    const now = Date.now();
                    if (e.detail >= 2) return;
                    if (lastTap.current && now - lastTap.current < 330) {
                      lastTap.current = 0;
                      blockDblClickUntil.current = 0;
                      goTop();
                      return;
                    }
                    lastTap.current = now;
                    blockDblClickUntil.current = 0;
                    return;
                  }
                  lastTap.current = 0;
                  blockDblClickUntil.current = Date.now() + 600;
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
      // 旧 mobile.clean 只控制净化，只有显式开启完整标题才保留原文。
      fullTitle: saved.fullTitle === true,
      accent: readAccent(saved.accent),
      theme: Object.hasOwn(themes, saved.theme)
        ? saved.theme
        : light == null
          ? "system"
          : light
            ? "light"
            : "dark",
      surface: Object.hasOwn(surfaces, saved.surface) ? saved.surface : "solid",
    };
  } catch {
    return defaults;
  }
}
function useTheme(theme: Settings["theme"], surface: Settings["surface"]) {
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
    const background =
      surface === "gradient"
        ? dark
          ? "#1b212d"
          : "#e4ecf7"
        : dark
          ? "#1c1d1f"
          : "#e9e9e6";
    document.documentElement.dataset.theme = dark ? "dark" : "light";
    document.documentElement.dataset.surface = surface;
    document.body.style.backgroundColor =
      surface === "gradient" ? "transparent" : background;
    document.documentElement.style.backgroundColor =
      surface === "gradient" ? "" : background;
    document.documentElement.style.colorScheme = dark ? "dark" : "light";
    notifyTheme(dark);
    document
      .querySelector('meta[name="theme-color"]')
      ?.setAttribute("content", background);
    return () => {
      delete document.documentElement.dataset.theme;
      delete document.documentElement.dataset.surface;
      document.body.style.backgroundColor = "";
      document.documentElement.style.backgroundColor = "";
    };
  }, [dark, theme, surface]);
  return dark ? "dark" : "light";
}
function MobileRoute({
  serverId,
  nav,
  page,
  children,
}: {
  serverId: string;
  nav: Navigation;
  page: Page;
  children: ReactNode;
}) {
  return (
    <Route.Provider value={{ nav, page }}>
      <ReadingTagsServer.Provider value={serverId}>
        <MediaPlayerProvider>{children}</MediaPlayerProvider>
      </ReadingTagsServer.Provider>
    </Route.Provider>
  );
}

export default function App() {
  const [settings, setSettings] = useState(preferences);
  const theme = useTheme(settings.theme, settings.surface);
  useAccent(settings.accent, theme);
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
  const [empty] = useState(() => new Navigation());
  const [bound, setBound] = useState<BoundLibrary>();
  const nav = bound?.nav ?? empty;
  const pages = useSyncExternalStore(nav.subscribe, nav.stack);
  const page = pages.at(-1)!;
  const {
    panel = false,
    reader,
    detail,
    author,
    tab,
    series,
    segment = 0,
  } = page;
  const previous = pages.at(-2);

  useScrollAnchor(nav, page);
  function setPanel(panel: boolean) {
    nav.update(
      panel
        ? { panel }
        : { panel, category: undefined, settingsQuery: undefined },
    );
  }
  function open({ workId, editionId, page }: Target) {
    guardLeave(api, () =>
      nav.update({
        reader: {
          workId,
          editionId,
          page,
          takeStart: readingStart(Date.now()),
        },
      }),
    );
  }
  // 仅主动打开的导航项可发起首次自动采纳。重挂、恢复和阅读返回共用原页。
  const [detailEntries] = useState(() => new WeakSet<Page>());
  function setDetail(id: number) {
    const entry = { tab, detail: id };
    detailEntries.add(entry);
    nav.push(entry);
  }
  const [backLayers] = useState(() => new Map<BackLayer, Set<() => void>>());
  const [serverVersion, setVersion] = useState("");
  const [name, setName] = useState("本子管理器");
  const { selection, current } = bound ?? {};
  const identity = bound
    ? {
        role: current?.role ?? bound.server.role ?? "admin",
        userId: bound.server.userId ?? 1,
      }
    : {};
  const [menu, setMenu] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [checking, setChecking] = useState(false);
  const [libraryError, setLibraryError] = useState("");
  const [generation, renew] = useState(0);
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
  const [logged, setLogged] = useState<boolean>();
  const pairing = useRef(false);
  const pairRequest = useRef<Promise<unknown> | undefined>(undefined);
  const loggingOut = useRef(false);
  const loginPending = useRef(false);
  const loggedRef = useRef(logged);
  useEffect(() => {
    loggedRef.current = logged;
  }, [logged]);
  const [preview, setPreview] = useState<{
    card: Card;
    sync: (work: Detail) => void;
  }>();
  const [revision, refresh] = useState(0);

  const [error, report] = useState("");
  const [lockedUntil, lock] = useState(0);
  const [now, setNow] = useState(Date.now);
  const seconds = Math.max(0, Math.ceil((lockedUntil - now) / 1000));
  const [busy, setBusy] = useState(false);
  const [reachable, setReachable] = useState(true);
  const [session] = useState(() => {
    // 会话与其异步回调共用同一生命周期，渲染期间不读取授权状态。
    let revision = 0;
    let suspended = false;
    let last: BoundLibrary | undefined;
    const client = new MobileLibrarySession(
      (next) => {
        if (!next || last?.api !== next.api) {
          setPreview(undefined);
          setMenu(false);
          setSwitching(false);
          report("");
          renew((n) => n + 1);
        }
        last = next;
        if (next) setName(next.server.serverName);
        else setChecking(false);
        setBound(next);
      },
      () => {
        revision++;
        setLogged(false);
        report("");
      },
      setReachable,
      setLibraryError,
      () => {
        if (!suspended) setChecking(false);
        setLibraryError("");
      },
    );
    return {
      client,
      advance: () => ++revision,
      active: (attempt: number) => attempt === revision,
      isSuspended: () => suspended,
      suspend: (value: boolean) => {
        suspended = value;
      },
    };
  });
  const { client } = session;
  const { auth } = client;
  const api = bound?.api ?? auth;
  const activeApi = useRef(api);
  useLayoutEffect(() => {
    activeApi.current = api;
  }, [api]);
  const authenticate = useCallback(
    async (server: Session) => {
      session.advance();
      setLogged(true);
      report("");
      setLibraryError("");
      await client.authenticate(server);
    },
    [client, session, setLogged, report, setLibraryError],
  );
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
    let retry = false;
    function reconnect() {
      if (retry && !loggedRef.current) {
        retry = false;
        void start();
      }
    }
    async function start() {
      try {
        if (token) await waitNativeReady();
        if (!active) return;
        const identity = token ? deviceIdentity() : undefined;
        const server = await (token && identity
          ? auth.pair(token, identity.deviceName, identity.deviceId)
          : auth.me());
        if (!active) return;
        if (token) {
          history.replaceState(null, "", location.pathname + location.hash);
          savePairing(location.origin, params.get("name") || server.serverName);
        }
        if ("appVersion" in server && typeof server.appVersion === "string")
          setVersion(server.appVersion);
        await authenticate(server);
      } catch (e) {
        if (!active) return;
        if (!token && e instanceof ApiError && e.status === 401)
          setLogged(false);
        else {
          if (token)
            history.replaceState(null, "", location.pathname + location.hash);
          retry = !token && (!(e instanceof ApiError) || e.status >= 500);
          fail(e);
        }
        auth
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
    window.addEventListener("online", reconnect);
    return () => {
      window.removeEventListener("online", reconnect);
      active = false;
    };
  }, [auth, authenticate]);
  useEffect(() => {
    let active = true;
    const unsubscribe = subscribeQrResult(async (raw) => {
      let url: URL;
      try {
        url = new URL(raw.trim());
        if (
          !["http:", "https:"].includes(url.protocol) ||
          url.username ||
          url.password ||
          url.hash ||
          !["/mobile", "/mobile/"].includes(url.pathname) ||
          Array.from(url.searchParams.keys()).some(
            (k) => k !== "pair" && k !== "name",
          ) ||
          url.searchParams.getAll("pair").length !== 1 ||
          !url.searchParams.get("pair")?.trim()
        )
          throw Error();
      } catch {
        report("二维码不是有效的配对链接");
        return;
      }
      if (
        loggedRef.current &&
        !(await new Promise<boolean>((done) =>
          client.confirmExit(activeApi.current, done),
        ))
      )
        return;
      if (!active) return;
      if (url.origin !== location.origin) {
        client.clear();
        location.assign(url.href);
        return;
      }
      const pairToken = url.searchParams.get("pair")!.trim();
      if (pairing.current || loggingOut.current || loginPending.current) return;
      pairing.current = true;
      const attempt = session.advance();
      setBusy(true);
      report("");
      try {
        await waitNativeReady();
        if (!active || loggingOut.current || !session.active(attempt)) return;
        const id = deviceIdentity();
        client.clear();
        const request = auth.pair(pairToken, id.deviceName, id.deviceId);
        pairRequest.current = request;
        const server = await request;
        if (!active || loggingOut.current || !session.active(attempt)) return;
        savePairing(
          location.origin,
          url.searchParams.get("name") || server.serverName,
        );
        await authenticate(server);
      } catch (e) {
        if (!active || loggingOut.current || !session.active(attempt)) return;
        if (loggedRef.current) {
          report(e instanceof Error ? e.message : "扫码连接失败");
          void client.verify(true);
        } else fail(e);
      } finally {
        pairing.current = false;
        pairRequest.current = undefined;
        if (!loggingOut.current) setBusy(false);
      }
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, [auth, authenticate, client, session]);
  useEffect(() => {
    if (!logged) return;
    function verify() {
      if (
        document.visibilityState === "visible" &&
        navigator.onLine &&
        !pairing.current &&
        !loggingOut.current &&
        !loginPending.current
      )
        void client.verify();
    }
    function suspend() {
      if (!selection) return;
      session.suspend(true);
      setMenu(false);
      setChecking(true);
    }
    function resume() {
      if (document.visibilityState !== "visible") return suspend();
      if (session.isSuspended() && !pairing.current && !loggingOut.current) {
        session.suspend(false);
        void client.verify(true);
      } else verify();
    }
    const timer = window.setInterval(verify, selection ? 5000 : 60000);
    document.addEventListener("visibilitychange", resume);
    window.addEventListener("pagehide", suspend);
    window.addEventListener("pageshow", resume);
    window.addEventListener("focus", verify);
    window.addEventListener("online", verify);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", resume);
      window.removeEventListener("pagehide", suspend);
      window.removeEventListener("pageshow", resume);
      window.removeEventListener("focus", verify);
      window.removeEventListener("online", verify);
    };
  }, [logged, client, selection, session]);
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
    nav.update({ reader: undefined });
    refresh((v) => v + 1);
  }
  function back() {
    if (cancelLeave(api)) return true;
    if (switching || checking) return true;
    if (client.hasPendingChanges()) {
      client.confirmExit(api, () => {});
      return true;
    }
    if (menu) {
      setMenu(false);
      return true;
    }
    if (!logged && !panel) return false;
    const top = (name: BackLayer) =>
      Array.from(backLayers.get(name) ?? []).at(-1);
    const layer = reader
      ? top("menu")
      : panel
        ? top("settings")
        : (top("drawer") ?? top("work") ?? top("library"));
    if (layer) layer();
    else if (reader) guardLeave(api, exitReader);
    else if (panel) setPanel(false);
    else if (pages.length > 1) guardLeave(api, nav.pop);
    else return false;
    return true;
  }
  useLayoutEffect(() => {
    function pressed(event: Event) {
      if (back()) event.preventDefault();
    }
    // 浏览器历史只存一个无业务内容的返回落点，始终按当前会话处理。
    const nested =
      menu || reader || panel || pages.length > 1 || client.hasPendingChanges();
    function arm() {
      if (!history.state?.mobileBack)
        history.pushState({ mobileBack: true }, "");
    }
    if (nested) arm();
    function pop() {
      if (back()) arm();
    }
    window.addEventListener("popstate", pop);
    window.__BenziHandleBack = back;
    window.addEventListener("benzi:backPressed", pressed);
    return () => {
      window.removeEventListener("popstate", pop);
      delete window.__BenziHandleBack;
      window.removeEventListener("benzi:backPressed", pressed);
    };
  });
  function chooseSeries(seriesId: number, label: string) {
    nav.push({
      tab: 1,
      segment: 1,
      series: { seriesId, name: label, workCount: 0 },
    });
  }
  function guardExit(action: () => void) {
    client.confirmExit(api, (ok) => {
      if (ok) action();
    });
  }
  function logout() {
    guardExit(() => void signOut());
  }
  async function signOut() {
    if (loggingOut.current) return;
    loggingOut.current = true;
    session.advance();
    client.clear();
    setLogged(false);
    setBusy(true);
    try {
      // 先等待已发出的配对请求，避免它在注销后重新签发 Cookie。
      await pairRequest.current?.catch(() => {});
      await auth.logout();
    } catch (e) {
      report(e instanceof Error ? e.message : "退出登录失败");
    } finally {
      loggingOut.current = false;
      setBusy(false);
    }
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
    if (n === 0) {
      setPreview(undefined);
      nav.home();
      return;
    }
    if (n !== tab || detail || author || series || page.filter)
      nav.push({ tab: n });
  }
  function choose(item: LibraryOption) {
    if (!bound || switching || item.unavailable) return;
    if (item.libraryUid === current?.libraryUid) {
      setMenu(false);
      return;
    }
    const run = () => {
      setMenu(false);
      setLibraryError("");
      setSwitching(true);
      void client.choose(item, bound).finally(() => setSwitching(false));
    };
    guardExit(run);
  }
  function retry() {
    session.suspend(false);
    setLibraryError("");
    void client.verify(true);
  }
  function changeSegment(next: number) {
    if (next !== 0 && next !== 1 && next !== 2) return;
    const current: SegmentIndex =
      page.segment === 1 || page.segment === 2 ? page.segment : 0;
    if (next === current) return;

    const main = document.querySelector<HTMLElement>(
      ".mobile main:not([hidden])",
    );
    const surface = main?.querySelector<HTMLElement>(".searchLayer") ?? main;
    if (
      surface &&
      !isScrollRestorePending(surface) &&
      !(
        surface.scrollTop === 0 &&
        !hasAnchorCards(surface) &&
        (page.top || page.anchor)
      )
    ) {
      capture(surface, page);
    }

    const savedCurrent: SegmentState =
      current === 2
        ? {
            offset: page.offset,
            top: page.top,
            anchor: page.anchor,
          }
        : {
            sort: page.sort,
            desc: page.desc,
            query: current === 1 ? page.seriesQuery : page.query,
            top: page.top,
            anchor: page.anchor,
          };

    const nextStates: Partial<Record<SegmentIndex, SegmentState>> = {
      ...page.segmentStates,
      [current]: savedCurrent,
    };
    const target = nextStates[next];
    const patch: Partial<Page> = {
      segment: next,
      segmentStates: nextStates,
      top: target?.top ?? 0,
      anchor: target?.anchor,
    };
    if (next === 0) {
      patch.sort = target?.sort ?? "added";
      patch.desc = target?.desc ?? false;
      patch.query = target ? (target.query ?? "") : (page.query ?? "");
    } else if (next === 1) {
      patch.sort = target?.sort ?? "added";
      patch.desc = target?.desc ?? false;
      patch.seriesQuery = target
        ? (target.query ?? "")
        : (page.seriesQuery ?? "");
    } else {
      patch.offset = target ? (target.offset ?? 0) : (page.offset ?? 0);
    }
    nav.update(patch);
  }
  const landing =
    logged && (!bound || (selection && (!current || current.unavailable)));
  return (
    <div className="mobile" data-theme={theme} data-surface={settings.surface}>
      <Context.Provider
        value={{
          clean: !settings.fullTitle,
          identity,
          api,
          settings,
          resolvedTheme: theme,
          update,
          open,
          backLayers,
        }}
      >
        <LibraryMenu.Provider
          value={{
            current,
            open: menu,
            logout,
            show: () => {
              setMenu(true);
              setLibraryError("");
              void client.verify();
            },
            switchServer: (run) => {
              function leave() {
                client.clear();
                setLogged(false);
                run();
              }
              if (logged) guardExit(leave);
              else leave();
            },
          }}
        >
          {landing ? (
            checking ? null : (
              <MobileLibraries
                selection={selection}
                choose={choose}
                retry={retry}
                logout={logout}
                pending={switching || (!bound && !libraryError)}
                error={libraryError}
              />
            )
          ) : (
            <MobileRoute
              key={generation}
              nav={nav}
              page={page}
              serverId={
                checking || switching ? "" : (bound?.server.serverId ?? "")
              }
            >
              <div
                className="mobileContent"
                inert={switching || checking}
                style={{ visibility: checking ? "hidden" : undefined }}
              >
                <div inert={panel || !!reader} style={{ height: "100%" }}>
                  <MobileShell
                    insideSeries={tab === 1 && !!series}
                    segment={
                      tab === 1 && !series && detail === undefined && !author
                        ? segment
                        : undefined
                    }
                    theme={settings.theme}
                    cycle={() =>
                      update({
                        theme: (
                          {
                            system: "light",
                            light: "dark",
                            dark: "system",
                          } as const
                        )[settings.theme],
                      })
                    }
                    detail={!!(detail || author)}
                    homeShelf={isShelf(page) && page === pages[0]}
                    pageKey={
                      author
                        ? `author:${author.id}:${pages.length}`
                        : detail !== undefined
                          ? `detail:${detail}:${pages.length}`
                          : undefined
                    }
                    shelves={(logged ? nav.liveShelves() : []).map(
                      ([shelf, key]) => ({
                        key: "shelf:" + key,
                        hidden: shelf !== page,
                        content: (
                          <Route.Provider value={{ nav, page: shelf }}>
                            <LibraryView
                              initial={shelf.filter ?? {}}
                              clear={back}
                              hidden={shelf !== page}
                              detail={(id, card, sync) => {
                                setPreview({ card, sync });
                                setDetail(id);
                              }}
                            />
                          </Route.Provider>
                        ),
                      }),
                    )}
                    status={status}
                    tab={tab}
                    select={(n) => {
                      if ((logged && (online || n === 3)) || n === 4)
                        guardLeave(api, () => select(n));
                    }}
                  >
                    {logged === undefined ? (
                      <p>正在连接…</p>
                    ) : !logged ? (
                      <form
                        className="login options"
                        onSubmit={async (e) => {
                          e.preventDefault();
                          if (
                            busy ||
                            pairing.current ||
                            loggingOut.current ||
                            loginPending.current ||
                            Date.now() < lockedUntil
                          )
                            return;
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
                          loginPending.current = true;
                          setBusy(true);
                          report("");
                          try {
                            const identity = deviceIdentity();
                            const server = await auth.login(
                              password,
                              identity.deviceName,
                              identity.deviceId,
                            );
                            await authenticate(server);
                          } catch (err) {
                            fail(err);
                          } finally {
                            loginPending.current = false;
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
                        <button
                          className="primary"
                          disabled={busy || seconds > 0}
                        >
                          登录
                        </button>
                        <small>
                          更换地址后将先打开目标服务器，请在那里登录。
                        </small>
                        <SwitchServer />
                      </form>
                    ) : (
                      <>
                        {error && <p role="alert">{error}</p>}
                        {author ? (
                          <AuthorView
                            key={pages.length}
                            {...author}
                            back={back}
                            detail={setDetail}
                          />
                        ) : detail !== undefined ? (
                          <WorkDetailView
                            readerOpen={!!reader}
                            detailEntry={detailEntries.has(page) ? page : null}
                            key={pages.length}
                            navigateAuthor={({ id, name }) =>
                              nav.push({ tab, author: { id, name } })
                            }
                            revision={revision}
                            id={detail}
                            deleted={(message) => {
                              setPreview(undefined);
                              // 详情也会因作品已失效（404/410）退回，此时没有批量删除通知。
                              if (nav.liveShelves().length)
                                nav.invalidateShelves();
                              nav.pop();
                              if (message) report(message);
                            }}
                            {...(tab === 0 &&
                            preview?.card.workId === detail &&
                            previous &&
                            isShelf(previous)
                              ? preview
                              : {})}
                            back={back}
                            series={chooseSeries}
                            tag={(t) => {
                              nav.push({
                                tab: 0,
                                filter: {
                                  includeTags: [t.id],
                                  label: tagLabel(t),
                                },
                              });
                            }}
                          />
                        ) : tab === 0 ? null : tab === 1 ? (
                          <CollectionsView
                            key={pages.length}
                            back={back}
                            segment={segment}
                            change={changeSegment}
                            selected={series}
                            select={(s) => {
                              if (!s) nav.pop();
                              else if (series) nav.update({ series: s });
                              else nav.push({ tab: 1, segment: 1, series: s });
                            }}
                            detail={setDetail}
                            choose={(c) => {
                              nav.push({
                                tab: 0,
                                filter: { collectionId: c.id, label: c.name },
                              });
                            }}
                          />
                        ) : tab === 2 ? (
                          <HistoryView key={revision} detail={setDetail} />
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
                    serverVersion={serverVersion}
                    close={() => setPanel(false)}
                    logout={logged ? logout : undefined}
                  />
                )}

                {reader && (
                  <div className="viewer">
                    <BackButton label="退出查看" onClick={back} />
                    <Resource
                      recovery={<LibraryRecovery />}
                      missing={() => {
                        clearDraft(api, "progress");
                        exitReader();
                      }}
                      load={async (signal) => {
                        const openedAt = reader.takeStart?.();
                        const work = await api.getWorkDetail(
                          reader.workId,
                          signal,
                        );
                        if (
                          reader.editionId &&
                          !work.editions.some(
                            (v) => v.id === reader.editionId && v.available,
                          )
                        )
                          throw new ApiError(404, "missing", "版本已不可用", 0);
                        return { work, takeStart: readingStart(openedAt) };
                      }}
                    >
                      {({ work, takeStart }) => (
                        <MediaViewerRouter
                          work={work}
                          target={{ ...reader, takeStart }}
                          exit={back}
                        />
                      )}
                    </Resource>
                  </div>
                )}
              </div>
            </MobileRoute>
          )}
          {menu && selection && !landing && (
            <MobileLibraries
              selection={selection}
              choose={choose}
              close={() => setMenu(false)}
              retry={retry}
              logout={logout}
              pending={switching}
              error={libraryError}
            />
          )}
          {checking && (
            <div className="libraryReview">
              <p>正在确认资料库访问权限…</p>
              <button onClick={retry}>重试</button>
              <button onClick={logout}>退出登录</button>
            </div>
          )}
          {!landing && switching && (
            <div className="libraryReview" role="status">
              正在切换资料库…
            </div>
          )}
          {!landing && libraryError && !menu && (
            <button
              className="libraryWarning"
              role="alert"
              onClick={() => setLibraryError("")}
            >
              {libraryError}
            </button>
          )}
          {/* 离线选库与登录页共用根客户端，失效时也要关闭原会话的确认框。 */}
          <LeaveDialog key={"leave-" + generation} />
        </LibraryMenu.Provider>
      </Context.Provider>
    </div>
  );
}
