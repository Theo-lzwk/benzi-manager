import { useEffect, useState } from "react";
import { Icon } from "./Icon";

const reducedMotionQuery = "(prefers-reduced-motion: reduce)";

/** 每次点击都重新挂载图标，保留按钮本身的键盘焦点。 */
export function RefreshButton({ onClick }: { onClick: () => void }) {
  const [spin, setSpin] = useState(0);
  useEffect(() => {
    const preference = window.matchMedia?.(reducedMotionQuery);
    function stopWhenReduced(event: MediaQueryListEvent) {
      if (event.matches) setSpin(0);
    }
    preference?.addEventListener("change", stopWhenReduced);
    return () => preference?.removeEventListener("change", stopWhenReduced);
  }, []);

  return (
    <button
      type="button"
      className="icon-action"
      aria-label="刷新"
      title="刷新"
      data-spinning={spin > 0}
      onClick={() => {
        if (!window.matchMedia?.(reducedMotionQuery).matches)
          setSpin((value) => value + 1);
        onClick();
      }}
      onAnimationEnd={() => setSpin(0)}
    >
      <Icon key={spin} name="refresh" />
    </button>
  );
}
