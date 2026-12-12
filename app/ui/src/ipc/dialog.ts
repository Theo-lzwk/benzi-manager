import { call } from "./runtime";
export function pickFolder(): Promise<string | null> {
  return call("plugin:dialog|open", {
    options: { directory: true, multiple: false },
  });
}
export function pickBackup(): Promise<string | null> {
  return call("plugin:dialog|open", {
    options: {
      directory: false,
      multiple: false,
      filters: [{ name: "本子管理器备份", extensions: ["bzbak"] }],
    },
  });
}
