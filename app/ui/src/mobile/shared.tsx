import { accents } from "../theme/accent";
import { cleanWorkTitle } from "../components/cleanTitle";
import { Glyph, IconButton } from "./Icon";
import {
  createContext,
  useContext,
  useLayoutEffect,
  useState,
  useEffect,
  useRef,
  type ReactNode,
} from "react";
import { ApiError } from "./api";
import type { Api, Segment, Quality } from "./api";
export const qualities = {
  original: "原图",
  high: "高清 WebP",
  medium: "均衡 WebP",
  data_saver: "省流 WebP",
};
export const layouts = {
  auto: "折叠屏自动（推荐）",
  single: "单页",
  double: "双页",
  strip: "长图条漫",
};
export const switches = {
  rtl: "从右到左（日漫）",
  fillHeight: "填满高度",
  coverAlone: "封面单独成页",
  hideAds: "隐藏广告页",
  keep: "屏幕常亮",
  volume: "音量键翻页",
  gloss: "片假名注音",
};
export const surfaces = { solid: "纯色", gradient: "柔光渐变" };
export const defaults = {
  background: "white" as "white" | "black",
  quality: "medium" as Quality,
  layoutMode: "auto" as keyof typeof layouts,
  rtl: true,
  fillHeight: false,
  coverAlone: true,
  hideAds: true,
  keep: true,
  volume: true,
  gloss: false,
  fullTitle: false,
  accent: accents[0],
  theme: "system" as "light" | "dark" | "system",
  surface: "solid" as "solid" | "gradient",
};
export type Settings = typeof defaults;
export type Target = { workId: number; editionId?: number; page?: number };
export type BackLayer = "menu" | "drawer" | "settings" | "work" | "library";
export const Context = createContext<{
  clean: boolean;
  identity?: import("./api").Identity;
  backLayers?: Map<BackLayer, Set<() => void>>;
  api: Api;
  settings: Settings;
  resolvedTheme?: "light" | "dark";
  update: (s: Partial<Settings>) => void;
  open: (target: Target) => void;
} | null>(null);
export function useMobile() {
  return useContext(Context)!;
}

export function useModalDialog(open: boolean) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    if (!open) return;
    const node = dialog.current;
    if (node?.showModal) node.showModal();
    else node?.setAttribute("open", "");
    return () => node?.close?.();
  }, [open]);
  return dialog;
}
export function Choice<T extends string>({
  label,
  options,
  value,
  change,
}: {
  label: string;
  options: Record<T, string>;
  value: T;
  change: (key: T) => void;
}) {
  return (
    <select
      aria-label={label}
      value={value}
      onChange={(e) => change(e.target.value as T)}
    >
      {Object.entries<string>(options).map(([k, v]) => (
        <option key={k} value={k}>
          {v}
        </option>
      ))}
    </select>
  );
}
export function Resource<T>({
  load,
  fallback,
  loading,
  missing,
  recovery,
  children,
}: {
  missing?: () => void;
  recovery?: ReactNode;
  fallback?: ReactNode;
  loading?: ReactNode;
  load: (signal: AbortSignal) => Promise<T>;
  children: (data: T) => ReactNode;
}) {
  // 调用方通过 key 标识请求参数，避免父层主题或阅读设置变化时重复建会话。
  const [fetchData] = useState(() => load);
  const onMissing = useRef(missing);
  useEffect(() => {
    onMissing.current = missing;
  }, [missing]);
  const [result, set] = useState<{ data: T } | { error: string }>();
  const [retry, again] = useState(0);
  useEffect(() => {
    const request = new AbortController();
    fetchData(request.signal).then(
      (data) => {
        if (!request.signal.aborted) set({ data });
      },
      (e) => {
        if (request.signal.aborted) return;
        if (
          e instanceof ApiError &&
          (e.status === 404 || e.status === 410) &&
          onMissing.current
        )
          onMissing.current();
        else set({ error: e.message });
      },
    );
    return () => request.abort();
  }, [fetchData, retry]);
  if (!result) return loading ?? fallback ?? <p role="status">载入中…</p>;
  if ("error" in result)
    return (
      <>
        {fallback}
        <p role="alert">
          {result.error}{" "}
          <button
            onClick={() => {
              set(undefined);
              again(retry + 1);
            }}
          >
            重试
          </button>
        </p>
        {recovery}
      </>
    );
  return children(result.data);
}

