import type { EditionFormat, EditionStatus, HistoryUnavailable } from "../ipc";

export function displayPath(path: string) {
  if (/^\\\\\?\\UNC\\/i.test(path)) return "\\\\" + path.slice(8);
  if (/^\\\\\?\\[a-z]:\\/i.test(path)) return path.slice(4);
  return path;
}

export const formatLabels: Record<EditionFormat, string> = {
  folder: "文件夹",
  zip: "ZIP",
  cbz: "CBZ",
};
export const statusLabels: Record<EditionStatus, string> = {
  ok: "正常",
  missing: "失效",
  unreadable: "无法读取",
  offline: "离线",
};
export const unavailableLabels: Record<HistoryUnavailable, string> = {
  volume_offline: "磁盘未连接",
  root_missing: "找不到资料库根目录",
  missing: "文件已不在原位置",
};
const date = new Intl.DateTimeFormat("zh-CN", {
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});
export function displayDate(value: number | null) {
  return value === null || Number.isNaN(new Date(value).getTime())
    ? "—"
    : date.format(value);
}
export function displaySize(bytes: number) {
  if (bytes >= 1024 ** 3) return (bytes / 1024 ** 3).toFixed(1) + " GB";
  if (bytes >= 1024 ** 2) return (bytes / 1024 ** 2).toFixed(1) + " MB";
  if (bytes >= 1024) return (bytes / 1024).toFixed(1) + " KB";
  return bytes + " B";
}
