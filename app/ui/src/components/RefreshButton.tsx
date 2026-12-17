import { useState } from "react";
import { Icon } from "./Icon";

/** 每次点击都重新挂载图标，保留按钮本身的键盘焦点。 */
export function RefreshButton({ onClick }: { onClick: () => void }) {
  const [spin, setSpin] = useState(0);
  return (
    <button
      type="button"
      className="icon-action"
      aria-label="刷新"
      title="刷新"
      data-spinning={spin > 0}
      onClick={() => {
        if (!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches)
          setSpin((value) => value + 1);
        onClick();
      }}
      onAnimationEnd={() => setSpin(0)}
    >
      <Icon key={spin} name="refresh" />
    </button>
  );
}
