import type {
  MouseEvent as ReactMouseEvent,
  PointerEvent as ReactPointerEvent,
} from "react";

// 触摸抬起后浏览器可能重新命中 click 的目标，甚至穿过已关闭的弹窗。
// 只跟踪起于标签区的这次按下。下一次独立按下立即接管，无需等待。
const accepted = new WeakSet<Event>();

function control(target: EventTarget | null) {
  if (target instanceof HTMLDialogElement) return target;
  return target instanceof Element ? target.closest("button") : null;
}

export function isPointerClick(event: MouseEvent) {
  return event.detail > 0 || ("pointerType" in event && !!event.pointerType);
}

function begin(event: ReactPointerEvent) {
  if (event.button !== 0) return;
  const { pointerId } = event;
  const start = control(event.target);
  const gesture = new AbortController();
  const options = { capture: true, signal: gesture.signal };
  let released = false;
  let valid =
    !!start && !start.matches(":disabled") && event.isPrimary !== false;
  // 同一个节点也可能从批量选择变成单项添加，或在保存期间禁用再恢复。
  const changes = new MutationObserver(() => {
    valid = false;
  });
  if (start)
    changes.observe(start, {
      attributes: true,
      attributeFilter: [
        "disabled",
        "aria-pressed",
        "aria-expanded",
        "data-tag-action",
      ],
    });
  function finish() {
    changes.disconnect();
    gesture.abort();
  }
  const matches = (target: EventTarget | null) =>
    valid &&
    start?.isConnected &&
    !start.matches(":disabled") &&
    control(target) === start;
  window.addEventListener(
    "pointerup",
    (up) => {
      if (up.pointerId !== pointerId) return;
      released = !!matches(up.target);
    },
    options,
  );
  // 即使旧标签、菜单或整个阅读面板已经卸载，也要核实本次触摸的最终落点。
  window.addEventListener(
    "click",
    (click) => {
      if (!isPointerClick(click)) return;
      if (released && matches(click.target) && !changes.takeRecords().length) {
        accepted.add(click);
      } else {
        click.preventDefault();
        click.stopPropagation();
      }
      finish();
    },
    options,
  );
  window.addEventListener("blur", finish, { signal: gesture.signal });
  for (const name of ["pointerdown", "pointercancel", "pagehide"])
    window.addEventListener(name, finish, options);
}

export const tagPress = {
  onPointerDownCapture: begin,
  onClickCapture(event: ReactMouseEvent) {
    // 在其他区域按下或手势已取消时，不能在标签区补出一次点击。
    if (isPointerClick(event.nativeEvent) && !accepted.has(event.nativeEvent)) {
      event.preventDefault();
      event.stopPropagation();
    }
  },
};
