import { AppFrame } from "./app/AppFrame";
import type { PreviewCover } from "./components/Cover";
import type { EditionId } from "./ipc";
import "./theme/tokens.css";
import "./App.css";

export function App(props: {
  preview?: PreviewCover;
  openViewer?: (editionId: EditionId) => void;
}) {
  return <AppFrame {...props} />;
}
