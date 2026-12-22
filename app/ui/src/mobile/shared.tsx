import { cleanWorkTitle } from "../components/cleanTitle";
import { readPreference, remember } from "./useColumns";
import { Glyph, IconButton } from "./Icon";
import {
  createContext,
  useContext,
  useState,
  useEffect,
  useRef,
  type ReactNode,
} from "react";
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
  theme: "system" as "light" | "dark" | "system",
};
export type Settings = typeof defaults;
export type Target = { workId: number; editionId?: number; page?: number };
export type BackLayer = "menu" | "drawer" | "settings" | "work" | "library";
export const Context = createContext<{
  clean: boolean;
  toggleClean: () => void;
  identity?: import("./api").Identity;
  backLayers?: Map<BackLayer, () => void>;
  api: Api;
  settings: Settings;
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
  children,
}: {
  fallback?: ReactNode;
  load: (signal: AbortSignal) => Promise<T>;
  children: (data: T) => ReactNode;
}) {
  // 调用方通过 key 标识请求参数，避免父层主题或阅读设置变化时重复建会话。
  const [fetchData] = useState(() => load);
  const [result, set] = useState<{ data: T } | { error: string }>();
  const [retry, again] = useState(0);
  useEffect(() => {
    const request = new AbortController();
    fetchData(request.signal).then(
      (data) => {
        if (!request.signal.aborted) set({ data });
      },
      (e) => {
        if (!request.signal.aborted) set({ error: e.message });
      },
    );
    return () => request.abort();
  }, [fetchData, retry]);
  if (!result) return fallback ?? <p role="status">载入中…</p>;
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
  const [result, set] = useState<{ text: string; parts: Segment[] }>();
  const characters = Array.from(text);
  const head = characters.slice(0, 512).join("");
  const tail = characters.slice(512).join("");
  useEffect(() => {
    if (!settings.gloss || !ref.current) return;
    let live = true;
    const run = () =>
      lookup(api, head).then((parts) => {
        if (live) set({ text, parts });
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
    <span ref={ref}>
      {settings.gloss && result?.text === text && result.parts.length ? (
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
  useEffect(() => {
    if (!close || !backLayers) return;
    backLayers.set(layer, close);
    return () => {
      backLayers.delete(layer);
    };
  }, [backLayers, layer, close]);
}

export function Search({
  initial = "",
  apply,
  label,
}: {
  initial?: string;
  apply: (q: string) => void;
  label: string;
}) {
  const [text, set] = useState(initial);
  useEffect(() => {
    const timer = setTimeout(() => apply(text.trim()), 300);
    return () => clearTimeout(timer);
  }, [text, apply]);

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
          icon="关闭"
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
export function useCleanTitle() {
  const [clean, set] = useState(
    () => readPreference("mobile.clean") === "true",
  );
  return {
    clean,
    toggleClean() {
      remember("mobile.clean", String(!clean));
      set(!clean);
    },
  };
}
export function More({ children }: { children?: ReactNode }) {
  const { clean, toggleClean } = useMobile();
  const [shown, set] = useState(false);
  useBackLayer("drawer", shown ? () => set(false) : undefined);
  return (
    <div className="more">
      <IconButton
        icon="更多"
        aria-expanded={shown}
        onClick={() => set(!shown)}
      />
      {shown && (
        <>
          <button
            className="sortMask"
            aria-label="关闭更多"
            onClick={() => set(false)}
          />
          <div className="moreItems" onClick={() => set(false)}>
            <button aria-pressed={clean} onClick={toggleClean}>
              <Glyph icon="净化标题" />
              净化标题
            </button>
            {children}
          </div>
        </>
      )}
    </div>
  );
}
