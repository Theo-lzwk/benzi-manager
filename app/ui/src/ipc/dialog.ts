import { call } from "./runtime";
export function pickFolder(): Promise<string | null> {
  return call("plugin:dialog|open", {
    options: { directory: true, multiple: false },
  });
}
