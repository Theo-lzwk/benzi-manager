import { useLayoutEffect } from "react";
import type { Navigation, Page } from "./navigation";

function cards(root: HTMLElement) {
  return Array.from(root.querySelectorAll<HTMLElement>("[data-work-id]"));
}
export function capture(root: HTMLElement, page: Page) {
  page.top = root.scrollTop;
  const { top, bottom } = root.getBoundingClientRect();
  for (const [index, node] of cards(root).entries()) {
    const rect = node.getBoundingClientRect();
    if (rect.bottom > top && rect.top < bottom) {
      page.anchor = {
        id: Number(node.dataset.workId),
        offset: rect.top - top,
        index,
      };
      return;
    }
  }
  page.anchor = undefined;
}

export function restore(root: HTMLElement, page: Page) {
  const anchor = page.anchor;
  if (anchor) {
    const node = root.querySelector<HTMLElement>(
      '[data-work-id="' + anchor.id + '"]',
    );
    if (node) {
      root.scrollTop +=
        node.getBoundingClientRect().top -
        root.getBoundingClientRect().top -
        anchor.offset;
      return true;
    }
  }
  root.scrollTop = page.top ?? 0;
  return !anchor && Math.abs(root.scrollTop - (page.top ?? 0)) < 1;
}

// 数据到达后再定位，用户开始操作即停止自动调整。
export function useScrollAnchor(nav: Navigation, page: Page) {
  // 删除响应可能在返回后才到达，同一历史项的列表节点会被替换。
  const shelfKey = nav.shelfKey(page);
  useLayoutEffect(() => {
    const main = document.querySelector<HTMLElement>(
      ".mobile main:not([hidden])",
    );
    if (!main) return;
    const surface = () =>
      main.querySelector<HTMLElement>(".searchLayer") ?? main;
    let pending = !!(page.anchor || page.top);
    function position() {
      if (pending && restore(surface(), page)) pending = false;
    }
    const observer = new MutationObserver(position);
    observer.observe(main, { childList: true, subtree: true });
    if (!pending) surface().scrollTop = 0;
    position();
    let timer = 0;
    function scroll(event: Event) {
      if (event.target !== surface() || pending) return;
      capture(surface(), page);
      clearTimeout(timer);
      timer = window.setTimeout(nav.save, 180);
    }
    function interrupt() {
      pending = false;
    }
    function resize() {
      pending = true;
      position();
    }
    main.addEventListener("scroll", scroll, true);
    main.addEventListener("pointerdown", interrupt, true);
    main.addEventListener("wheel", interrupt, true);
    window.addEventListener("resize", resize);
    window.addEventListener("pagehide", nav.save);
    document.addEventListener("visibilitychange", nav.save);
    return () => {
      observer.disconnect();
      clearTimeout(timer);
      main.removeEventListener("scroll", scroll, true);
      main.removeEventListener("pointerdown", interrupt, true);
      main.removeEventListener("wheel", interrupt, true);
      window.removeEventListener("resize", resize);
      window.removeEventListener("pagehide", nav.save);
      document.removeEventListener("visibilitychange", nav.save);
      nav.save();
    };
  }, [nav, page, shelfKey]);
}
