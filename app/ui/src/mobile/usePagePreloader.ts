import { useEffect, useRef } from "react";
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
