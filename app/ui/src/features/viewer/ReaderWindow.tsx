import { activeLayer, dismissLayer } from "../../components/activeLayer";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useEffectEvent, useMemo, useState } from "react";
import { departing } from "../../state/departure";
import { useFeedback } from "../../state/feedback";
import { useUiPref } from "../../state/uiPrefs";
import { Icon } from "../../components/Icon";
import { Hint } from "./Menus";

export function useReaderWindow(
  fullscreen: boolean,
  drawerOpen: boolean,
  back: () => void,
  turn: (offset: -1 | 1) => void,
) {
  const { activeModal } = useFeedback();
  const [side] = useUiPref("reader.sideButtons");
  const handle = useEffectEvent((button: number) => {
    const layer = activeLayer(activeModal?.());
    if (!(layer instanceof HTMLDialogElement)) return;
    // 关窗询问和退出确认都在阅读器之外。只能让当前弹窗处理后退，
    // 阅读器根窗口则保留翻页、阅读方向、全屏和进度保护。
    if (!layer.classList.contains("viewer")) {
      if (button === 3) dismissLayer(layer);
      return;
    }
    if (departing() || drawerOpen) return;
    if (layer.querySelector('[data-library-trigger][aria-expanded="true"]')) {
      // 复用库菜单的 Escape 处理，关闭后焦点回到切库按钮。
      if (button === 3) dismissLayer(layer);
      return;
    }
    if (side === "page") turn(button === 3 ? -1 : 1);
    else if (button === 3) back();
  });
  useEffect(() => {
    let pressed: number | undefined;
    function intercept(event: MouseEvent) {
      if (event.button !== 3 && event.button !== 4) return;
      event.stopPropagation();
      // 侧键不触发浮层的外点关闭，保留随后负责分发的 mousedown。
      if (event.type === "pointerdown") return;
      event.preventDefault();
      if (event.type === "mousedown") {
        pressed = event.button;
        handle(event.button);
      } else if (event.type === "auxclick") pressed = undefined;
    }
    const events = ["pointerdown", "mousedown", "mouseup", "auxclick"] as const;
    for (const type of events) window.addEventListener(type, intercept, true);
    return () => {
      for (const type of events)
        window.removeEventListener(type, intercept, true);
      // 后退按下就可能卸载阅读器，仍要拦住同一次操作的松开和辅助点击。
      if (pressed === undefined) return;
      const remaining = new AbortController();
      const timer = setTimeout(() => remaining.abort(), 2000);
      function finish(event: MouseEvent) {
        if (event.button !== pressed) return;
        event.preventDefault();
        if (event.type === "auxclick") {
          clearTimeout(timer);
          remaining.abort();
        }
      }
      for (const type of ["mouseup", "auxclick"] as const)
        window.addEventListener(type, finish, {
          capture: true,
          signal: remaining.signal,
        });
    };
  }, []);
  // 无系统标题栏，窗口化阅读器覆盖主顶栏后必须自行提供窗口控制。
  return !fullscreen;
}

export function WindowButtons() {
  const { report } = useFeedback();
  const [maximized, setMaximized] = useState(false);
  const current = useMemo(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    try {
      return getCurrentWindow();
    } catch {
      // 仅模拟 IPC 时可能没有当前窗口元数据。
      return;
    }
  }, []);
  useEffect(() => {
    if (!current) return;
    let revision = 0;
    let active = true;
    const refresh = async () => {
      if (!active) return;
      const request = ++revision;
      try {
        const value = await current.isMaximized();
        if (active && request === revision) setMaximized(value);
      } catch (error) {
        if (active && request === revision) report(error);
      }
    };
    const listener = current.onResized(refresh).catch((error: unknown) => {
      if (active) report(error);
    });
    void listener.then(refresh);
    return () => {
      active = false;
      void listener.then((unlisten) => unlisten?.()).catch(console.debug);
    };
  }, [current, report]);
  if (!current) return null;
  const label = maximized ? "还原" : "最大化";
  return (
    <>
      <button
        type="button"
        aria-label="最小化"
        onClick={() => void current.minimize().catch(report)}
      >
        <Icon name="minimize" />
        <Hint text="最小化" />
      </button>
      <button
        type="button"
        aria-label={label}
        onClick={() => void current.toggleMaximize().catch(report)}
      >
        <Icon name={maximized ? "restore" : "maximize"} />
        <Hint text={label} />
      </button>
    </>
  );
}
