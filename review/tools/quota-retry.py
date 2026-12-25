"""只在本轮明确因额度耗尽而结束时，计算一次续跑时间。"""
import json
import re
import sys
from collections import deque
from datetime import datetime, timedelta
from pathlib import Path


def reset_at(message, ended):
    found = re.search(
        r"try again at (?:(\w{3,9}) (\d{1,2})(?:st|nd|rd|th)?,? (\d{4}) )?"
        r"(\d{1,2}:\d{2} [AP]M)", message, re.I
    )
    if not found:
        return None
    month, day, year, clock = found.groups()
    if month:
        return datetime.strptime(f"{year} {month[:3]} {day} {clock}", "%Y %b %d %I:%M %p")
    target = datetime.combine(ended.date(), datetime.strptime(clock, "%I:%M %p").time())
    # 以出错时刻为准，避免电脑休眠后把已经过去的恢复点推迟一天。
    if target < ended.replace(second=0, microsecond=0):
        target += timedelta(days=1)
    return target


def schedule(log):
    with (log / "events.jsonl").open(encoding="utf-8") as stream:
        last = next(iter(deque((line for line in stream if line.strip()), 1)), "")
    if not last:
        return 1
    event = json.loads(last)
    if event.get("type") not in ("turn.failed", "error"):
        return 1
    message = (event.get("error") or {}).get("message") or event.get("message", "")
    if "usage limit" not in message.lower():
        return 1
    meta = (log / "meta.txt").read_text(encoding="utf-8")
    end = re.search(r"^end=(\S+)", meta, re.M)
    if not end:
        return 75
    ended = datetime.fromisoformat(end[1]).astimezone().replace(tzinfo=None)
    reset = reset_at(message, ended)
    if reset is None:
        return 75
    print(int(reset.timestamp()) + 180)
    return 0


if __name__ == "__main__":
    sys.exit(schedule(Path(sys.argv[1])))
