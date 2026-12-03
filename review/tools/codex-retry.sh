#!/usr/bin/env bash
# Claude 的工具：包装 codex-dispatch.sh，处理 Codex 额度上限（用户要求：额度问题不判不通过）。
# 用法：review/tools/codex-retry.sh [--at 时间] <codex-dispatch.sh 的参数…>
#   --at 时间   先等到这个时间（能被 date -d 解析，例如 21:42 或 "2026-12-03 21:42"；已过的 HH:MM 视为明天）再开始。
# 处理（D2 起：每次只跑一次，碰到额度上限就退出，让 Claude 醒来向用户汇报后再排队）：
#   - 本次运行的 events.jsonl 里出现 "usage limit" →
#       工作区原样保留（Codex 的半截改动不丢），另存 <日志目录>/interrupted-partial.diff 和 interrupted-untracked.tar 供查看；
#       打印恢复时间和「续派参数」（带 -R <会话id>，续接同一个 Codex 会话；实现带了 -s 的照样保留），退出码 75。
#       Claude 用  codex-retry.sh --at <恢复时间+2分钟> <续派参数>  重新排队。
#       拿不到会话 id 时，续派参数不带 -R，需要先还原工作区从头再派（脚本不自动清理，由 Claude 决定）。
#   - 其他结果（成功或真正的失败）直接返回调度脚本的退出码。
# 并行：额度按 5 小时窗口计，同时最多跑 2 条。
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

OUT="$("$BASH" "$DISPATCH" "$@" 2>&1)"; RC=$?
echo "$OUT"
# exec 接自审时会打印两段「日志:」，取最后一段
LOG="$(printf '%s\n' "$OUT" | sed -n 's/^日志: //p' | tail -n 1)"
if [[ -n "$LOG" && -f "$LOG/events.jsonl" ]] && grep -q 'usage limit' "$LOG/events.jsonl"; then
  # 两种格式："try again at 7:52 PM" 或 "try again at Dec 3rd, 2026 1:32 AM"（去掉序数后缀和逗号，交给 date -d）
  WHEN="$(grep -o 'try again at [A-Za-z0-9 ,:]*[AP]M' "$LOG/events.jsonl" | tail -n 1 | sed -E -e 's/try again at //' -e 's/([0-9])(st|nd|rd|th)\b/\1/' -e 's/,//g')"
  META="$LOG/meta.txt"
  field() { sed -n "s/.* $1=\([^ ]*\).*/\1/p" "$META" | head -n 1; }
  TASK="$(sed -n 's/^task=\([^ ]*\).*/\1/p' "$META" | head -n 1)"
  ROUND="$(field round)"; KIND="$(field kind)"; MODEL="$(field model)"; EFFORT="$(field effort)"
  SELFREVIEW="$(field selfreview)"
  WD="$(sed -n 's/^workdir=//p' "$META" | head -n 1)"
  THREAD="$(sed -n 's/^thread=//p' "$META" | head -n 1)"
  git -C "$WD" diff > "$LOG/interrupted-partial.diff" 2>/dev/null || true
  git -C "$WD" ls-files --others --exclude-standard > "$LOG/interrupted-untracked.txt" 2>/dev/null || true
  if [[ -s "$LOG/interrupted-untracked.txt" ]]; then
    tar -C "$WD" -cf "$LOG/interrupted-untracked.tar" -T "$LOG/interrupted-untracked.txt" 2>/dev/null || true
  fi
  NEXT=(-t "$TASK" -m "$MODEL" -e "$EFFORT" -r "$ROUND" -w "$WD" -k "$KIND")
  [[ "$KIND" == "impl" && -n "$SELFREVIEW" && "$SELFREVIEW" != "-" ]] && NEXT+=(-s "$SELFREVIEW")
  [[ -n "$THREAD" ]] && NEXT+=(-R "$THREAD")
  RESUME_AT=""
  if [[ -n "$WHEN" ]]; then
    t="$(date -d "$WHEN" +%s 2>/dev/null || true)"
    if [[ -n "$t" ]]; then
      (( t <= $(date +%s) )) && t=$(( t + 86400 ))
      RESUME_AT="$(date -d "@$(( t + 120 ))" '+%F %H:%M')"
    fi
  fi
  echo "[codex-retry] 额度用完（$TASK r$ROUND $KIND），恢复时间 ${WHEN:-未知}，会话 ${THREAD:-未知}"
  echo "[codex-retry] 未提交改动 $(git -C "$WD" status --porcelain | wc -l) 个（已保留）"
  echo "续派时间: ${RESUME_AT:-未知}"
  echo "续派参数: ${NEXT[*]}"
  exit 75
fi
exit "$RC"
