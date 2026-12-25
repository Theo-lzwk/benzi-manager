import {
  useCallback,
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
} from "react";
import { placeGlosses } from "./placeGlosses";
import { commands, type Segment } from "../ipc";
import { useCardPreference } from "./CardPreferences";

const cache = new Map<string, Segment[]>();
const listeners = new Map<string, Set<() => void>>();
const queued = new Set<string>();
const pending = new Map<string, symbol>();

export function refreshGloss(texts?: string[]) {
  const affected =
    texts ?? new Set([...cache.keys(), ...pending.keys(), ...listeners.keys()]);
  for (const text of affected) {
    cache.delete(text);
    pending.delete(text);
    if (listeners.has(text)) {
      if (!queued.size) setTimeout(flush, 16);
      queued.add(text);
      listeners.get(text)?.forEach((notify) => notify());
    }
  }
}

async function request(texts: string[]) {
  const token = Symbol();
  texts.forEach((text) => pending.set(text, token));
  try {
    const results = await commands.textGloss({ texts });
    texts.forEach((text, i) => {
      if (pending.get(text) !== token) return;
      cache.set(text, results[i]);
      listeners.get(text)?.forEach((notify) => notify());
    });
  } catch {
    // 保留原文，下次挂载时可以重试。
  } finally {
    texts.forEach((text) => {
      if (pending.get(text) === token) pending.delete(text);
    });
  }
}

function flush() {
  const texts = [...queued].filter((text) => listeners.has(text));
  queued.clear();
  for (let i = 0; i < texts.length; i += 500)
    void request(texts.slice(i, i + 500));
}

function wordLines(word: HTMLElement) {
  const rects = Array.from(word.getClientRects());
  // inline-block 自身只有一个框，内部折行时只测量正文，不计绝对定位的注音。
  if (rects.length === 1 && word.firstChild?.nodeType === Node.TEXT_NODE) {
    const range = document.createRange();
    range.selectNodeContents(word.firstChild);
    const lines = Array.from(range.getClientRects());
    if (lines.length) return lines;
  }
  return rects;
}

// 一个标题只做一次排版，跨行词以最宽的可见段为准。
export function layoutTitle(title: HTMLElement) {
  const bounds = title.getBoundingClientRect();
  if (!bounds.width) return;
  const notes = Array.from(title.querySelectorAll<HTMLElement>(".gloss-note"));
  for (const note of notes) {
    note.style.fontSize = "";
    note.style.maxWidth = "";
    note.style.visibility = "";
    note.style.left = "0px";
    note.style.translate = "";
  }
  const items = notes.map((note) => {
    const word = note.parentElement!;
    const lines = wordLines(word);
    const first = lines[0] ?? word.getBoundingClientRect();
    const visible = lines.filter(
      (line) => line.top < bounds.bottom && line.bottom > bounds.top,
    );
    const rect = visible.reduce(
      (best, line) => (line.width > best.width ? line : best),
      visible[0] ?? first,
    );
    const box = note.getBoundingClientRect();
    return {
      left: rect.left - bounds.left,
      right: rect.right - bounds.left,
      top: rect.top,
      offset: rect.top - first.top,
      origin: box.left - bounds.left,
      width: box.width,
      size: parseFloat(getComputedStyle(note).fontSize),
      length: Array.from(word.firstChild?.textContent ?? "").length,
    };
  });
  const placements = placeGlosses(items, bounds.width);
  notes.forEach((note, i) => {
    const position = placements[i];
    if (!position) note.style.visibility = "hidden";
    else {
      note.style.left = position.left - items[i].origin + "px";
      if (items[i].offset) note.style.translate = `0 ${items[i].offset}px`;
      note.style.fontSize = position.size + "px";
      note.style.maxWidth = position.width + "px";
    }
  });
}

function AnnotatedTitle({ text }: { text: string }) {
  const subscribe = useCallback(
    (notify: () => void) => {
      const group = listeners.get(text) ?? new Set<() => void>();
      listeners.set(text, group);
      group.add(notify);
      if (!cache.has(text) && !pending.has(text)) {
        if (!queued.size) setTimeout(flush, 16);
        queued.add(text);
      }
      return () => {
        group.delete(notify);
        if (!group.size) listeners.delete(text);
      };
    },
    [text],
  );
  const parts = useSyncExternalStore(subscribe, () => cache.get(text));
  const annotated = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const title = annotated.current?.parentElement;
    if (!title || title.closest(".viewer")) return;
    const update = () => layoutTitle(title);
    update();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(update);
    observer.observe(title);
    return () => observer.disconnect();
  }, [parts]);
  if (!parts?.some((part) => part.gloss)) return text;
  const tooltip = parts
    .map((part) =>
      part.gloss ? part.text + "（" + part.gloss + "）" : part.text,
    )
    .join("");
  return (
    <span ref={annotated} title={tooltip}>
      {parts.map(({ text, gloss }, i) =>
        gloss ? (
          <span key={i} className="title-gloss">
            {text}
            <span className="gloss-note" aria-hidden="true">
              {gloss}
            </span>
          </span>
        ) : (
          text
        ),
      )}
    </span>
  );
}

export function GlossTitle({ text }: { text: string }) {
  const enabled = useCardPreference("display.katakanaGloss");
  return enabled === "true" && /[ァ-ヺｦ-ﾝ]/u.test(text) ? (
    <AnnotatedTitle text={text} />
  ) : (
    text
  );
}
