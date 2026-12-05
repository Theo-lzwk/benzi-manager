import type { HistoryEntry } from "../../ipc";

const weekdays = ["日", "一", "二", "三", "四", "五", "六"];
function clock(timestamp: number) {
  const local = new Date(timestamp);
  return [local.getHours(), local.getMinutes()]
    .map((part) => String(part).padStart(2, "0"))
    .join(":");
}

export function historyGroups(entries: HistoryEntry[], now = new Date()) {
  const today = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate(),
  ).getTime();
  const yesterday = new Date(
    now.getFullYear(),
    now.getMonth(),
    now.getDate() - 1,
  ).getTime();
  const groups = new Map<
    number,
    { date: number; label: string; entries: HistoryEntry[] }
  >();
  for (const entry of entries) {
    const local = new Date(entry.endedAt);
    const year = local.getFullYear();
    const date = new Date(year, local.getMonth(), local.getDate()).getTime();
    let group = groups.get(date);
    if (!group) {
      const day = `${local.getMonth() + 1} 月 ${local.getDate()} 日（周${weekdays[local.getDay()]}）`;
      const label =
        date === today
          ? "今天"
          : date === yesterday
            ? "昨天"
            : year === now.getFullYear()
              ? day
              : `${year} 年 ${day}`;
      group = { date, label, entries: [] };
      groups.set(date, group);
    }
    group.entries.push(entry);
  }
  return [...groups.values()];
}

export function readingTime(entry: HistoryEntry) {
  return `${clock(entry.startedAt)}–${clock(entry.endedAt)}`;
}

export function readingDuration(entry: HistoryEntry) {
  const minutes = Math.floor((entry.endedAt - entry.startedAt) / 60_000);
  if (minutes < 1) return "不到 1 分钟";
  if (minutes < 60) return `${minutes} 分钟`;
  const hours = `${Math.floor(minutes / 60)} 小时`;
  return minutes % 60 ? `${hours} ${minutes % 60} 分钟` : hours;
}
