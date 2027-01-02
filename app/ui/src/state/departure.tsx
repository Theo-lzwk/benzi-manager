import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { flushSync } from "react-dom";
import type { LibraryPosition } from "../features/library/LibraryPage";
import type { LibraryFilters } from "../features/library/useLibraryFilters";
import type { LibraryQuery } from "../ipc";
import { boundLibrary, isFrozen } from "../ipc/desktop";
import { captureScrollMemory, type PageMemory } from "./pageMemory";
import { libraryPrefix } from "./preferenceKeys";
import { finishWrites } from "./pendingWrites";
import { pauseInput, switchLibrary } from "./librarySwitch";
import { readLibraryQuery, writeLibraryQuery } from "./uiPrefs";

type Scene = {
  page: "home" | "library";
  memory: PageMemory;
  position?: LibraryPosition;
  randomSeed?: number;
  queryKey?: string;
  aliasOverride?: boolean;
  collectionId?: number;
};
function sceneKey() {
  return libraryPrefix() + "scene." + boundLibrary().dataGeneration;
}

// 只匹配持久化的筛选项；显式别名和随机种子是现场的一部分，不作为长期偏好。
function queryKey(query: LibraryQuery) {
  return JSON.stringify({
    ...query,
    expandAliases: undefined,
    randomSeed: undefined,
  });
}

export function readScene(query?: LibraryQuery): Scene {
  const initial: Scene = { page: "home", memory: { values: {} } };
  try {
    const saved = JSON.parse(
      localStorage.getItem(sceneKey()) ?? "null",
    ) as Scene | null;
    if (!saved) return initial;
    if (saved.page === "library") initial.page = "library";
    if (
      saved.queryKey !== undefined &&
      saved.queryKey !== queryKey(query ?? readLibraryQuery())
    )
      return initial;
    if (saved.queryKey !== undefined) {
      initial.queryKey = saved.queryKey;
      if (typeof saved.aliasOverride === "boolean")
        initial.aliasOverride = saved.aliasOverride;
      if (
        typeof saved.collectionId === "number" &&
        Number.isSafeInteger(saved.collectionId) &&
        saved.collectionId > 0
      )
        initial.collectionId = saved.collectionId;
    }
    if (
      typeof saved.randomSeed === "number" &&
      Number.isSafeInteger(saved.randomSeed) &&
      saved.randomSeed > 0
    )
      initial.randomSeed = saved.randomSeed;
    if (saved.page === "library") {
      const pos = saved.position;
      if (
        pos &&
        (pos.view === "grid" || pos.view === "list") &&
        Number.isFinite(pos.top) &&
        pos.top >= 0 &&
        Number.isFinite(pos.offset) &&
        (pos.id === undefined || Number.isSafeInteger(pos.id))
      )
        initial.position = pos;
    } else if (
      saved.page === "home" &&
      saved.memory?.top &&
      Number.isFinite(saved.memory.top)
    ) {
      initial.memory.top = saved.memory.top;
      const anchor = saved.memory.scrollAnchor;
      if (
        anchor &&
        typeof anchor.id === "string" &&
        Number.isFinite(anchor.offset)
      )
        initial.memory.scrollAnchor = anchor;
    }
  } catch {
    // 缺失或损坏的现场不影响打开当前库。
  }
  return initial;
}

// 当前文档只绑定一个库，页面卸载时立刻撤销自己的写入口。
export function departureFailure(message: string) {
  return Object.assign(new Error(message), {
    code: "busy",
    detail: null,
    retryable: true,
  });
}
let capture: (() => void) | undefined;
type Reader = { flush: () => Promise<void>; close: () => void };
let reader: Reader | undefined;
type Notes = {
  pending: () => boolean;
  needsRetry?: () => boolean;
  confirm: () => Promise<boolean>;
  save: () => Promise<void>;
  discard: () => void;
  report: (error: unknown) => void;
};
let notes: (Notes & { lock: (locked: boolean) => void }) | undefined;
type Recovery = Pick<Notes, "pending" | "confirm">;
let recovery: Recovery | undefined;
let switches = 0;
let exclusive = false;
export function departing() {
  return exclusive || switches > 0 || isFrozen();
}

export function useLibraryScene(
  page: unknown,
  readPosition: RefObject<(() => LibraryPosition) | null>,
  restored: LibraryPosition | undefined,
  filters: LibraryFilters,
  last?: RefObject<{ position: LibraryPosition; queryKey: string } | undefined>,
) {
  const previous = useRef<Scene["page"]>("home");
  useLayoutEffect(() => {
    if (page === "home" || page === "library") previous.current = page;
    capture = () => {
      const memory: PageMemory = { values: {} };
      const home = document.querySelector<HTMLElement>(
        ".main-area .home-scroll",
      );
      if (home) captureScrollMemory(memory, home);
      const remembered = last?.current;
      const matches =
        remembered?.queryKey ===
        JSON.stringify([filters.request, filters.snapshot.collectionId]);
      const live = readPosition.current?.();
      const position =
        !live?.id && restored && !filters.ready
          ? restored
          : (live ?? restored ?? (matches ? remembered?.position : undefined));
      // 异步核验合集、根和标签期间立即切回时，不用暂态查询覆盖已经核验过的现场。
      const scene: Scene = {
        ...(!filters.ready ? readScene() : {}),
        page: previous.current,
        memory,
        position,
      };
      if (filters.ready) {
        const query = { ...filters.query };
        scene.aliasOverride = filters.snapshot.aliasOverride;
        scene.collectionId = filters.snapshot.collectionId;
        if (query.sort === "random" && query.randomSeed !== null)
          scene.randomSeed = query.randomSeed;
        const search = live?.search ?? filters.search;
        if (search !== (query.text ?? "")) {
          // 只保存尚在防抖期的输入，旧结果中的锚点与新查询无关。
          const text = search.trim() ? search : null;
          if (text !== query.text) scene.aliasOverride = undefined;
          query.text = text;
          scene.position = live
            ? { view: live.view, top: 0, offset: 0 }
            : undefined;
        }
        const selected = new Set([...query.includeTags, ...query.excludeTags]);
        writeLibraryQuery(
          query,
          filters.tags.filter((t) => selected.has(t.id)),
        );
        scene.queryKey = queryKey(readLibraryQuery());
      }
      localStorage.setItem(sceneKey(), JSON.stringify(scene));
    };
    return () => {
      capture = undefined;
    };
  });
}

