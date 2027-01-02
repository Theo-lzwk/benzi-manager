import { StrictMode, useLayoutEffect, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import type { PreviewCover } from "./components/Cover";
import { startThumbCache } from "./components/thumbCache";
import { documentClosed } from "./ipc/desktop";
import { initializeDesktop } from "./state/desktopStartup";

const root = createRoot(document.getElementById("root")!);

// 等当前文档挂好页面并应用主题后再移除过渡底色，故障和选择页走同一入口。
function DesktopContent({ children }: { children: ReactNode }) {
  useLayoutEffect(() => {
    const html = document.documentElement;
    html.style.removeProperty("background-color");
    delete html.dataset.opening;
  }, []);
  return children;
}

async function launch() {
  let preview: PreviewCover | undefined;
  const count = import.meta.env.DEV
    ? new URLSearchParams(location.search).get("mock")
    : null;
  if (count !== null && /^\d+$/u.test(count)) {
    const mock = await import("./mocks/libraryMock");
    mock.installLibraryMock(Math.min(100_000, Number(count)));
    preview = mock.previewCover;
  }

  const startup = await initializeDesktop();
  if (startup.info) await startThumbCache();
  documentClosed.addEventListener("abort", () => root.unmount());
  root.render(
    <StrictMode>
      <DesktopContent>
        <App preview={preview} startup={startup} />
      </DesktopContent>
    </StrictMode>,
  );
}

void launch().catch(() => {
  // 连窗口身份也无法核验时，不得猜测空选择或发出任何业务命令。
  root.render(
    <DesktopContent>
      <section className="empty-state startup-blocked" role="alert">
        <h2>无法连接本子管理器</h2>
        <button type="button" onClick={() => window.location.reload()}>
          重试
        </button>
      </section>
    </DesktopContent>,
  );
});
