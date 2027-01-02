import {
  useCallback,
  useEffect,
  useRef,
  type FormEvent,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type WheelEvent,
} from "react";
import type { MenuOutsidePress } from "../../components/ContextMenu";

type Point = { x: number; y: number; time: number };
type Action = {
  target: Element;
  label: string | null;
  bounds: DOMRect | null;
  down: Point;
  up: Point;
};

// 换层后浏览器有时重新从 1 计数。相邻两击仍可能落在原控件之内或紧靠其边缘。
const clickInterval = 500;
const clickRadius = 4;

function point(
  event: Pick<MouseEvent, "clientX" | "clientY" | "timeStamp">,
): Point {
  return { x: event.clientX, y: event.clientY, time: event.timeStamp };
}

function boundsOf(action: Element) {
  if (action instanceof HTMLDialogElement) return null;
  const hit =
    action instanceof HTMLInputElement
      ? (action.labels?.[0] ?? action)
      : action;
  return hit.getBoundingClientRect();
}

function inside(bounds: DOMRect, { x, y }: Point, margin = 0) {
  return (
    x >= bounds.left - margin &&
    x < bounds.right + margin &&
    y >= bounds.top - margin &&
    y < bounds.bottom + margin
  );
}

function continuation(
  last: Action,
  start: Point,
  end: Point,
  count: number,
  action?: Element | null,
) {
  // 浏览器明确报告多击时无需推测距离和时间。补判时以按下时刻为准，
  // 第二击即使停留、滑动到别处再松开也不能代替下一步。
  if (count > 1) return true;
  if (start.time - last.up.time > clickInterval) return false;
  // 遮罩关闭前取不到下层受击区。只对已关闭的遮罩反查露出的控件，
  // 不放大普通按钮的边界，保留原按钮外侧的独立确认。
  const revealed =
    !last.bounds && !last.target.isConnected && action && boundsOf(action);
  const prior = [last.down, last.up];
  if (revealed && prior.some((p) => inside(revealed, p, clickRadius)))
    return true;
  return [start, end].some(
    (p) =>
      (last.bounds && inside(last.bounds, p)) ||
      prior.some(
        ({ x, y }) =>
          Math.abs(x - p.x) <= clickRadius && Math.abs(y - p.y) <= clickRadius,
      ),
  );
}

function control(target: EventTarget) {
  if (!(target instanceof Element)) return;
  if (target instanceof HTMLDialogElement) return target;
  const node = target.closest(
    "button, label, input[type=radio], input[type=checkbox], [role=option]",
  );
  if (node instanceof HTMLLabelElement)
    return node.control instanceof HTMLInputElement &&
      (node.control.type === "radio" || node.control.type === "checkbox")
      ? node.control
      : null;
  return node;
}

// 同一个表头可连续切换顺序，label 也会转发点击给自己的选框。
// 原词的屏蔽和取消屏蔽会复用同一按钮，须对照动作发生前的名称。
function sameControl(last: Action, action: Element) {
  // 免确认写入被拒后原按钮仍在，连击不能成为第二次提交。
  if (action.hasAttribute("data-tag-direct-write")) return false;
  // 只读翻页失败后会替换加载按钮。同一列表可以立即重试，不能落到新出现的选项。
  const page = action.getAttribute("data-tag-page");
  if (page && page === last.target.getAttribute("data-tag-page")) return true;
  return (
    last.target === action &&
    last.label === action.getAttribute("aria-label") &&
    !(
      action instanceof HTMLButtonElement &&
      action.form &&
      action.type === "submit"
    )
  );
}

type Axis = {
  position: number;
  limit: number;
  origin: number;
  clamped: boolean;
};

function axis(position: number, limit: number): Axis {
  return { position, origin: position, limit, clamped: false };
}

// origin 是不主动滚动时的预计位置。列表变短会收回底部，滚动锚点也可能
// 随内容移动。只扣除这次尺寸变化能解释的位移，往返以最终净位移判断。
function sample(axis: Axis, position: number, limit: number) {
  const delta = position - axis.position;
  const resize = limit - axis.limit;
  if (resize && axis.origin > limit) {
    axis.origin = limit;
    axis.clamped = true;
  } else if (delta * resize > 0) {
    axis.origin +=
      Math.sign(delta) * Math.min(Math.abs(delta), Math.abs(resize));
  }
  axis.position = position;
  axis.limit = limit;
  return delta !== 0 && resize === 0;
}

