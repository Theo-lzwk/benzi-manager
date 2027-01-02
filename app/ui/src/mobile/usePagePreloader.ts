import {
  useContext,
  useState,
  useEffect,
  useLayoutEffect,
  type RefObject,
} from "react";
import { Context } from "./shared";
// 保留仍在相邻窗口内的解码结果，避免每翻一页就重新请求整组图片。
export function usePagePreloader(urls: string[]) {
  const signal = useContext(Context)?.api.accessSignal;
  const [cache] = useState(() => ({
    decoded: new Set<string>(),
    images: new Map<string, HTMLImageElement>(),
  }));
  const { decoded, images } = cache;
  useLayoutEffect(() => {
    const clear = () => {
      images.forEach((img) => img.removeAttribute("src"));
      images.clear();
      decoded.clear();
    };
    signal?.addEventListener("abort", clear);
    return () => {
      signal?.removeEventListener("abort", clear);
      clear();
    };
  }, [decoded, images, signal]);
  useEffect(() => {
    if (signal?.aborted) return;
    for (const [url, img] of images) {
      if (!urls.includes(url)) {
        if (!img.isConnected) img.removeAttribute("src");
        images.delete(url);
        decoded.delete(url);
      }
    }
    for (const url of urls) {
      if (!url || images.has(url)) continue;
      const img = new Image();
      images.set(url, img);
      img.src = url;
      img
        .decode?.()
        .then(() => {
          if (images.get(url) === img) decoded.add(url);
        })
        .catch(() => {
          if (images.get(url) === img && !img.isConnected) {
            img.removeAttribute("src");
            images.delete(url);
          }
        });
    }
  }, [urls, decoded, images, signal]);
  return cache;
}

// 在隐藏层等待整组图片解码。换页或重排后，旧任务不能揭开新画面。
export function useSpreadDecode(
  roll: RefObject<HTMLDivElement | null>,
  pair: string,
  onDecoded: (success: boolean) => void,
  decoded?: Set<string>,
) {
  const signal = useContext(Context)?.api.accessSignal;
  useLayoutEffect(() => {
    const pages = roll.current;
    if (signal?.aborted || !pair || !pages) return;
    let active = true;
    const listeners: (() => void)[] = [];
    const images = Array.from(pages.querySelectorAll("img"));
    const cached = (img: HTMLImageElement) =>
      decoded?.has(img.getAttribute("src") ?? "");
    if (images.every(cached)) {
      onDecoded(true);
      return;
    }
    const ready = images
      .filter((img) => !cached(img))
      .map((img) =>
        img.decode
          ? img.decode()
          : new Promise<void>((resolve, reject) => {
              const cleanup = () => {
                img.removeEventListener("load", loaded);
                img.removeEventListener("error", failed);
              };
              const loaded = () => {
                cleanup();
                resolve();
              };
              const failed = () => {
                cleanup();
                reject(new Error("图片加载失败"));
              };
              if (img.complete) {
                if (img.naturalWidth > 0) loaded();
                else failed();
                return;
              }
              listeners.push(loaded);
              img.addEventListener("load", loaded);
              img.addEventListener("error", failed);
            }),
      );
    void Promise.all(ready).then(
      () => {
        if (active && !signal?.aborted) {
          images.forEach((img) => decoded?.add(img.getAttribute("src") ?? ""));
          onDecoded(true);
        }
      },
      () => {
        if (active && !signal?.aborted) onDecoded(false);
      },
    );
    return () => {
      active = false;
      listeners.forEach((finish) => finish());
    };
  }, [roll, pair, onDecoded, decoded, signal]);
}
