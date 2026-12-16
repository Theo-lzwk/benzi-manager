import {
  countPerf,
  perfStart,
  elapsedPerf,
  type PerfTimer,
} from "../../state/perfDiag";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";

import { unavailableLabels } from "../../components/displays";
import {
  commands,
  pageUrl,
  toIpcError,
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
  targets: readonly number[],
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
      image.alt = "第 " + (index + 1) + " 页";
      image.draggable = false;
      image.crossOrigin = "anonymous";
      const started = perfStart();
      image.fetchPriority = targets.includes(index) ? "high" : "low";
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
    [images, source, onLandscape, targets],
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
    // 目标不排在预读后面，已预读的目标直接提升优先级。相邻两屏最多四张。
    for (const index of targets) if (wanted.includes(index)) void load(index);
    for (const [index, entry] of images)
      entry.image.setAttribute(
        "fetchpriority",
        targets.includes(index) ? "high" : "low",
      );
    for (const index of wanted.filter((i) => !targets.includes(i)).slice(0, 4))
      void load(index);
  }, [images, load, wanted, targets]);

  return useMemo(() => ({ load, images }), [load, images]);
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

type Picture = { page: number; image: HTMLImageElement };
type Frame = {
  edition: OpenEditionResult;
  target: readonly number[];
  pictures: Picture[];
  error?: string;
};

export function useDisplayedScreen(
  edition: OpenEditionResult | undefined,
  target: readonly number[],
  blocked: boolean,
  { load, images: cache }: ReturnType<typeof usePageCache>,
  turnStartRef: React.RefObject<PerfTimer | undefined>,
) {
  const [frame, setFrame] = useState<Frame>();
  const [attempt, retry] = useState(0);
  const [slowTarget, setSlowTarget] = useState<readonly number[]>();
  const current = frame?.edition === edition && frame?.target === target;
  const pending = !!target.length && !current;
  useLayoutEffect(() => {
    if (!edition || !target.length) return;
    if (blocked) return;
    let active = true;
    const started = turnStartRef.current ?? perfStart();
    async function show(source: OpenEditionResult) {
      // 预读命中时在布局阶段同步提交，下一次输入即可操作新画面。
      const images = target.every((page) => cache.get(page)?.ready)
        ? target.map((page) => cache.get(page)!.image)
        : await Promise.all(target.map(load));
      if (!active) return;
      const failed = images.indexOf(null);
      if (failed < 0) {
        setFrame({
          edition: source,
          target,
          pictures: images.map((image, i) => ({
            page: target[i],
            image: image!,
          })),
        });
        return;
      }
      let code: ErrorCode | null;
      try {
        code = await commands.pageProbe({
          editionId: source.editionId,
          index: target[failed],
        });
      } catch (error) {
        code = toIpcError(error).code;
      }
      if (active)
        setFrame({
          edition: source,
          target,
          pictures: [],
          error: (code && errorLabels[code]) || "图像解码失败",
        });
    }
    turnStartRef.current = started;
    void show(edition);
    return () => {
      active = false;
    };
  }, [edition, target, blocked, load, attempt, turnStartRef, cache]);
  useLayoutEffect(() => {
    if (!pending) {
      turnStartRef.current = undefined;
      return;
    }
    const timer = setTimeout(() => setSlowTarget(target), 300);
    return () => clearTimeout(timer);
  }, [pending, target, turnStartRef]);
  return {
    pictures: frame?.edition === edition ? frame?.pictures : undefined,
    error: current ? frame?.error : undefined,
    pending,
    slow: slowTarget === target,
    retry: () => {
      setFrame(undefined);
      retry((n) => n + 1);
    },
  };
}

export function PageImage({
  image,
  ad,
  pending,
  turnStart: turnStartRef,
}: {
  image?: HTMLImageElement;
  ad: boolean;
  pending: boolean;
  turnStart: React.RefObject<PerfTimer | undefined>;
}) {
  const host = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const container = host.current;
    if (!image || !container) return;

    container.replaceChildren(image);
    elapsedPerf("displayMs", turnStartRef.current);
    return () => container.replaceChildren();
  }, [image, turnStartRef]);
  return (
    <div className="viewer-page" data-loading={pending}>
      {ad && <b className="viewer-ad-badge">广告</b>}
      <div className="viewer-picture" ref={host} />
    </div>
  );
}