function watchContainer(node: Element, last: Action) {
  const x = axis(node.scrollLeft, node.scrollWidth - node.clientWidth);
  const y = axis(node.scrollTop, node.scrollHeight - node.clientHeight);
  let reached: Pick<Action, "target" | "label" | "bounds"> | undefined;

  function update() {
    const horizontal = sample(
      x,
      node.scrollLeft,
      node.scrollWidth - node.clientWidth,
    );
    const vertical = sample(
      y,
      node.scrollTop,
      node.scrollHeight - node.clientHeight,
    );
    // 底部在刷新前已主动滚到另一行，刷新后可能恰好也是新底。记录最后
    // 一次滚动的实际命中，折返、落空都覆盖旧命中，不能只记曾经离开。
    if ((horizontal || vertical) && last.target.isConnected) {
      const hit = node.ownerDocument.elementFromPoint?.(last.up.x, last.up.y);
      const target = hit && control(hit);
      reached =
        target && target !== last.target && node.contains(target)
          ? {
              target,
              label: target.getAttribute("aria-label"),
              bounds: boundsOf(target),
            }
          : undefined;
    }
  }

  function movedTo(action: Element, start: Point) {
    // 页面滚动不能证明弹层里的目标移动了，同一按钮改名也不算换行。
    const dialog = action.closest("dialog");
    if (
      action === last.target ||
      !node.isConnected ||
      !node.contains(action) ||
      (dialog && !dialog.contains(node))
    )
      return false;
    update();
    if (
      (x.clamped || y.clamped) &&
      reached?.target === action &&
      reached.label === action.getAttribute("aria-label") &&
      reached.bounds &&
      inside(reached.bounds, start)
    )
      return true;

    const dx = x.position - x.origin;
    const dy = y.position - y.origin;
    if (Math.max(Math.abs(dx), Math.abs(dy)) <= clickRadius) return false;
    // 还原主动滚动后，原按钮仍在按下点，或露出的按钮本来就能点到，
    // 都不能由微动推断用户有意切到了另一个目标。
    const bounds = boundsOf(action);
    return (
      !(
        last.bounds &&
        inside(last.bounds, { ...start, x: start.x + dx, y: start.y + dy })
      ) &&
      !(
        bounds && inside(bounds, { ...start, x: start.x - dx, y: start.y - dy })
      )
    );
  }

  node.addEventListener("scroll", update);
  return {
    update,
    movedTo,
    stop: () => node.removeEventListener("scroll", update),
  };
}

function pointerId(nativeEvent: Event) {
  return "pointerId" in nativeEvent &&
    typeof nativeEvent.pointerId === "number" &&
    nativeEvent.pointerId > 0
    ? nativeEvent.pointerId
    : undefined;
}

function pressLabel(action: ReturnType<typeof control>) {
  return action?.getAttribute("aria-label") ?? action?.textContent;
}

function device(event: Event) {
  return "pointerType" in event && typeof event.pointerType === "string"
    ? event.pointerType
    : "";
}

type Press = {
  chain?: Action;
  mouseDown?: boolean;
  dismissedMenu?: HTMLElement;
  start: Point;
  target: Element | null | undefined;
  label: string | null | undefined;
  scoped: boolean;
  pointerId: number | undefined;
  scrolled: boolean;
  blocked: boolean;
};

// 详情共用页面祖先接收下层点击，但只允许指定区域的操作开始保护。
export function useTagInputGuard(origin?: string) {
  return useTagInputGuardWithMenu(origin).guard;
}

