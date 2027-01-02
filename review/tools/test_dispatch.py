"""调度离线回归。合成日志，不实际派单。"""
import json
import os
import shutil
import subprocess
from datetime import datetime
from pathlib import Path
import runpy
import sys
from threading import Event
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch


def tool(name):
    return runpy.run_path(str(Path(__file__).with_name(name + ".py")))


class DispatchTest(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.events = self.root / "events.jsonl"
        (self.root / "meta.txt").write_text(
            "task=T-P3-028 round=1 kind=review\nend=2026-12-23T19:54:38 exit=1\n"
        )

    def test_quota(self):
        schedule = tool("quota-retry")["schedule"]
        for message, expected in [
            ("usage limit try again at 11:57 PM", "2026-12-24 00:00"),
            ("usage limit try again at 1:01 AM", "2026-12-24 01:04"),
            ("usage limit try again at Dec 26th, 2026 1:32 AM", "2026-12-26 01:35"),
        ]:
            self.events.write_text(json.dumps({"type": "turn.failed", "error": {"message": message}}))
            with patch("builtins.print") as output:
                self.assertEqual(schedule(self.root), 0)
                output.assert_called_once_with(int(datetime.fromisoformat(expected).timestamp()))
        self.events.write_text('{"type":"error","message":"usage limit"}')
        self.assertEqual(schedule(self.root), 75)
        self.events.write_text('{"type":"turn.completed","message":"usage limit"}')
        self.assertEqual(schedule(self.root), 1)

    def test_quota_after_recovered_runtime_error(self):
        check = tool("dispatch-result")["failure_code"]
        fault = "app runtime provisioning service is unavailable"
        (self.root / "stderr.log").write_text(fault)
        for message, expected in [(fault, 70), ("usage limit try again at 10:45 PM", 1)]:
            self.events.write_text(json.dumps({"type": "turn.failed", "error": {"message": message}}))
            self.assertEqual(check(self.root, 1), expected)

    def test_review_evidence(self):
        check = tool("dispatch-result")["classify"]
        event = {"type": "item.completed", "item": {"type": "command_execution", "exit_code": -1,
                 "aggregated_output": "app runtime provisioning service is unavailable"}}
        self.events.write_text(json.dumps(event))
        self.assertEqual(check(self.root, self.root), 70)
        event["item"].update(exit_code=0, command="git diff HEAD", aggregated_output="")
        self.events.write_text(json.dumps(event))
        self.assertEqual(check(self.root, self.root), 65)
        report = self.root / "review/reviews/T-P3-028-r1-自审.md"
        report.parent.mkdir(parents=True)
        (self.root / "commit-msg.txt").write_text("review: test")
        for verdict, code in [("建议通过", 0), ("建议不通过", 66), ("有条件通过", 0)]:
            report.write_text("结论：" + verdict + "\n质量关卡", encoding="utf8")
            self.assertEqual(check(self.root, self.root), code)

    def test_commit_body_without_report(self):
        check = tool("dispatch-result")["classify"]
        (self.root / "meta.txt").write_text("task=T-P3-028 round=1 kind=impl\n")
        self.events.write_text("")
        message = self.root / "commit-msg.txt"
        subject = "fix: 调整筛选\n\nTask: T-P3-028-r1\n"
        change = "变更：保留筛选条件\n"
        result = "检查：pnpm test 通过\n"
        for body, code in [(change + result + "风险：无", 0), (result, 65), (change, 65),
                           (change + "检查：pnpm test", 65), ("变更：\n" + result, 65)]:
            with self.subTest(body=body):
                message.write_text(subject + body, encoding="utf8")
                self.assertEqual(check(self.root, self.root), code)

    def test_review_without_report(self):
        check = tool("dispatch-result")["classify"]
        self.events.write_text(json.dumps({"type": "item.completed", "item": {
            "type": "command_execution", "command": "git diff base..HEAD", "exit_code": 0}}))
        for verdict, code in [("通过", 0), ("[观察] 通过", 0), ("通过 [观察] 非阻塞", 0), ("不通过", 66),
                              ("阻塞", 66), ("未通过", 66), ("待确认", 65)]:
            with self.subTest(verdict=verdict):
                (self.root / "commit-msg.txt").write_text(
                    f"review: 复核\n\n结论：{verdict}\n[观察] 缩小预算后不通过", encoding="utf8")
                self.assertEqual(check(self.root, self.root), code)

    def test_queue_defaults_and_explicit_review(self):
        run = tool("codex-queue")["run_one"]
        def head(work, command, *rest):
            return {"branch": "task/T-P3-028", "status": ""}.get(command, "abc")

        with patch.dict(run.__globals__, head=head, ROOT=self.root), patch("subprocess.run") as child:
            child.return_value.returncode = 0
            for kind, model, effort in [("impl", "gpt-6.2-sol", "medium"), ("review", "gpt-6.3-astra", "high")]:
                self.assertEqual(run(f"T-P3-028:ui:1:{kind}", "abc", "bash", self.root), 0)
                args = child.call_args.args[0]
                self.assertNotIn("-s", args)
                self.assertEqual(args[-6:], ["-k", kind, "-m", model, "-e", effort])

    @unittest.skipUnless(os.name == "nt", "使用 Windows Git Bash 入口")
    def test_environment_recovery(self):
        (self.root / "meta.txt").unlink()
        git = Path(shutil.which("git")).resolve()
        bash = git.parent.parent / "bin/bash.exe"
        scripts = self.root / "review/tools"
        scripts.mkdir(parents=True)
        shutil.copy(Path(__file__).with_name("codex-auto-retry.sh"), scripts)
        subprocess.run([git, "init", "-q", "-b", "task/T-P3-028"], cwd=self.root, check=True)
        subprocess.run([git, "-c", "user.name=Test", "-c", "user.email=test@localhost",
                        "commit", "-qm", "initial", "--allow-empty"], cwd=self.root, check=True)
        (self.root / ".git/info/exclude").write_text("/review/\n/log folder/\n")
        (scripts / "codex-dispatch.sh").write_text("""
if [[ -n "${CODEX_BIN:-}" ]]; then
  echo "$@" > resumed
  exit 0
fi
mkdir "log folder"
echo "task=T-P3-028 round=2 kind=review model=gpt-6.3-astra effort=high scope=ui" > "log folder/meta.txt"
echo "workdir=$PWD" >> "log folder/meta.txt"
echo "result=70" >> "log folder/meta.txt"
touch "log folder/events.jsonl"
echo "日志: $PWD/log folder"
exit 70
""", encoding="utf8")
        subprocess.run([bash, "review/tools/codex-auto-retry.sh", "-S", "all"],
                       env={**os.environ, "BENZI_RECOVERY_CLI": bash.as_posix(), "CODEX_BIN": ""},
                       cwd=self.root, timeout=20, check=True)
        resumed = (self.root / "resumed").read_text()
        self.assertIn("-k review -S ui", resumed)
        self.assertIn("-m gpt-6.3-astra -e high -r 2", resumed)

    def test_reopen_quota_checkpoint(self):
        run = tool("codex-queue")["run_one"]
        name = "T-P3-025-r2-review-20261224-133000"
        (self.root / name).mkdir()
        (self.root / name / "meta.txt").write_text(
            "task=T-P3-025 round=2 kind=review base=abc scope=all"
        )
        marker = self.root / "T-P3-025-r2-impl-state.quota"
        marker.write_text("abc\n" + name + "\n")

        def head(work, command, *rest):
            return "task/T-P3-025" if command == "branch" else "abc"

        with patch.dict(run.__globals__, head=head), patch("subprocess.run") as child:
            child.return_value.returncode = 0
            self.assertEqual(run("T-P3-025:all:2", "abc", "bash", self.root), 0)
            self.assertEqual(child.call_args.args[0][-2:], ["--from-log", (self.root / name).as_posix()])
            self.assertEqual(run("T-P3-025:all:2", "abc", "bash", self.root), 0)
            child.assert_called_once()

    def test_next_job_starts_while_other_slot_busy(self):
        queue = tool("codex-queue")["main"]
        busy, continued = Event(), Event()
        started = []

        def fake(job, base, bash, folder):
            started.append(job)
            if job.endswith("rust"):
                busy.set()
                self.assertTrue(continued.wait(5))
            elif job.endswith("ui"):
                self.assertTrue(busy.wait(5))
                return 70
            else:
                self.assertTrue(busy.is_set())
                continued.set()
            return 0

        jobs = ["T-P3-024:rust", "T-P3-027:ui", "T-P3-025:all"]
        with patch.dict(queue.__globals__, run_one=fake, head=lambda *args: "mock"), \
                patch.dict("os.environ", BENZI_DATA_DIR=str(self.root)), \
                patch.object(sys, "argv", ["queue", "--base", "HEAD", *jobs]):
            self.assertEqual(queue(), 70)
        self.assertCountEqual(started, jobs)


if __name__ == "__main__":
    unittest.main()