// 同一轮进入视口的标题共用一个请求，按会话隔离缓存。
const caches = new WeakMap<Api, Map<string, Promise<Segment[]>>>();
function lookup(api: Api, text: string) {
  let cache = caches.get(api);
  if (!cache) {
    cache = new Map();
    caches.set(api, cache);
  }
  const found = cache.get(text);
  if (found) return found;
  const batch = pending.get(api) ?? new Map<string, (s: Segment[]) => void>();
  if (!batch.size) {
    pending.set(api, batch);
    queueMicrotask(async () => {
      pending.delete(api);
      const keys = [...batch.keys()];
      for (let i = 0; i < keys.length; i += 64) {
        const texts = keys.slice(i, i + 64);
        const result = await api.glossTexts(texts).catch(() => null);
        texts.forEach((key, j) => {
          if (!result) cache.delete(key);
          batch.get(key)?.(result?.items[j] ?? []);
        });
      }
    });
  }
  const promise = new Promise<Segment[]>((resolve) => batch.set(text, resolve));
  if (cache.size >= 1000) cache.delete(cache.keys().next().value!);
  cache.set(text, promise);
  return promise;
}
const pending = new WeakMap<Api, Map<string, (s: Segment[]) => void>>();
export function Title({ text: raw }: { text: string }) {
  const { api, settings, clean } = useMobile();
  const text = clean ? cleanWorkTitle(raw) : raw;
  const ref = useRef<HTMLSpanElement>(null);
  const [result, set] = useState<{
    api: Api;
    text: string;
    parts: Segment[];
  }>();
  const characters = Array.from(text);
  const head = characters.slice(0, 512).join("");
  const tail = characters.slice(512).join("");
  useEffect(() => {
    if (!settings.gloss || !ref.current) return;
    let live = true;
    const run = () =>
      lookup(api, head).then((parts) => {
        if (live && api.isCurrent()) set({ api, text, parts });
      });
    let observer: IntersectionObserver | undefined;
    if (typeof IntersectionObserver === "undefined") void run();
    else {
      observer = new IntersectionObserver((entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          observer?.disconnect();
          void run();
        }
      });
      observer.observe(ref.current);
    }
    return () => {
      live = false;
      observer?.disconnect();
    };
  }, [api, settings.gloss, text, head]);
  return (
    <span ref={ref} data-full-title={settings.fullTitle || undefined}>
      {settings.gloss &&
      result?.api === api &&
      result.text === text &&
      result.parts.length ? (
        <>
          {result.parts.map((p, i) =>
            p.gloss ? (
              <ruby key={i}>
                {p.text}
                <rt>{p.gloss}</rt>
              </ruby>
            ) : (
              p.text
            ),
          )}
          {tail}
        </>
      ) : (
        text
      )}
    </span>
  );
}

export const themes = { light: "浅色", dark: "深色", system: "跟随系统" };
export function useBackLayer(layer: BackLayer, close?: () => void) {
  const { backLayers } = useMobile();
  const latest = useRef(close);
  useLayoutEffect(() => {
    latest.current = close;
  }, [close]);
  const enabled = !!close;
  useLayoutEffect(() => {
    if (!enabled || !backLayers) return;
    const entries = backLayers.get(layer) ?? new Set<() => void>();
    const handle = () => latest.current?.();
    entries.add(handle);
    backLayers.set(layer, entries);
    return () => {
      entries.delete(handle);
      if (!entries.size) backLayers.delete(layer);
    };
  }, [backLayers, layer, enabled]);
}

