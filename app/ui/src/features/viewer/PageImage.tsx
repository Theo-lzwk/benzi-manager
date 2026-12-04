import { useLayoutEffect, useRef, useState } from "react";
import { pageUrl, type OpenEditionResult } from "../../ipc";

type PageStatus = { failed: false } | { failed: true; errorCode?: number };
type CachedPage = {
  image: HTMLImageElement;
  pending: Promise<PageStatus>;
  loaded?: PageStatus;
};

async function decodePage(
  image: HTMLImageElement,
  url: string,
): Promise<PageStatus> {
  const started = performance.now();
  image.src = url;
  try {
    await image.decode();
    return { failed: false };
  } catch {
    // img 的错误事件没有 HTTP 状态。浏览器公开资源计时时才有错误码。
    const failed = performance
      .getEntriesByName(url, "resource")
      .filter((entry) => entry.startTime >= started)
      .at(-1) as PerformanceResourceTiming | undefined;
    const code = failed?.responseStatus ?? 0;
    return { failed: true, errorCode: code >= 400 ? code : undefined };
  }
}

function releasePage(entry: CachedPage) {
  if (!entry.loaded) entry.image.removeAttribute("src");
}

export function PageImage({
  edition,
  page,
}: {
  edition: OpenEditionResult;
  page: number;
}) {
  const { editionId, rev, pageCount } = edition;
  const host = useRef<HTMLDivElement>(null);
  const cache = useRef(new Map<number, CachedPage>());
  const [result, setResult] = useState<{ page: number; load: PageStatus }>();

  useLayoutEffect(() => {
    const images = cache.current;
    return () => {
      for (const entry of images.values()) releasePage(entry);
      images.clear();
    };
  }, []);

  useLayoutEffect(() => {
    const container = host.current;
    const images = cache.current;
    let active = true;

    function load(index: number) {
      const cached = images.get(index);
      if (cached) return cached;
      const image = new Image();
      const entry: CachedPage = {
        image,
        pending: decodePage(image, pageUrl(editionId, index, rev)).then(
          (load) => {
            entry.loaded = load;
            // 短暂的错误允许在回到本页时重试。
            if (load.failed && images.get(index) === entry)
              images.delete(index);
            return load;
          },
        ),
      };
      images.set(index, entry);
      return entry;
    }

    const first = Math.max(0, page - 1);
    const last = Math.min(pageCount - 1, page + 2);
    for (const [index, entry] of images) {
      if (index < first || index > last) {
        releasePage(entry);
        images.delete(index);
      }
    }
    const current = load(page);
    function showImage() {
      // 直接挂载解码完成的节点，避免 no-store 协议地址再次加载。
      current.image.alt = `第 ${page + 1} 页`;
      container?.replaceChildren(current.image);
    }
    function display(load: PageStatus) {
      if (!load.failed) showImage();
      setResult({ page, load });
    }
    if (current.loaded) {
      display(current.loaded);
    } else {
      setResult(undefined);
      void current.pending.then((load) => {
        if (active) display(load);
      });
    }
    for (const index of [page + 1, page + 2, page - 1]) {
      if (index >= first && index <= last) void load(index);
    }
    return () => {
      active = false;
      container?.replaceChildren();
    };
  }, [editionId, rev, pageCount, page]);

  const current = result?.page === page ? result.load : undefined;
  return (
    <>
      <div className="viewer-picture" ref={host} />
      {!current && <p role="status">正在加载页面…</p>}
      {current?.failed && (
        <p role="alert">
          这一页无法显示（{current.errorCode ?? "错误码不可用"}）
        </p>
      )}
    </>
  );
}
