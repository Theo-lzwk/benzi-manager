import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../components/Icon";
import { RemotePanel, useRemoteStatus } from "./RemoteSettingsGroup";

export function RemoteQuickPopover({
  openSettings,
}: {
  openSettings: () => void;
}) {
  const resource = useRemoteStatus();
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!open) return;
    window.dispatchEvent(new CustomEvent("remote-quick", { detail: true }));
    panel.current?.focus();
    // 原生对话框位于快捷窗上方，点击、遮罩和 Esc 都交给当前对话框处理。
    function outside(e: PointerEvent) {
      if (document.querySelector("dialog[open]")) return;
      if (
        e.target instanceof Node &&
        !panel.current?.contains(e.target) &&
        !trigger.current?.contains(e.target)
      )
        setOpen(false);
    }
    function escape(e: KeyboardEvent) {
      if (e.key === "Escape" && !document.querySelector("dialog[open]")) {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
        trigger.current?.focus();
      }
    }
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", escape, true);
    return () => {
      window.dispatchEvent(new CustomEvent("remote-quick", { detail: false }));
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", escape, true);
    };
  }, [open]);
  const settingsLink = (
    <button
      type="button"
      className="remote-link"
      onClick={() => {
        setOpen(false);
        openSettings();
      }}
    >
      <Icon name="settings" />
      打开完整设置
    </button>
  );
  return (
    <>
      <button
        type="button"
        ref={trigger}
        className="remote-trigger"
        data-state={
          resource.error || resource.value?.lastError
            ? "error"
            : resource.value?.running
              ? "running"
              : "off"
        }
        aria-label="跨端访问"
        title="跨端访问"
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={() => {
          if (!open && resource.error) resource.reload();
          setOpen(!open);
        }}
      >
        <Icon name="lan" />
      </button>
      {open &&
        createPortal(
          <div
            role="dialog"
            aria-label="跨端访问"
            tabIndex={-1}
            className="remote-quick"
            ref={panel}
          >
            <RemotePanel
              quick
              settingsLink={settingsLink}
              status={resource.value}
              generation={resource.generation}
              retry={resource.error ? resource.reload : undefined}
            />
            {!resource.value && settingsLink}
          </div>,
          document.body,
        )}
    </>
  );
}
