import type { DesktopBootstrap } from "../ipc/bindings";

export const sampleLibrary = {
  libraryUid: "a".repeat(32),
  dataGeneration: "1",
  selectionEpoch: "1",
};

export const sampleDesktop: DesktopBootstrap = {
  version: __APP_VERSION__,
  context: sampleLibrary,
  legacy: true,
  theme: null,
  fault: null,
  updateUnavailable: null,
};

export const samplePrefix =
  "benzi.ui.library." + sampleLibrary.libraryUid + ".";
export const sampleQuery =
  "&libraryUid=" +
  sampleLibrary.libraryUid +
  "&dataGeneration=1&selectionEpoch=1";
