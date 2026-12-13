import {
  useCallback,
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
} from "react";
import { commands, type Segment } from "../ipc";
import { useUiPref } from "../state/uiPrefs";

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

function GlossWord({ text, gloss }: { text: string; gloss: string }) {
  const word = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const node = word.current;
    const title = node?.parentElement;
    if (
      !node ||
      !title ||
      title.closest(".viewer") ||
      typeof ResizeObserver === "undefined"
    )
      return;
    // 行内元素跨行时，绝对定位的 50% 不是首段的中心。
    const observer = new ResizeObserver(() => {
      const fragments = node.getClientRects();
      if (fragments.length > 1)
        node.style.setProperty("--gloss-center", fragments[0].width / 2 + "px");
      else node.style.removeProperty("--gloss-center");
    });
    observer.observe(title);
    return () => observer.disconnect();
  }, [text]);
  return (
    <span ref={word} className="title-gloss">
      {text}
      <span className="gloss-note" aria-hidden="true">
        {gloss}
      </span>
    </span>
  );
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
  return (
    parts?.map(({ text, gloss }, i) =>
      gloss ? <GlossWord key={i} text={text} gloss={gloss} /> : text,
    ) ?? text
  );
}

export function GlossTitle({ text }: { text: string }) {
  const [enabled] = useUiPref("display.katakanaGloss");
  return enabled === "true" && /[ァ-ヺｦ-ﾝ]/u.test(text) ? (
    <AnnotatedTitle text={text} />
  ) : (
    text
  );
}
