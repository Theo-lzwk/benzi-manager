#!/usr/bin/env bash
# Claude 的工具：包装 codex-dispatch.sh，Codex 额度用完时等到恢复时间再续派同一轮（用户要求：额度问题不判不通过）。
# 用法：review/tools/codex-retry.sh [--at HH:MM] <codex-dispatch.sh 的参数…>
#   --at HH:MM  先等到这个时间（本地时间，已过则视为明天）再开始。
# 处理：
#   - 本次运行的 events.jsonl 里出现 "usage limit" → 读出 "try again at H:MM AM/PM"，
#     把工作区里被打断的半截改动存成 <日志目录>/interrupted-partial.diff（新建文件打包为 interrupted-untracked.tar），还原工作区（git checkout + clean，忽略的文件保留），
#     睡到恢复时间 + 2 分钟，再派同一轮；如果被打断的是自审（kind=review），只重跑自审。
#   - 其他结果（成功或真正的失败）直接返回调度脚本的退出码。
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DISPATCH="$ROOT/review/tools/codex-dispatch.sh"

sleep_until() { # $1 = 能被 date -d 解析的时间
  local target now
  target="$(date -d "$1" +%s)" || return 1
  now="$(date +%s)"
  (( target <= now )) && target=$(( target + 86400 ))
  echo "[codex-retry] $(date '+%F %T') 等待到 $(date -d "@$target" '+%F %T')"
  sleep $(( target - now ))
}

if [[ "${1:-}" == "--at" ]]; then sleep_until "$2"; shift 2; fi
ARGS=("$@")

for attempt in $(seq 1 10); do
  OUT="$("$BASH" "$DISPATCH" "${ARGS[@]}" 2>&1)"; RC=$?
  echo "$OUT"
  # exec 接自审时会打印两段「日志:」，取最后一段
  LOG="$(printf '%s\n' "$OUT" | sed -n 's/^日志: //p' | tail -n 1)"
  if [[ -n "$LOG" && -f "$LOG/events.jsonl" ]] && grep -q 'usage limit' "$LOG/events.jsonl"; then
    # 两种格式："try again at 7:52 PM" 或 "try again at Dec 3rd, 2026 1:32 AM"（去掉序数后缀和逗号，交给 date -d）
    WHEN="$(grep -o 'try again at [A-Za-z0-9 ,:]*[AP]M' "$LOG/events.jsonl" | tail -n 1 | sed -E -e 's/try again at //' -e 's/([0-9])(st|nd|rd|th)\b/\1/' -e 's/,//g')"
    META="$LOG/meta.txt"
    TASK="$(sed -n 's/.*task=\([^ ]*\).*/\1/p' "$META" | head -n 1)"
    ROUND="$(sed -n 's/.* round=\([^ ]*\).*/\1/p' "$META" | head -n 1)"
    KIND="$(sed -n 's/.* kind=\([^ ]*\).*/\1/p' "$META" | head -n 1)"
    MODEL="$(sed -n 's/.* model=\([^ ]*\).*/\1/p' "$META" | head -n 1)"
    EFFORT="$(sed -n 's/.* effort=\([^ ]*\).*/\1/p' "$META" | head -n 1)"
    WD="$(sed -n 's/^workdir=//p' "$META" | head -n 1)"
    echo "[codex-retry] 额度用完（$TASK r$ROUND $KIND），恢复时间 ${WHEN:-未知}"
    git -C "$WD" diff > "$LOG/interrupted-partial.diff" 2>/dev/null || true
    git -C "$WD" ls-files --others --exclude-standard > "$LOG/interrupted-untracked.txt" 2>/dev/null || true
    # 新建的文件（未跟踪）会被下面的 clean 删掉，先把内容打包保存
    if [[ -s "$LOG/interrupted-untracked.txt" ]]; then
      tar -C "$WD" -cf "$LOG/interrupted-untracked.tar" -T "$LOG/interrupted-untracked.txt" 2>/dev/null || true
    fi
    git -C "$WD" checkout -- . && git -C "$WD" clean -fdq
    if [[ "$KIND" == "review" ]]; then
      ARGS=(-t "$TASK" -m "$MODEL" -e "$EFFORT" -r "$ROUND" -w "$WD" -k review)
    fi
    if [[ -n "$WHEN" ]]; then sleep_until "$WHEN"; sleep 120; else sleep 1800; fi
    continue
  fi
  exit "$RC"
done
echo "[codex-retry] 重试 10 次仍未完成，放弃" >&2
exit 4
