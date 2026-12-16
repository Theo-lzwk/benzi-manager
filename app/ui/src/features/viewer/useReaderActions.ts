import { useCallback, useState, type RefObject } from "react";
import { commands, type EditionId, type WorkId } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { usePageInfo, usePageActions } from "./PageActions";
import type { useReaderPages } from "./useReaderPages";
import type { useReaderAds } from "./useReaderAds";

export function useReaderActions(
  editionId: EditionId,
  {
    edition,
    bookmarks,
    ads,
    marking,
    removal,
    toggleAd: mark,
  }: Pick<
    ReturnType<typeof useReaderAds>,
    "edition" | "bookmarks" | "ads" | "marking" | "removal" | "toggleAd"
  >,
  {
    count,
    firstPage,
    pageUnavailable,
    blocked,
  }: Pick<
    ReturnType<typeof useReaderPages>,
    "count" | "firstPage" | "pageUnavailable" | "blocked"
  >,
  stage: RefObject<HTMLDivElement | null>,
  dismiss: () => void,
  drawer?: { refresh: number; onChanged: (id: WorkId) => void },
) {
  const { report } = useFeedback();
  const workId = edition?.workId;
  const readWork = useCallback(
    async () =>
      workId === undefined ? undefined : commands.workGet({ workId }),
    [workId],
  );
  const work = useResource(readWork, drawer?.refresh);
  const rating = work.value?.card.rating ?? null;
  const [savingRating, setSavingRating] = useState(false);
  async function rate(value: number | null) {
    if (workId === undefined || savingRating) return;
    setSavingRating(true);
    try {
      await commands.workSetRating({ workId, rating: value });
      work.update(
        (detail) =>
          detail && {
            ...detail,
            card: { ...detail.card, rating: value },
            ratingSource: value === null ? null : "manual",
          },
      );
      drawer?.onChanged(workId);
      if (value === null) work.reload();
    } catch (error) {
      report(error);
    } finally {
      setSavingRating(false);
    }
  }
  const result = usePageInfo(
    editionId,
    firstPage,
    !pageUnavailable ? edition?.rev : undefined,
  );
  const image = () =>
    stage.current?.querySelector<HTMLImageElement>(
      ".viewer-page:first-child img",
    ) ?? null;
  const actions = usePageActions({ editionId, page: firstPage }, image);
  const selected = bookmarks.value?.find((item) => item.page === firstPage);
  const [savingBookmark, setSavingBookmark] = useState(false);
  async function toggleBookmark() {
    if (pageUnavailable || savingBookmark || !count || !bookmarks.value) return;
    dismiss();
    setSavingBookmark(true);
    try {
      if (selected) {
        await commands.favoritesRemove({ id: selected.id });
        bookmarks.update((items) =>
          items.filter((item) => item.id !== selected.id),
        );
      } else {
        const { id } = await commands.favoritesAdd({
          editionId,
          page: firstPage,
        });
        bookmarks.update((items) =>
          items.some((item) => item.id === id)
            ? items
            : [...items, { id, page: firstPage }],
        );
      }
      actions.notify(selected ? "已取消收藏" : "已收藏这一页");
      bookmarks.reload();
    } catch (error) {
      report(error);
    } finally {
      setSavingBookmark(false);
    }
  }
  const adLabel = ads.has(firstPage) ? "取消广告标记" : "标记为广告页";
  const runFile = (action: Parameters<typeof actions.run>[0]) => {
    if (!pageUnavailable) void actions.run(action);
  };

  function toggleAd() {
    if (!count || (pageUnavailable && !blocked)) return;
    return mark(firstPage, dismiss);
  }
  return {
    workId,
    canOpenDetail: !!drawer && workId !== undefined,
    work,
    rating,
    savingRating,
    rate,
    result,
    notice: actions.notice,
    selected,
    bookmarks,
    savingBookmark,
    toggleBookmark,
    adLabel,
    toggleAd,
    canRemove: !!ads.size && !marking && !removal.busy,
    removeAds: removal.start,
    runFile,
  };
}
