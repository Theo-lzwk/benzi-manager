import {
  countPerf,
  perfStart,
  elapsedPerf,
  type PerfTimer,
} from "../../state/perfDiag";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { unavailableLabels } from "../../components/displays";
import {
  commands,
  pageUrl,
  toIpcError,
  type EditionId,
  type ErrorCode,
  type OpenEditionResult,
} from "../../ipc";

type CachedPage = {
  image: HTMLImageElement;
  pending: Promise<HTMLImageElement | null>;
  ready: boolean;
};

function release(entry: CachedPage) {
  if (!entry.ready) {
    countPerf("cancels");
    entry.image.removeAttribute("src");
  }
}

export function usePageCache(
  edition: OpenEditionResult | undefined,
  wanted: readonly number[],
  onLandscape: (index: number) => void,
) {
  const { images, source } = useMemo(
    () => ({ images: new Map<number, CachedPage>(), source: edition }),
    [edition],
  );
  const load = useCallback(
    (index: number): Promise<HTMLImageElement | null> => {
      if (!source) return Promise.resolve(null);
      const cached = images.get(index);
      countPerf(cached ? "cacheHits" : "cacheMisses");
      if (cached) return cached.pending;
      const image = new Image();
      image.crossOrigin = "anonymous";
      const started = perfStart();
      image.src = pageUrl(source.editionId, index, source.rev);
      const entry = {
        image,
        ready: false,
        pending: image.decode().then(
          () => {
            if (images.get(index) !== entry) return null;
            elapsedPerf("decodeMs", started);
            entry.ready = true;
            if (image.naturalWidth > image.naturalHeight) onLandscape(index);
            return image;
          },
          () => {
            // 回到失败页或点重试时重新请求。
            if (images.get(index) === entry) images.delete(index);
            return null;
          },
        ),
      };
      images.set(index, entry);
      return entry.pending;
    },
    [images, source, onLandscape],
  );

  useLayoutEffect(() => {
    return () => {
      for (const entry of images.values()) release(entry);
      images.clear();
    };
  }, [images]);

  useLayoutEffect(() => {
    for (const [index, entry] of images) {
      if (!wanted.includes(index)) {
        release(entry);
        images.delete(index);
      }
    }
    for (const index of wanted) void load(index);
  }, [images, load, wanted]);

  return load;
}

const errorLabels: Partial<Record<ErrorCode, string>> = {
  library_offline: unavailableLabels.volume_offline,
  root_missing: unavailableLabels.root_missing,
  not_found: "找不到这一页（文件可能已被移动或删除）",
  io: "读取页面失败",
  unsupported_format: "不支持此页面的格式",
  corrupt_file: "文件已损坏",
  path_not_allowed: "页面路径不在资料库范围内",
  path_not_unicode: "无法识别页面路径",
  permission_denied: "没有读取权限",
  invalid_argument: "页码无效",
  busy: "读取服务繁忙",
  timeout: "读取页面超时",
};

export function PageImage({
  editionId,
  ad,
  page,
  load,
  turnStart,
  focusStage,
  overlay,
  loading,
}: {
  editionId: EditionId;
  ad: boolean;
  page: number;
  load: ReturnType<typeof usePageCache>;
  turnStart: React.RefObject<PerfTimer | undefined>;
  focusStage: () => void;
  overlay: HTMLDivElement | null;
  loading: (page: number, pending: boolean) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const [attempt, setAttempt] = useState(0);
  const [result, setResult] = useState<{ attempt: number; error?: string }>();

  useLayoutEffect(() => {
    const container = host.current;
    let active = true;
    async function show() {
      const started = turnStart.current ?? perfStart();
      const image = await load(page);
      if (!active) return;
      if (image) {
        // 直接挂载解码完成的节点，避免 no-store 协议地址再次加载。
        image.alt = `第 ${page + 1} 页`;
        image.draggable = false;
        if (container) {
          container.replaceChildren(image);
          elapsedPerf("displayMs", started);
        }
        setResult({ attempt });
        return;
      }
      let code: ErrorCode | null;
      try {
        code = await commands.pageProbe({ editionId, index: page });
      } catch (error) {
        code = toIpcError(error).code;
      }
      if (active)
        setResult({
          attempt,
          error: (code && errorLabels[code]) || "图像解码失败",
        });
    }
    void show();
    return () => {
      active = false;
      container?.replaceChildren();
    };
  }, [attempt, editionId, load, page, turnStart]);

  const current = result?.attempt === attempt ? result : undefined;
  useLayoutEffect(() => {
    if (current) return;
    const timer = setTimeout(() => loading(page, true), 300);
    return () => {
      clearTimeout(timer);
      loading(page, false);
    };
  }, [current, loading, page]);
  return (
    <div className="viewer-page" data-loading={!current}>
      {ad && <b className="viewer-ad-badge">广告</b>}
      <div className="viewer-picture" ref={host} />
      {current?.error &&
        overlay &&
        createPortal(
          <div className="viewer-page-error">
            <p role="alert">这一页无法显示：{current.error}</p>
            <button
              type="button"
              onClick={() => {
                focusStage();
                setAttempt(attempt + 1);
              }}
            >
              重试
            </button>
          </div>,
          overlay,
        )}
    </div>
  );
}
