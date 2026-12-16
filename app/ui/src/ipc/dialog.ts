import { call } from "./runtime";
export function pickFolder(): Promise<string | null> {
  return call("plugin:dialog|open", {
    options: { directory: true, multiple: false },
  });
}
export function pickOfflinePack(): Promise<string | null> {
  return call("plugin:dialog|open", {
    options: {
      directory: false,
      multiple: false,
      filters: [
        {
          name: "离线作品数据包",
          extensions: [
            "json",
            "ndjson",
            "jsonl",
            "gz",
            "db",
            "sqlite",
            "sqlite3",
          ],
        },
      ],
    },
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
