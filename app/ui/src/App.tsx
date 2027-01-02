import { AppFrame } from "./app/AppFrame";
import type { PreviewCover } from "./components/Cover";
import type { StartupResult } from "./state/desktopStartup";
import "./theme/tokens.css";
import "./App.css";

export function App(props: {
  preview?: PreviewCover;
  startup?: StartupResult;
}) {
  return <AppFrame {...props} />;
}