export function Search({
  paused,
  initial = "",
  apply,
  label,
}: {
  paused?: boolean;
  initial?: string;
  apply: (q: string) => void;
  label: string;
}) {
  const [text, set] = useState(initial);
  useEffect(() => {
    if (paused) return;
    const timer = setTimeout(() => apply(text.trim()), 300);
    return () => clearTimeout(timer);
  }, [text, apply, paused]);

  return <SearchField label={label} value={text} change={set} />;
}
export function SearchField({
  label,
  value,
  change,
}: {
  label: string;
  value: string;
  change: (value: string) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <div className="searchField">
      <Glyph icon="搜索" />
      <input
        ref={input}
        type="search"
        aria-label={label}
        placeholder={label}
        value={value}
        onChange={(e) => change(e.target.value)}
      />
      {value && (
        <IconButton
          icon="清除"
          label={"清空" + label}
          onClick={() => {
            change("");
            input.current?.focus();
          }}
        />
      )}
    </div>
  );
}
export function swallowMobileNextClick(triggerEvent: Event) {
  let cleaned = false;
  let upTimer: number | undefined;
  const pointerType =
    "pointerType" in triggerEvent
      ? String((triggerEvent as PointerEvent).pointerType)
      : "";
  const releaseDelay =
    pointerType === "touch" || pointerType === "pen" ? 350 : 0;

  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    document.removeEventListener("click", onClick, true);
    window.removeEventListener("pointerdown", onNextPointerDown, true);
    window.removeEventListener("pointerup", onPointerUp, true);
    window.removeEventListener("pointercancel", onPointerCancel, true);
    window.removeEventListener("blur", onPointerCancel);
    if (upTimer !== undefined) window.clearTimeout(upTimer);
    window.clearTimeout(safetyTimer);
  };
  const onClick = (event: Event) => {
    event.preventDefault();
    event.stopPropagation();
    cleanup();
  };
  const onNextPointerDown = (event: Event) => {
    if (event === triggerEvent) return;
    cleanup();
  };
  const onPointerUp = () => {
    if (upTimer === undefined) {
      upTimer = window.setTimeout(cleanup, releaseDelay);
    }
  };
  const onPointerCancel = () => {
    cleanup();
  };
  const safetyTimer = window.setTimeout(cleanup, 5000);
  document.addEventListener("click", onClick, true);
  window.addEventListener("pointerdown", onNextPointerDown, true);
  window.addEventListener("pointerup", onPointerUp, true);
  window.addEventListener("pointercancel", onPointerCancel, true);
  window.addEventListener("blur", onPointerCancel);
}

export function useDismissibleMenu(
  open: boolean,
  rootRef: React.RefObject<HTMLElement | null>,
  onClose: (restoreFocus?: boolean) => void,
) {
  const closeRef = useRef(onClose);
  useLayoutEffect(() => {
    closeRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    if (!open) return;

    function shouldPassThrough(target: Node) {
      return (
        target instanceof Element &&
        Boolean(
          target.closest(
            "[data-mobile-menu-trigger], .tools button, .favToolbar button",
          ),
        )
      );
    }

    function onPointerDown(event: Event) {
      const target = event.target;
      if (!(target instanceof Node) || rootRef.current?.contains(target))
        return;
      if (shouldPassThrough(target)) {
        closeRef.current(false);
        return;
      }
      const button = "button" in event ? (event as MouseEvent).button : 0;
      if (button !== 0) {
        closeRef.current(false);
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      swallowMobileNextClick(event);
      closeRef.current(false);
    }

    function onClickCapture(event: Event) {
      const target = event.target;
      if (!(target instanceof Node) || rootRef.current?.contains(target))
        return;
      if (shouldPassThrough(target)) {
        closeRef.current(false);
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      closeRef.current(false);
    }

    function onKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        closeRef.current(true);
      }
    }

    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("click", onClickCapture, true);
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("click", onClickCapture, true);
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open, rootRef]);
}

export function MenuRow({
  icon,
  children,
  ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement> & {
  icon: React.ComponentProps<typeof Glyph>["icon"];
  "aria-description"?: string;
}) {
  return (
    <button type="button" role="menuitem" {...props}>
      <Glyph icon={icon} />
      <span>{children ?? icon}</span>
      {props["aria-pressed"] && <Glyph icon="勾选" />}
    </button>
  );
}
export function More({
  top,
  children,
}: {
  top?: ReactNode;
  children?: ReactNode;
}) {
  const { settings, update } = useMobile();
  const [shown, set] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  function close(restoreFocus = false) {
    set(false);
    if (restoreFocus) {
      root.current
        ?.querySelector<HTMLButtonElement>("[data-mobile-menu-trigger]")
        ?.focus();
    }
  }
  useBackLayer("drawer", shown ? () => close(true) : undefined);
  useDismissibleMenu(shown, root, close);
  return (
    <div className="more" ref={root}>
      <IconButton
        icon="更多"
        data-mobile-menu-trigger=""
        aria-haspopup="menu"
        aria-expanded={shown}
        onClick={() => set((v) => !v)}
      />
      {shown && (
        <div
          role="menu"
          aria-label="更多"
          className="moreItems"
          onClick={() => set(false)}
        >
          {top}
          <MenuRow
            icon="完整标题"
            aria-pressed={settings.fullTitle}
            onClick={() => update({ fullTitle: !settings.fullTitle })}
          />
          {children}
        </div>
      )}
    </div>
  );
}
