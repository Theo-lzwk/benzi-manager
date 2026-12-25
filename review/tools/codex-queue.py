"""本地派单队列。按独立工作树入队，进程结束即让出槽位，不轮询模型。

例：python review/tools/codex-queue.py --base <提交> T-P3-024:rust T-P3-025:all:2
仅复审使用 T-P3-024:rust:1:review。必须先准备好 task 分支及工作树。
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time


ROOT = Path(__file__).resolve().parents[2]


def head(work, *args):
    return subprocess.check_output(["git", "-C", work, *args], text=True).strip()


def run_one(job, base, bash, folder):
    task, scope, number, kind = (job + "::").split(":")[:4]
    number, kind = number or "1", kind or "impl"
    work = ROOT.parent / "benzi-worktrees" / task
    state = folder / f"{task}-r{number}-{kind}-state.json"
    branch = f"task/{task}"
    if head(work, "branch", "--show-current") != branch:
        raise ValueError(f"{task} 分支不匹配")
    before = head(work, "rev-parse", "HEAD")
    if head(work, "merge-base", before, base) != base:
        raise ValueError(f"{task} 起点不匹配")
    if state.exists():
        previous = json.loads(state.read_text(encoding="utf8"))
        if previous["base"] == base and previous["head"] == before and previous["status"] == "done":
            return 0
    checkpoint = state.with_suffix(".quota")
    if checkpoint.exists():
        saved, name = checkpoint.read_text(encoding="utf8").splitlines()
        if saved != before or not re.fullmatch(re.escape(f"{task}-r{number}-") + r"[\w-]+", name):
            raise ValueError(f"{task} 恢复点不匹配")
        log = folder / name
        metadata = (log / "meta.txt").read_text(encoding="utf8").splitlines()[0].split()
        if f"base={base}" not in metadata or f"scope={scope}" not in metadata:
            raise ValueError(f"{task} 恢复范围已改变")
        command = [bash, "review/tools/codex-auto-retry.sh", "--from-log", log.as_posix()]
    else:
        if head(work, "status", "--porcelain"):
            raise ValueError(f"{task} 有保留改动，使用原日志 --from-log 续派")
        reports = work / "review/reviews"
        if (reports / f"{task}-r{number}-自审.md").exists():
            raise ValueError(f"{task} 已有自审记录，核实原轮次后再派")
        if (reports / f"{task}-r{number}-交付.md").exists():
            kind = "review"
        if kind == "review" and not (reports / f"{task}-r{number}-交付.md").exists():
            raise ValueError(f"{task} 缺交付说明")
        command = [bash, "review/tools/codex-auto-retry.sh", "-t", task, "-S", scope,
                   "-w", work.as_posix(), "-r", number, "-k", kind]
        if kind == "impl":
            command += ["-m", "gpt-6.3-astra", "-e", "medium" if int(number) <= 2 else "high",
                        "-s", "gpt-6.2-sol/high"]
        else:
            command += ["-m", "gpt-6.2-sol", "-e", "high"]

    def record(status, code=None):
        data = dict(task=task, base=base, head=head(work, "rev-parse", "HEAD"), scope=scope,
                    kind=kind, round=number, status=status, code=code, time=time.time())
        tmp = state.with_suffix(".tmp")
        tmp.write_text(json.dumps(data, ensure_ascii=False), encoding="utf8")
        tmp.replace(state)
        print(task, status, flush=True)

    record("running")
    result = subprocess.run(command, cwd=ROOT, env={**os.environ, "BENZI_TASK_BASE": base,
                            "BENZI_QUOTA_CHECKPOINT": str(checkpoint)})
    code = result.returncode
    record({0: "done", 65: "missing-evidence", 66: "needs-review", 70: "environment",
            75: "quota-unknown"}.get(code, "failed"), code)
    return code


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", required=True)
    parser.add_argument("jobs", nargs="+")
    args = parser.parse_args()
    for spec in args.jobs:
        if not re.fullmatch(r"T-P\d+-[\w-]+:(ui|rust|all)(:[1-9]\d*(:review|:impl)?)?", spec):
            parser.error(f"无效任务 {spec}")
    if len({job.split(":")[0] for job in args.jobs}) != len(args.jobs):
        parser.error("同一任务只能占一个槽位")
    base = head(ROOT, "rev-parse", "--verify", "--end-of-options", args.base + "^{commit}")
    git = Path(shutil.which("git") or "").resolve()
    bash = git.parent.parent / "bin/bash.exe" if os.name == "nt" else "bash"
    folder = Path(os.environ["BENZI_DATA_DIR"]) / "codex-runs"
    folder.mkdir(exist_ok=True)
    # 只传已验证的完整任务列表与固定基线，供额度中断时注册一次性恢复任务。
    os.environ["BENZI_QUEUE_ARGS"] = subprocess.list2cmdline(
        [str(Path(__file__).resolve()), "--base", base, *args.jobs]
    )
    os.environ["BENZI_QUEUE_PYTHON"] = sys.executable
    with (folder / "queue.lock").open("a+b") as lock:
        if os.name == "nt":
            import msvcrt
            lock.seek(0)
            try:
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
            except OSError:
                print("已有队列持锁，跳过重复派发。", file=sys.stderr)
                return 1
        else:
            import fcntl
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        with ThreadPoolExecutor(max_workers=2) as pool:
            futures = [pool.submit(run_one, job, base, bash, folder) for job in args.jobs]
            results = [future.result() for future in futures]
    return next((code for code in results if code), 0)


if __name__ == "__main__":
    sys.exit(main())