export function useReaderDeparture(
  flush: () => Promise<void>,
  close: () => void,
) {
  useLayoutEffect(() => {
    reader = { flush, close };
    return () => {
      reader = undefined;
    };
  });
}

export function useNoteDeparture(entry: Notes) {
  const [locked, lock] = useState(false);
  useLayoutEffect(() => {
    notes = { ...entry, lock };
    return () => {
      notes = undefined;
    };
  }, [entry]);
  return locked;
}

// 离页后才收到失败的笔记没有编辑页。和正在编辑的笔记分别检查，
// 同库导航不受影响，销毁文档前必须让用户逐份处理。
export function useNoteRecovery(entry: Recovery) {
  useLayoutEffect(() => {
    recovery = entry;
    return () => {
      recovery = undefined;
    };
  }, [entry]);
}

// 新编辑仍然自动保存。未动过的失败稿必须本人确认，尤其不能自动重试清空。
function settleNote(editor: Notes) {
  return editor.needsRetry?.() ? editor.confirm() : editor.save();
}

// 用户用 Tab 离开输入框时不触发保存。若随后在本库导航，先完成这次草稿写入。
// 已经排队的自动保存仍由原页面执行，同一作品重开时沿用原队列。
export function deferNoteNavigation(navigate: () => void) {
  if (departing()) return true;
  if (!notes?.pending()) return false;
  const current = notes;
  void settleNote(current).then((ok) => {
    if (ok !== false && !notes?.pending() && !departing()) navigate();
  }, current.report);
  return true;
}

// 退出拥有与切库、预览相同的独占权。先同步禁止输入，再触发失焦和任何异步写入。
export function beginExit() {
  if (departing()) throw departureFailure("正在处理资料库操作，请稍后重试");
  exclusive = true;
  const editor = notes;
  editor?.lock(true);
  const resume = pauseInput();
  return () => {
    editor?.lock(false);
    exclusive = false;
    resume();
  };
}

export async function saveNotesOnExit() {
  capture?.();
  // 已在队列中的设置和笔记也必须成功，阅读器的超时机制不适用于这里。
  const [writes, draft] = await Promise.allSettled([
    finishWrites(),
    notes?.pending() ? settleNote(notes) : undefined,
  ]);
  if (writes.status === "rejected") throw writes.reason;
  if (draft.status === "rejected") throw draft.reason;
  if (draft.value === false) return false;
  await finishWrites();
  if (recovery?.pending() && !(await recovery.confirm())) return false;
  // 等待写入期间，迟到的详情可能刚从窗口接手失败稿。
  if (notes?.pending()) return notes.confirm();
  return true;
}

async function prepare(requirePreview = false, current = () => true) {
  await finishWrites();
  if (!current()) return false;
  if (requirePreview && (reader || notes?.pending() || recovery?.pending()))
    throw departureFailure("阅读进度或笔记已变化，请重新预览");
  if (recovery?.pending() && !(await recovery.confirm())) return false;
  if (!current()) return false;
  if (notes?.pending() && !(await notes.confirm())) return false;
  const resume = pauseInput();
  try {
    await finishWrites();
    if (!current()) return false;
    await reader?.flush();
    await finishWrites();
    if (!current()) return false;
    if (recovery?.pending() || (notes?.pending() && notes.needsRetry?.()))
      throw departureFailure("有笔记未能保存，请核对草稿后重试");
    capture?.();
    return true;
  } finally {
    resume();
  }
}

// 拆分/恢复的预览令牌绑定数据版本。先写回、退出阅读并销毁定时器，然后才取令牌。
// 管理面板在阅读器之外，退出不影响已填写的根目录和备份选择。
export function preparePreview() {
  return withDeparture(async () => {
    if (reader) {
      const close = reader.close;
      flushSync(() => close());
      if (reader) throw departureFailure("阅读器仍在使用，请关闭后重新预览");
    }
  });
}

export async function withDeparture(
  action: () => Promise<unknown>,
  { requirePreview = false } = {},
) {
  if (departing()) throw departureFailure("正在处理资料库操作，请稍后重试");
  exclusive = true;
  try {
    if (!(await prepare(requirePreview))) return false;
    const resume = pauseInput();
    try {
      await action();
      notes?.discard();
      return true;
    } finally {
      resume();
    }
  } finally {
    exclusive = false;
  }
}

export async function switchWithDeparture(uid: string, signal?: AbortSignal) {
  if (exclusive) throw departureFailure("正在处理资料库操作，请稍后重试");
  switches++;
  try {
    return await switchLibrary(
      uid,
      (current) => prepare(false, current),
      signal,
    );
  } finally {
    switches--;
  }
}
