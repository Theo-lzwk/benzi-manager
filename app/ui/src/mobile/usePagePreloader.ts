import { useEffect, useRef, useLayoutEffect, type RefObject } from "react";
// 保留仍在相邻窗口内的解码结果，避免每翻一页就重新请求整组图片。
export function usePagePreloader(urls: string[]) {
  const queue = useRef(new Map<string, HTMLImageElement>());
  useEffect(() => {
    const images = queue.current;
    return () => {
      images.forEach((img) => img.removeAttribute("src"));
      images.clear();
    };
  }, []);
  useEffect(() => {
    const images = queue.current;
    for (const [url, img] of images) {
      if (!urls.includes(url)) {
        img.removeAttribute("src");
        images.delete(url);
      }
    }
    for (const url of urls) {
      if (images.has(url)) continue;
      const img = new Image();
      images.set(url, img);
      img.src = url;
      img.decode?.().catch(() => {
        if (images.get(url) === img) {
          img.removeAttribute("src");
          images.delete(url);
        }
      });
    }
  }, [urls]);
}

// 在实际呈现的两个元素上等待解码。换页或重排后，旧任务不能揭开新画面。
export function useSpreadDecode(
  roll: RefObject<HTMLDivElement | null>,
  pair: string,
  onDecoded: (success: boolean) => void,
) {
  useLayoutEffect(() => {
    const pages = roll.current;
    if (!pair || !pages) return;
    let active = true;
    const listeners: (() => void)[] = [];
    const images = Array.from(pages.querySelectorAll("img"));
    const ready = images.map((img) =>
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
        if (active) {
          pages.classList.add("decoded");
          onDecoded(true);
        }
      },
      () => {
        if (active) onDecoded(false);
      },
    );
    return () => {
      active = false;
      listeners.forEach((finish) => finish());
      pages.classList.remove("decoded");
    };
  }, [roll, pair, onDecoded]);
}
