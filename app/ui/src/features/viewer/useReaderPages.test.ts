import { act, cleanup, renderHook } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, expect, test, vi } from "vitest";
import { pageUrl } from "../../ipc";
import { useReaderPages } from "./useReaderPages";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

test("跳过广告页连续翻页时保留旧画面，丢弃中间页迟到的解码结果", async () => {
  const edition = { editionId: 17, pageCount: 4, startPage: 0, rev: "ab" };
  const pending = new Map<string, () => void>();
  vi.spyOn(HTMLImageElement.prototype, "decode").mockImplementation(function (
    this: HTMLImageElement,
  ) {
    return new Promise<void>((resolve) => pending.set(this.src, resolve));
  });
  async function decode(page: number) {
    const finish = pending.get(pageUrl(edition.editionId, page, edition.rev));
    if (!finish) throw new Error("未请求原始页 " + page);
    await act(async () => finish());
  }
  const stage = createRef<HTMLDivElement>();
  const session = {
    edition,
    currentPage: { current: 0 },
    setPage: vi.fn(),
    scheduleProgress: vi.fn(),
    ads: new Set([1]),
    marking: undefined,
    showAds: "false" as const,
    setShowAds: vi.fn(),
    waitFrom: Infinity,
  };
  const { result, rerender } = renderHook(
    (rawPage) => useReaderPages({ ...session, rawPage }, stage),
    { initialProps: 0 },
  );
  await decode(0);
  act(() => result.current.move(1));
  expect(session.setPage).toHaveBeenCalledWith(2);
  rerender(2);
  expect(result.current.requestedScreen).toEqual([2]);
  expect(result.current.firstPage).toBe(0);
  expect(result.current.transitioning).toBe(true);
  rerender(3);
  await decode(3);
  expect(result.current.firstPage).toBe(3);
  expect(result.current.transitioning).toBe(false);
  await decode(2);
  expect(result.current.pictures?.map(({ page }) => page)).toEqual([3]);
});