export function useTagInputGuardWithMenu(
  origin?: string,
  // 外层可点击的行不一定是按钮。这里仅扩展接收范围，不能开始保护。
  receiver?: string,
) {
  function actionAt(target: EventTarget) {
    const action = control(target);
    if (action || !receiver || !(target instanceof Element)) return action;
    return target.closest(receiver);
  }
  const last = useRef<Action | null>(null);
  // 每种设备只保留产生兼容鼠标事件的主指针。鼠标和触控可同时按住。
  const held = useRef(new Map<string, Press>());
  const mouse = useRef<Press | null>(null);
  const scroll = useRef(new Map<Element, ReturnType<typeof watchContainer>>());
  const timer = useRef<number | undefined>(undefined);

  function stopScrolling() {
    clearTimeout(timer.current);
    for (const tracker of scroll.current.values()) tracker.stop();
    scroll.current.clear();
  }
  useEffect(() => stopScrolling, []);

  // Tab、输入和键盘激活只结束上一次连击。按住的指针可能尚未释放，
  // 或者刚刚释放，仍要用原按下核对浏览器接下来派发的鼠标事件。
  function clearHistory() {
    last.current = null;
    stopScrolling();
  }

  function inScope(target: EventTarget) {
    return !origin || (target instanceof Element && !!target.closest(origin));
  }

  function onKeyDownCapture(event: KeyboardEvent) {
    const { key, repeat, target, nativeEvent } = event;
    if (
      !inScope(target) ||
      nativeEvent.isComposing ||
      nativeEvent.keyCode === 229
    )
      return;
    // 保留文本输入的空格连打和组合键导航。长按回车会在新焦点上隐式提交表单。
    const select = target instanceof HTMLSelectElement;
    const modified =
      event.altKey || event.ctrlKey || event.metaKey || event.shiftKey;
    const activation =
      key === "Enter" ||
      key === "Escape" ||
      (key === " " && (select || control(target)));
    if ((repeat && activation) || (key === "Enter" && modified && !select)) {
      event.preventDefault();
      event.stopPropagation();
    } else if (!repeat && (activation || key === "Tab")) {
      clearHistory();
    }
  }

  // 先完成的输入或选择可能改变筛选、批量目标或表单内容，即使提交按钮没换。
  // 只让尚未激活的标签操作失效，保留新输入和下一次独立按下。
  function invalidatePending(within?: Element) {
    function invalidate(pending: Press) {
      if (
        pending.scoped &&
        (!within || within.contains(pending.target ?? null))
      )
        pending.blocked = true;
    }
    for (const pending of held.current.values()) invalidate(pending);
    if (mouse.current) invalidate(mouse.current);
  }

  function onInputCapture(event: FormEvent) {
    const { target } = event;
    if (inScope(target)) invalidatePending();
    if (
      target instanceof HTMLSelectElement ||
      (target instanceof HTMLInputElement && !control(target))
    )
      clearHistory();
  }

  function watchScroll(event: WheelEvent | PointerEvent) {
    if (!last.current) return;
    // wheel 可早于真正滚动一帧以上，触控滑动则从 pointercancel 开始。
    // 只监听传播路径上的局部容器，不监听页面或窗口。
    for (const node of event.nativeEvent.composedPath()) {
      if (!(node instanceof Element)) continue;
      if (node === document.body || node === document.documentElement) break;
      const previous = scroll.current.get(node);
      if (previous) previous.update();
      else if (
        node.scrollHeight > node.clientHeight ||
        node.scrollWidth > node.clientWidth ||
        node === event.currentTarget
      )
        scroll.current.set(node, watchContainer(node, last.current));
      if (node instanceof HTMLDialogElement) break;
    }
    clearTimeout(timer.current);
    timer.current = window.setTimeout(stopScrolling, clickInterval);
  }

  function inspectPress(
    current: Press,
    action: ReturnType<typeof control>,
    event: MouseEvent,
  ) {
    // 只要按下或激活的一端涉及标签，就必须是原本可用的同一操作。
    // 触控的 pointerup 可能仍指向原控件，后续兼容鼠标事件却会重新命中。
    if (!current.scoped && !inScope(event.target)) return;
    const id = pointerId(event.nativeEvent);
    if (
      (id !== undefined && current.pointerId !== id) ||
      current.target !== action ||
      current.label !== pressLabel(action) ||
      action?.matches(":disabled, [aria-disabled=true]")
    )
      current.blocked = true;
  }

  function begin(event: Event, current: Press) {
    held.current.set(device(event), current);
    mouse.current = current;
  }

  function finish(event: Event) {
    const kind = device(event);
    const current = held.current.get(kind);
    if (!current || current.pointerId !== pointerId(event)) return;
    held.current.delete(kind);
    return current;
  }

  function release(event: MouseEvent) {
    if (event.button !== 0) return;
    const pointer = event.type === "pointerup";
    const current = pointer ? finish(event.nativeEvent) : mouse.current;
    if (!current) return;
    mouse.current = current;
    inspectPress(current, actionAt(event.target), event);
    // 被拦的第二击也可能因重排没有 click。按住时的 Tab 不能放行第三击。
    if (pointer && current.chain) {
      current.chain.up = point(event);
      last.current = current.chain;
    }
    // 外点按下时已经关了菜单。重排后可能只有松开，没有 click。
    // 以已关闭的菜单作来源，仅记录实际位置，不复用下层控件或整块菜单。
    if (current.dismissedMenu && pointer) {
      last.current = {
        target: current.dismissedMenu,
        label: null,
        bounds: null,
        down: current.start,
        up: point(event),
      };
    }
  }

  function capture(event: MouseEvent) {
    if (event.button !== 0) return;
    const click = event.type === "click";
    const action = actionAt(event.target);
    if (click && !event.detail) {
      // 键盘和辅助激活独立完成，无须消费当前指针。
      if (inScope(event.target)) invalidatePending();
      return clearHistory();
    }
    const pointer = event.type === "pointerdown";
    if (
      pointer &&
      "isPrimary" in event.nativeEvent &&
      !event.nativeEvent.isPrimary &&
      held.current.has(device(event.nativeEvent))
    )
      return;
    let current = mouse.current;
    if (pointer || !current || (!click && current.mouseDown)) {
      const start = point(event);
      current = {
        start,
        target: action,
        label: pressLabel(action),
        scoped: inScope(event.target),
        pointerId: pointerId(event.nativeEvent),
        scrolled:
          !!action &&
          Array.from(scroll.current.values()).some((tracker) =>
            tracker.movedTo(action, start),
          ),
        blocked: click && !!action && inScope(event.target),
      };
      if (pointer) begin(event.nativeEvent, current);
      else mouse.current = current;
    }
    if (event.type === "mousedown") current.mouseDown = true;

    inspectPress(current, action, event);
    if (click) mouse.current = null;
    const { start } = current;
    const end = point(event);
    const previous = last.current;
    const chained =
      previous &&
      !current.scrolled &&
      continuation(previous, start, end, event.detail, action);
    if (chained && (!action || !sameControl(previous, action))) {
      current.blocked = true;
      current.chain = previous;
    }
    // 浮层拖到空白区也要拦截兼容的 mousedown，否则输入框会失焦。
    if (!action && !(receiver && current.blocked)) {
      // 连击落空不激活任何目标，也不能放行接下来的一击。保留正常选字。
      if (click && !chained && !current.blocked) clearHistory();
      return;
    }
    if (current.blocked) {
      // 保留浏览器的兼容鼠标事件与触摸滚动，在 mousedown 防失焦，在 click 防激活。
      if (event.type !== "pointerdown") event.preventDefault();
      event.stopPropagation();
      // 连击仍保护第三击。失效的独立手势则结束上次动作，否则浏览器
      // 会把恢复后重新按下的有效触控也计为多击。
      if (click) {
        if (chained) previous.up = end;
        else clearHistory();
      }
      return;
    }
    if (click) {
      // 点击 label 文字时，浏览器还会向对应选框转发一次带原计数的
      // click。由选框消费这次按下，转发仍需核对同一个控件。
      if (
        action instanceof HTMLInputElement &&
        action !== event.target &&
        current.scoped
      ) {
        mouse.current = current;
        return;
      }
      clearHistory();
      if (action && inScope(action)) {
        invalidatePending();
        // 在当前处理函数换层、重排行列前保存原受击区。背景不是一个覆盖全窗的按钮。
        last.current = {
          bounds: boundsOf(action),
          target: action,
          label: action.getAttribute("aria-label"),
          down: start,
          up: end,
        };
      }
    }
  }

  // document 先消费了菜单外点，局部祖先只能从释放开始接收事件。
  const onOutsidePress: MenuOutsidePress = (menu, down) => {
    clearHistory();
    begin(down, {
      dismissedMenu: menu,
      start: point(down),
      target: menu,
      label: null,
      scoped: true,
      pointerId: pointerId(down),
      scrolled: false,
      blocked: true,
    });
  };

  const guard = {
    onKeyDownCapture,
    onInputCapture,
    onPointerDownCapture: capture,
    onPointerCancelCapture(event: PointerEvent) {
      const current = finish(event.nativeEvent);
      if (mouse.current === current) mouse.current = null;
      watchScroll(event);
    },
    onPointerUpCapture: release,
    onMouseUpCapture: release,
    onMouseDownCapture: capture,
    onClickCapture: capture,
    onWheelCapture: watchScroll,
    // 侧键或 Esc 通过原生 cancel 退出，是独立操作。此后可以在原位置立即重试。
    onCancelCapture: clearHistory,
  };
  // 弹层在 document 捕获时比局部祖先更早看到 click。拖出后即使
  // click 落在共同祖先，也只消费编辑器开始的这一击，不当作新外点。
  const consumeOutsideClick = useCallback((event: globalThis.MouseEvent) => {
    const pending = mouse.current;
    if (!event.detail || !pending?.scoped || event.button !== 0) return false;
    const id = pointerId(event);
    if (id !== undefined && id !== pending.pointerId) return false;
    mouse.current = null;
    return true;
  }, []);
  return { guard, onOutsidePress, invalidatePending, consumeOutsideClick };
}
