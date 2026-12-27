import { useLayoutEffect } from "react";
import { isShelf, type Navigation, type Page } from "./navigation";

const ANCHOR_SELECTOR = "[data-work-id], [data-scroll-anchor]";
const pendingRoots = new WeakSet<HTMLElement>();

function anchorId(node: HTMLElement) {
  const raw = node.dataset.workId ?? node.dataset.scrollAnchor;
  const parsed = Number(raw);
  return Number.isSafeInteger(parsed) && parsed >= 1 ? parsed : undefined;
}

function cards(root: HTMLElement) {
  return Array.from(root.querySelectorAll<HTMLElement>(ANCHOR_SELECTOR));
}

export function isScrollRestorePending(root: HTMLElement) {
  return pendingRoots.has(root);
}

export function hasAnchorCards(root: HTMLElement) {
  return root.querySelector(ANCHOR_SELECTOR) !== null;
}

export function capture(root: HTMLElement, page: Page) {
  page.top = root.scrollTop;
  const { top, bottom } = root.getBoundingClientRect();
  for (const [index, node] of cards(root).entries()) {
    const rect = node.getBoundingClientRect();
    if (rect.bottom > top && rect.top < bottom) {
      const id = anchorId(node);
      if (id !== undefined) {
        page.anchor = {
          id,
          offset: rect.top - top,
          index,
        };
        return;
      }
    }
  }
  page.anchor = undefined;
}

export function restore(root: HTMLElement, page: Page) {
  const anchor = page.anchor;
  if (anchor) {
    const node = root.querySelector<HTMLElement>(
      `[data-work-id="${anchor.id}"], [data-scroll-anchor="${anchor.id}"]`,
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

const SHELF_FADE_DISTANCE = 48;
const headingEdges = new WeakMap<HTMLElement, number>();

// 标题随屏幕姿态、字号和搜索框变高。只在布局变化时测量，滚动中复用内容坐标。
export function measureShelfHeading(main: HTMLElement, heading: HTMLElement) {
  const rect = heading.getBoundingClientRect();
  if (rect.height > 0)
    headingEdges.set(
      main,
      main.scrollTop + rect.bottom - main.getBoundingClientRect().top,
    );
  syncScrolledAttr(main);
}

// 正常滚动、锚点恢复和布局重排使用同一进度。返回可开始收栏的位置。
export function syncScrolledAttr(node: HTMLElement | null) {
  if (!node) return;
  const top = node.scrollTop;
  if (top > 0) node.dataset.scrolled = "true";
  else node.removeAttribute("data-scrolled");
  if (!node.hasAttribute("data-home-shelf")) return;
  const edge = headingEdges.get(node) ?? 56;
  const progress = Math.max(0, Math.min(1, (top - edge) / SHELF_FADE_DISTANCE));
  const value = progress.toFixed(4);
  if (node.style.getPropertyValue("--shelf-raised") !== value)
    node.style.setProperty("--shelf-raised", value);
  return edge + SHELF_FADE_DISTANCE;
}

// 数据到达后再定位，用户开始操作即停止自动调整。
export function useScrollAnchor(nav: Navigation, page: Page) {
  // 删除响应可能在返回后才到达，同一历史项的列表节点会被替换。
  const shelfKey = nav.shelfKey(page);
  const segment = isShelf(page) ? undefined : page.segment;
  useLayoutEffect(() => {
    const main = document.querySelector<HTMLElement>(
      ".mobile main:not([hidden])",
    );
    if (!main) return;
    const root = main;
    const surface = () =>
      root.querySelector<HTMLElement>(".searchLayer") ?? root;
    const shelf = isShelf(page);
    let pending = false;
    let interrupted = false;
    let raf1 = 0;
    let raf2 = 0;
    function clearRafs() {
      if (raf1) {
        window.cancelAnimationFrame(raf1);
        raf1 = 0;
      }
      if (raf2) {
        window.cancelAnimationFrame(raf2);
        raf2 = 0;
      }
    }
    function setPending(next: boolean) {
      pending = next;
      const target = surface();
      if (next) pendingRoots.add(target);
      else pendingRoots.delete(target);
    }
    setPending(!!(page.anchor || page.top));
    function settleAfterLayout(
      savedAnchor: Page["anchor"],
      savedTop: Page["top"],
      programmedTop: number,
    ) {
      if (shelf || !savedAnchor || interrupted) return;
      clearRafs();
      const targetPage: Page = { ...page, anchor: savedAnchor, top: savedTop };
      let expectedTop = programmedTop;
      const align = () => {
        if (interrupted) return false;
        const s = surface();
        if (Math.abs(s.scrollTop - expectedTop) >= 2) return false;
        restore(s, targetPage);
        expectedTop = s.scrollTop;
        page.top = s.scrollTop;
        page.anchor = savedAnchor;
        return true;
      };
      // content-visibility: auto 卡片在首次绘制帧后才算出真实高度，补做一次帧后对齐。
      raf1 = window.requestAnimationFrame(() => {
        raf1 = 0;
        if (!align()) return;
        raf2 = window.requestAnimationFrame(() => {
          raf2 = 0;
          align();
        });
      });
    }
    function captureIfSafe() {
      if (pending || root.hidden || !root.isConnected) return;
      const s = surface();
      if (
        s.hidden ||
        s.closest("[hidden]") ||
        (s.scrollTop === 0 && !hasAnchorCards(s) && (page.top || page.anchor))
      )
        return;
      capture(s, page);
    }
    const clearBeforeNavigate = nav.setBeforeNavigate((current) => {
      if (current === page) captureIfSafe();
    });
    function position() {
      if (!pending || root.hidden || !root.isConnected) return;
      const savedAnchor = page.anchor;
      const savedTop = page.top;
      const s = surface();
      if (restore(s, page)) {
        syncScrolledAttr(s);
        setPending(false);
        settleAfterLayout(savedAnchor, savedTop, s.scrollTop);
      }
    }
    const observer = new MutationObserver(position);
    observer.observe(root, { childList: true, subtree: true });
    if (!pending) {
      const s = surface();
      s.scrollTop = 0;
      syncScrolledAttr(s);
    }
    position();
    let timer = 0;
    function scroll(event: Event) {
      if (
        event.target !== surface() ||
        pending ||
        root.hidden ||
        !root.isConnected
      )
        return;
      capture(surface(), page);
      clearTimeout(timer);
      timer = window.setTimeout(nav.save, 180);
    }
    function interrupt() {
      interrupted = true;
      clearRafs();
      setPending(false);
    }
    function resize() {
      interrupted = false;
      clearRafs();
      setPending(true);
      position();
    }
    main.addEventListener("scroll", scroll, true);
    main.addEventListener("pointerdown", interrupt, true);
    main.addEventListener("wheel", interrupt, true);
    window.addEventListener("resize", resize);
    window.addEventListener("pagehide", nav.save);
    document.addEventListener("visibilitychange", nav.save);
    return () => {
      clearBeforeNavigate();
      clearRafs();
      pendingRoots.delete(surface());
      pendingRoots.delete(main);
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
  }, [nav, page, shelfKey, segment]);
}
