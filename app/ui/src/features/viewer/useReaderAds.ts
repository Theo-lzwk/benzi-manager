import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  commands,
  toIpcError,
  type EditionId,
  type IpcError,
  type OpenEditionResult,
} from "../../ipc";
import { useResource } from "../../state/useResource";
import { useAdRemoval } from "../ads/useAdRemoval";
import { useFeedback } from "../../state/feedback";
import { useUiPref } from "../../state/uiPrefs";
import { useReaderProgress } from "./useReaderProgress";

export function useReaderAds(
  editionId: EditionId,
  {
    previousSave,
    startPage,
    refreshRevision,
    favoritesRevision,
  }: {
    previousSave?: Promise<void>;
    startPage?: number;
    refreshRevision?: number;
    favoritesRevision?: number;
  },
) {
  const { report } = useFeedback();
  const [edition, setEdition] = useState<OpenEditionResult>();
  const [error, setError] = useState<IpcError>();
  const [rawPage, setPage] = useState(0);
  const [showAds, setShowAds] = useUiPref("reader.showAds");
  const [savedAds, setAds] = useState<ReadonlySet<number>>(new Set());
  const [marking, setMarking] = useState<{ page: number; marked: boolean }>();
  // 只覆盖正在操作的这一页，后台检查返回的其他页仍然有效。
  const ads = useMemo(() => {
    if (!marking) return savedAds;
    const next = new Set(savedAds);
    if (marking.marked) next.add(marking.page);
    else next.delete(marking.page);
    return next;
  }, [savedAds, marking]);
  const [checkedEdition, setCheckedEdition] = useState<OpenEditionResult>();
  const adRevision = useRef(0);
  // 检查和手工操作可能交错完成。发生交错时重读已提交的标记，
  // 避免迟到的响应覆盖用户决定或遗漏其他页的新命中。
  const applyAds = useCallback(
    async (started: number, pages: number[]) => {
      const revision = ++adRevision.current;
      const latest =
        started === revision - 1
          ? pages
          : await commands.adsPages({ editionId });
      if (revision === adRevision.current) setAds(new Set(latest));
    },
    [editionId],
  );
  useEffect(() => {
    if (!edition) return;
    let active = true;
    const release = () => {
      if (active) setCheckedEdition(edition);
    };
    const timeout = window.setTimeout(release, 2000);
    const started = adRevision.current;
    void commands
      .adsCheck({ editionId })
      .then((pages) => {
        if (active) return applyAds(started, pages);
      })
      .catch((error) => {
        if (active) report(error);
      })
      .finally(release);
    return () => {
      window.clearTimeout(timeout);
      active = false;
    };
  }, [edition, editionId, report, applyAds]);

  // 删除后必须等新版本和页码都就绪，才能恢复进度写入。
  const currentPage = useRef(0);
  const refreshing = useRef(false);
  const { scheduleProgress, flushProgress, drainProgress } = useReaderProgress(
    editionId,
    edition,
    currentPage,
    refreshing,
  );
  useEffect(() => {
    let active = true;
    async function open() {
      try {
        await previousSave;
        if (!active) return;
        // 先应用已有标记，不等后台解码才隐藏已知广告。
        const [result, known] = await Promise.all([
          commands.editionOpen({ editionId }),
          commands.adsPages({ editionId }).catch(() => []),
        ]);
        if (!active) return;
        currentPage.current = Math.max(
          0,
          Math.min(startPage ?? result.startPage, result.pageCount - 1),
        );
        setPage(currentPage.current);
        setAds(new Set(known));
        setEdition(result);
      } catch (failure) {
        if (active) setError(toIpcError(failure));
      }
    }
    void open();
    return () => {
      active = false;
    };
  }, [editionId, previousSave, startPage]);

  const lastRevision = useRef(refreshRevision);
  useEffect(() => {
    if (lastRevision.current === refreshRevision || !edition) return;
    lastRevision.current = refreshRevision;
    if (refreshing.current) return;
    let active = true;
    void commands.editionPreview({ editionId }).then(
      (updated) => {
        if (!active || refreshing.current || updated.rev === edition.rev)
          return;
        setEdition(updated);
        setPage(
          Math.max(0, Math.min(currentPage.current, updated.pageCount - 1)),
        );
      },
      (failure) => {
        if (active) report(failure);
      },
    );
    return () => {
      active = false;
    };
  }, [refreshRevision, edition, editionId, report]);
  const [retryRefresh, setRetryRefresh] = useState<() => void>();
  const loadBookmarks = useCallback(
    () => commands.favoritesOfEdition({ editionId }),
    [editionId],
  );
  const bookmarks = useResource(loadBookmarks, favoritesRevision);
  const waitFrom =
    edition && checkedEdition !== edition && showAds === "false"
      ? edition.pageCount - 10
      : Infinity;

  async function toggleAd(firstPage: number, dismiss: () => void) {
    if (marking) return;
    dismiss();
    const marked = !ads.has(firstPage);
    setMarking({ page: firstPage, marked });
    setCheckedEdition(edition);
    const started = adRevision.current;
    try {
      const change = marked ? commands.adsMark : commands.adsUnmark;
      await applyAds(started, await change({ editionId, page: firstPage }));
    } catch (error) {
      report(error);
    } finally {
      setMarking(undefined);
    }
  }
  async function refreshAfterRemoval(planned: number[], failed = false) {
    const previous = currentPage.current;
    const oldCount = edition?.pageCount ?? 0;
    ++adRevision.current;
    setEdition(undefined);
    setAds(new Set());
    bookmarks.update(() => []);
    async function refresh() {
      setRetryRefresh(undefined);
      setError(undefined);
      try {
        const updated = await commands.editionPreview({ editionId });
        // 目录按确认顺序逐张回收，中途失败时只迁移已经移走的前缀。
        const deleted = failed
          ? planned.slice(0, Math.max(0, oldCount - updated.pageCount))
          : planned;
        const next = previous - deleted.filter((p) => p < previous).length;
        currentPage.current = Math.max(
          0,
          Math.min(updated.pageCount - 1, next),
        );
        setPage(currentPage.current);
        bookmarks.reload();
        setEdition(updated);
        refreshing.current = false;
      } catch (failure) {
        setError(toIpcError(failure));
        setRetryRefresh(() => () => void refresh());
      }
    }
    await refresh();
  }
  const removal = useAdRemoval(
    editionId,
    refreshAfterRemoval,
    async () => {
      refreshing.current = true;
      await drainProgress();
    },
    (pages) => refreshAfterRemoval(pages, true),
  );

  return {
    edition,
    error,
    retryRefresh,
    bookmarks,
    rawPage,
    setPage,
    currentPage,
    scheduleProgress,
    flushProgress,
    ads,
    marking,
    showAds,
    setShowAds,
    waitFrom,
    toggleAd,
    removal,
  };
}
