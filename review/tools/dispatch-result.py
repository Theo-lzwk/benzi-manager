"""核实提交正文，兼容历史报告。70 环境中断，65 证据缺失，66 审查阻断。"""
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


def review_result(text):
    """只解析结论行，观察项中的「不通过」等描述不影响判定。"""
    verdicts = re.findall(
        r"(?m)^[ \t#>*-]*(?:审查|复审|自审|最终)?结论[ \t*：:]+([^\n]+)", text
    )
    if not verdicts:
        return None
    for line in verdicts:
        verdict = line.strip(" *【】。").removeprefix("[观察]").lstrip(" ：:，")
        if re.match(r"(?:建议)?(?:不通过|未通过|阻塞|阻断)", verdict):
            return 66
        if not re.match(r"(?:建议)?(?:有条件)?通过", verdict):
            return 65
    return 0


def delivery_body(message):
    """允许简短的自然语言说明，不按行数或模板卡交付。"""
    body = message.splitlines()[1:]
    changes = checks = False
    for line in body:
        line = line.strip(" -*\t")
        if not line or re.match(r"^(?:Task|风险|观察|结论|Model)[:：]", line):
            continue
        check = re.match(r"^(?:质量关卡|质量检查|检查|验证|测试|自测)(?:结果)?[：:\s]+(.+)", line)
        if check:
            checks |= bool(re.search(r"通过|成功|失败|未测|跳过|退出|\b(?:ok|pass(?:ed)?|fail(?:ed)?|0)\b", check[1], re.I))
        elif not line.startswith("[观察]"):
            changes |= bool(re.sub(r"^(?:变更|改动|修改|说明)(?:说明|内容)?[：:]?", "", line).strip())
    return changes and checks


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
    msg = log / "commit-msg.txt"
    if not msg.is_file():
        return 65
    message = msg.read_text(encoding="utf-8-sig").strip()
    if not message:
        return 65
    report = (root / path).read_text(encoding="utf8") if (root / path).is_file() else ""
    if review:
        result = review_result(message)
        if result is None:
            result = review_result(report)
        if result != 0:
            return 65 if result is None else result
        if not re.search(r"\bgit(?:\.exe)?\b[^\n]*\bdiff\b", "\n".join(commands)):
            return 65
        return 0
    if delivery_body(message):
        return 0
    return 0 if commands and re.search(r"质量关卡|质量检查|验证结果|检查结果", report) else 65


if __name__ == "__main__":
    if sys.argv[1] == "--failure":
        sys.exit(failure_code(Path(sys.argv[2]), int(sys.argv[3])))
    pre_commit = sys.argv[1] == "--pre-commit"
    folder, work = map(Path, sys.argv[2:] if pre_commit else sys.argv[1:])
    try:
        result = classify(folder, work)
        if result == 0 and not pre_commit:
            dirty = subprocess.check_output(["git", "status", "--porcelain"], cwd=work)
            if dirty:
                result = 65
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError, IndexError) as exc:
        print(f"无法核对交付证据 {exc}", file=sys.stderr)
        result = 65
    if result:
        print(f"本轮未通过自动检查，状态码 {result}", file=sys.stderr)
    sys.exit(result)
