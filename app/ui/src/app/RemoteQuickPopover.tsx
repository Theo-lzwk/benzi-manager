import { useEffect, useRef, useState } from "react";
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
  useEffect(() => {
    if (!open) return;
    window.dispatchEvent(new CustomEvent("remote-quick", { detail: true }));
    panel.current?.focus();
    function outside(e: PointerEvent) {
      if (
        e.target instanceof Node &&
        !panel.current?.contains(e.target) &&
        !trigger.current?.contains(e.target)
      )
        setOpen(false);
    }
    function escape(e: KeyboardEvent) {
      if (e.key === "Escape") {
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
            {resource.value ? (
              <RemotePanel
                quick
                status={resource.value}
                update={resource.publish}
              />
            ) : resource.error ? (
              <button onClick={resource.reload}>重新读取跨端设置</button>
            ) : (
              <span>正在读取…</span>
            )}
            <button
              className="remote-link"
              onClick={() => {
                setOpen(false);
                openSettings();
              }}
            >
              打开完整设置
            </button>
          </div>,
          document.body,
        )}
    </>
  );
}
