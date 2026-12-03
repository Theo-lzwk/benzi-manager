import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import type { PreviewCover } from "./components/Cover";

function render(preview?: PreviewCover) {
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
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
  render();
}
