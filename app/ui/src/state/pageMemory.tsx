import {
  createContext,
  useContext,
  useLayoutEffect,
  useState,
  useRef,
  type ReactNode,
} from "react";
import { CardPreferences } from "../components/CardPreferences";
import type { SortKey, TagNamespace } from "../ipc";
import type { TagTab } from "../features/tags/TagSettingsPage";
import type { NameView } from "../features/tags/NameTable";
import type { CollageScale } from "../components/CardScale";

// 每个历史条目独享，只存当前会话的视图参数。
type Values = {
  scale: CollageScale;
  seriesSearch: string;
  seriesSort: string;
  seriesList: boolean;
  memberSearch: string;
  memberSort: SortKey | "ordinal";
  memberList: boolean;
  favoritesOffset: number;
  tagTab: TagTab;
  tagDictionary: string;
  tagQuery: string;
  tagNamespace: TagNamespace | null;
  mappedTerms: NameView;
  blockedTerms: NameView;
};
export type PageMemory = {
  values: Partial<Values>;
  top?: number;
  scrollAnchor?: { id: string; offset: number };
  anchor?: { id: number; offset: number };
};
// 非虚拟列表的卡片 ID 和偏移与虚拟网格的行锚点分别记录。
export function captureScrollMemory(memory: PageMemory, area: HTMLElement) {
  memory.top = area.scrollTop;
  const edge = area.getBoundingClientRect().top;
  const item = area.scrollTop
    ? Array.from(
        area.querySelectorAll<HTMLElement>("[data-scroll-anchor]"),
      ).find((element) => element.getBoundingClientRect().bottom > edge)
    : undefined;
  memory.scrollAnchor = item?.dataset.scrollAnchor
    ? {
        id: item.dataset.scrollAnchor,
        offset: item.getBoundingClientRect().top - edge,
      }
    : undefined;
}

export function bindScrollMemory(memory: PageMemory, area: HTMLElement) {
  const top = memory.top ?? 0;
  const anchor = memory.scrollAnchor;
  let restoring = top > 0;
  const observer = new MutationObserver(restore);
  function stop() {
    restoring = false;
    observer.disconnect();
  }
  function restore() {
    const item =
      anchor &&
      Array.from(
        area.querySelectorAll<HTMLElement>("[data-scroll-anchor]"),
      ).find((element) => element.dataset.scrollAnchor === anchor.id);
    if (item && anchor) {
      const edge = area.getBoundingClientRect().top;
      area.scrollTop += item.getBoundingClientRect().top - edge - anchor.offset;
      stop();
    } else {
      // 历史分页尚未加载锚点时先靠近旧位置，让分页继续加载。
      area.scrollTop = top;
      if (!anchor && area.scrollTop >= top - 1) stop();
    }
  }
  function record() {
    if (!restoring) captureScrollMemory(memory, area);
  }
  if (restoring) {
    observer.observe(area, { childList: true, subtree: true });
    restore();
  }
  area.addEventListener("scroll", record);
  area.addEventListener("wheel", stop);
  area.addEventListener("pointerdown", stop);
  return () => {
    stop();
    area.removeEventListener("scroll", record);
    area.removeEventListener("wheel", stop);
    area.removeEventListener("pointerdown", stop);
    if (area.isConnected) captureScrollMemory(memory, area);
  };
}
const Memory = createContext<PageMemory | null>(null);
export function PageContent({
  memory,
  children,
}: {
  memory: PageMemory;
  children: ReactNode;
}) {
  const main = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const area = main.current?.querySelector<HTMLElement>(
      ".home-scroll,.detail-page,.tag-settings-page",
    );
    if (!area) return;
    return bindScrollMemory(memory, area);
  }, [memory]);
  return (
    <Memory.Provider value={memory}>
      <CardPreferences>
        <main ref={main} className="main-area">
          {children}
        </main>
      </CardPreferences>
    </Memory.Provider>
  );
}
export function usePageState<K extends keyof Values>(
  key: K,
  initial: Values[K],
  enabled = true,
) {
  const memory = useContext(Memory);
  const [value, setValue] = useState<Values[K]>(() =>
    enabled ? (memory?.values[key] ?? initial) : initial,
  );
  useLayoutEffect(() => {
    if (enabled && memory) Object.assign(memory.values, { [key]: value });
  }, [memory, key, value, enabled]);
  return [value, setValue] as const;
}
export function usePageMemory() {
  return useContext(Memory);
}
