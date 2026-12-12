import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useEffectEvent, useState } from "react";
import { commands } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useUiPref } from "../../state/uiPrefs";
import { Icon } from "../../components/Icon";
import { Hint } from "./Menus";

export function useReaderWindow(
  fullscreen: boolean,
  back: () => void,
  turn: (offset: -1 | 1) => void,
) {
  const [hidden] = useUiPref("reader.hideTitleBar");
  const [side] = useUiPref("reader.sideButtons");
  const { report } = useFeedback();
  useEffect(() => {
    if (hidden !== "true") return;
    void commands.appWindowDecorations({ decorated: false }).catch(report);
    return () => {
      void commands.appWindowDecorations({ decorated: true }).catch(report);
    };
  }, [hidden, report]);
  const handle = useEffectEvent((button: number) => {
    if (side === "page") turn(button === 3 ? -1 : 1);
    else if (button === 3) back();
  });
  useEffect(() => {
    let pressed: number | undefined;
    function intercept(event: MouseEvent) {
      if (event.button !== 3 && event.button !== 4) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.type === "mousedown") {
        pressed = event.button;
        handle(event.button);
      } else if (event.type === "auxclick") pressed = undefined;
    }
    const events = ["mousedown", "mouseup", "auxclick"] as const;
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
  return hidden === "true" && !fullscreen;
}

export function WindowButtons() {
  const { report } = useFeedback();
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    let active = true;
    const refresh = () => {
      void getCurrentWindow()
        .isMaximized()
        .then((value) => {
          if (active) setMaximized(value);
        }, report);
    };
    refresh();
    window.addEventListener("resize", refresh);
    return () => {
      active = false;
      window.removeEventListener("resize", refresh);
    };
  }, [report]);
  const label = maximized ? "还原" : "最大化";
  return (
    <>
      <button
        type="button"
        aria-label="最小化"
        onClick={() => void getCurrentWindow().minimize().catch(report)}
      >
        <Icon name="minimize" />
        <Hint text="最小化" />
      </button>
      <button
        type="button"
        aria-label={label}
        onClick={() => void getCurrentWindow().toggleMaximize().catch(report)}
      >
        <Icon name={maximized ? "restore" : "maximize"} />
        <Hint text={label} />
      </button>
    </>
  );
}
