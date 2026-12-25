"""运行退出时核实本轮产物。70 环境中断，65 证据缺失，66 审查需处理。"""
import json
from pathlib import Path
import re
import subprocess
import sys


def failure_code(log, code):
    """早期环境错误可能已恢复，不能掩盖最终额度错误或触发重复派单。"""
    from collections import deque
    with (log / "events.jsonl").open(encoding="utf8") as events:
        last = next(iter(deque((line for line in events if line.strip()), 1)), "")
    try:
        event = json.loads(last) if last else {}
    except ValueError:
        event = {}
    error = event.get("error") or {}
    message = error.get("message") if isinstance(error, dict) else str(error)
    message = (message or event.get("message") or "").lower()
    if "usage limit" in message:
        return code
    fault = "provisioning service is unavailable"
    if fault in message:
        return 70
    if not event or event.get("type") == "turn.failed":
        stderr = log / "stderr.log"
        if stderr.exists() and fault in stderr.read_text(encoding="utf8", errors="replace").lower():
            return 70
    return code


def classify(log, root):
    header = (log / "meta.txt").read_text(encoding="utf8").splitlines()[0]
    fields = dict(s.split("=", 1) for s in header.split() if "=" in s)
    review = fields["kind"] == "review"
    label = "自审" if review else "交付"
    name = f"{fields['task']}-r{fields['round']}-{label}.md"
    path = Path("review/reviews") / name
    commands = []
    unavailable = False
    with (log / "events.jsonl").open(encoding="utf8") as events:
        for line in events:
            if not line.strip():
                continue
            event = json.loads(line)
            item = event.get("item") or {}
            if event["type"] != "item.completed" or item.get("type") != "command_execution":
                continue
            if item.get("exit_code") == 0:
                commands.append(item.get("command", ""))
            if "provisioning service is unavailable" in item.get("aggregated_output", ""):
                unavailable = True
    if unavailable and not commands:
        return 70
    if not (root / path).is_file() or not (log / "commit-msg.txt").is_file():
        return 65
    report = (root / path).read_text(encoding="utf8")
    if not commands or not re.search(r"质量关卡|质量检查|验证结果|检查结果", report):
        return 65
    if review:
        verdict = next((s for s in report.splitlines() if "结论" in s), "")
        if not verdict or not re.search(r"git\b[^\n]*\bdiff\b", "\n".join(commands)):
            return 65
        if re.search("不通过|有条件|未通过|暂缓|阻塞|待修复", verdict) or "通过" not in verdict:
            return 66
    return 0


if __name__ == "__main__":
    if sys.argv[1] == "--failure":
        sys.exit(failure_code(Path(sys.argv[2]), int(sys.argv[3])))
    folder, work = map(Path, sys.argv[1:])
    try:
        result = classify(folder, work)
        if result == 0:
            dirty = subprocess.check_output(["git", "status", "--porcelain"], cwd=work)
            if dirty:
                result = 65
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError, IndexError) as exc:
        print(f"无法核对交付证据 {exc}", file=sys.stderr)
        result = 65
    if result:
        print(f"本轮未通过自动检查，状态码 {result}", file=sys.stderr)
    sys.exit(result)
