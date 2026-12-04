import { useLayoutEffect, useRef, useState } from "react";
import { pageUrl, type OpenEditionResult } from "../../ipc";

type PageLoad =
  { image: HTMLImageElement } | { errorCode?: number; failed: true };
type CachedPage = { pending: Promise<PageLoad>; loaded?: PageLoad };

async function decodePage(url: string): Promise<PageLoad> {
  const image = new Image();
  const started = performance.now();
  image.src = url;
  try {
    await image.decode();
    return { image };
  } catch {
    // img 的错误事件没有 HTTP 状态。浏览器公开资源计时时才有错误码。
    const failed = performance
      .getEntriesByName(image.src, "resource")
      .filter((entry) => entry.startTime >= started)
      .at(-1) as PerformanceResourceTiming | undefined;
    const code = failed?.responseStatus ?? 0;
    return { failed: true, errorCode: code >= 400 ? code : undefined };
  }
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
  const [result, setResult] = useState<{ page: number; load: PageLoad }>();

  useLayoutEffect(() => {
    const container = host.current;
    const images = cache.current;
    let active = true;

    function load(index: number) {
      const cached = images.get(index);
      if (cached) return cached;
      const entry: CachedPage = {
        pending: decodePage(pageUrl(editionId, index, rev)).then((load) => {
          entry.loaded = load;
          return load;
        }),
      };
      images.set(index, entry);
      return entry;
    }

    const first = Math.max(0, page - 1);
    const last = Math.min(pageCount - 1, page + 2);
    for (const index of images.keys()) {
      if (index < first || index > last) images.delete(index);
    }
    function showImage(load: PageLoad) {
      if ("image" in load) {
        // 直接挂载解码完成的节点，避免 no-store 协议地址再次加载。
        load.image.alt = `第 ${page + 1} 页`;
        container?.replaceChildren(load.image);
      }
    }

    const current = load(page);
    if (current.loaded) showImage(current.loaded);
    void current.pending.then((load) => {
      if (!active) return;
      if (!container?.hasChildNodes()) showImage(load);
      setResult({ page, load });
    });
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
      {current && "failed" in current && (
        <p role="alert">
          这一页无法显示（{current.errorCode ?? "错误码不可用"}）
        </p>
      )}
    </>
  );
}
