import { startBackups } from "./app/backupPreferences";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import type { PreviewCover } from "./components/Cover";

const scrollTimers = new WeakMap<Element, number>();
document.addEventListener(
  "scroll",
  ({ target }) => {
    if (!(target instanceof Element) || target.closest(".viewer")) return;
    target.setAttribute("data-scrolling", "");
    window.clearTimeout(scrollTimers.get(target));
    scrollTimers.set(
      target,
      window.setTimeout(() => {
        target.removeAttribute("data-scrolling");
        scrollTimers.delete(target);
      }, 1000),
    );
  },
  true,
);

function render(preview?: PreviewCover, warning?: string | null) {
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      {warning && <p role="alert">{warning}</p>}
      <App preview={preview} />
    </StrictMode>,
  );
}

const count = import.meta.env.DEV
  ? new URLSearchParams(location.search).get("mock")
  : null;
if (count !== null && /^\d+$/u.test(count)) {
  void import("./mocks/libraryMock").then(
    ({ installLibraryMock, previewCover }) => {
      installLibraryMock(Math.min(100_000, Number(count)));
      render(previewCover);
    },
  );
} else {
  void startBackups().then(
    (warning) => render(undefined, warning),
    () => render(undefined, "无法同步备份偏好，请检查数据目录和浏览器存储。"),
  );
}
