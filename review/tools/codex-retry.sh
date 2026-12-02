#!/usr/bin/env bash
# Claude 的工具：包装 codex-dispatch.sh，Codex 额度用完时等到恢复时间再接着做（用户要求：额度问题不判不通过）。
# 用法：review/tools/codex-retry.sh [--at HH:MM] <codex-dispatch.sh 的参数…>
#   --at HH:MM  先等到这个时间（本地时间，已过则视为明天）再开始。
# 处理：
#   - 本次运行的 events.jsonl 里出现 "usage limit" → 读出恢复时间（"7:52 PM" 或 "Dec 3rd, 2026 1:32 AM"），
#     睡到恢复时间 + 2 分钟，然后**续接同一个 Codex 会话**（codex-dispatch.sh -R <会话id>）：
#     工作区里的半截改动原样保留，Codex 从中断处接着做，不浪费已经花掉的额度。
#     半截改动另存一份 <日志目录>/interrupted-partial.diff（新建文件打包为 interrupted-untracked.tar），仅供查看。
#     实现那次带了 -s（自审）的，续接完成后照样自动接自审。
#   - 拿不到会话 id 时退回旧做法：还原工作区（git checkout + clean，忽略的文件保留），从头再派同一轮。
#   - 其他结果（成功或真正的失败）直接返回调度脚本的退出码。
# 并行：额度按 5 小时窗口计，同时跑太多会很快用完。同时最多跑 2 条（每条用 ; 串起几个任务）。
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
    field() { sed -n "s/.* $1=\([^ ]*\).*/\1/p" "$META" | head -n 1; }
    TASK="$(sed -n 's/^task=\([^ ]*\).*/\1/p' "$META" | head -n 1)"
    ROUND="$(field round)"; KIND="$(field kind)"; MODEL="$(field model)"; EFFORT="$(field effort)"
    SELFREVIEW="$(field selfreview)"
    WD="$(sed -n 's/^workdir=//p' "$META" | head -n 1)"
    THREAD="$(sed -n 's/^thread=//p' "$META" | head -n 1)"
    echo "[codex-retry] 额度用完（$TASK r$ROUND $KIND），恢复时间 ${WHEN:-未知}，会话 ${THREAD:-未知}"
    git -C "$WD" diff > "$LOG/interrupted-partial.diff" 2>/dev/null || true
    git -C "$WD" ls-files --others --exclude-standard > "$LOG/interrupted-untracked.txt" 2>/dev/null || true
    if [[ -s "$LOG/interrupted-untracked.txt" ]]; then
      tar -C "$WD" -cf "$LOG/interrupted-untracked.tar" -T "$LOG/interrupted-untracked.txt" 2>/dev/null || true
    fi
    ARGS=(-t "$TASK" -m "$MODEL" -e "$EFFORT" -r "$ROUND" -w "$WD" -k "$KIND")
    [[ "$KIND" == "impl" && -n "$SELFREVIEW" && "$SELFREVIEW" != "-" ]] && ARGS+=(-s "$SELFREVIEW")
    if [[ -n "$THREAD" ]]; then
      ARGS+=(-R "$THREAD")
    else
      echo "[codex-retry] 没有会话 id，还原工作区后从头再派"
      git -C "$WD" checkout -- . && git -C "$WD" clean -fdq
    fi
    if [[ -n "$WHEN" ]]; then sleep_until "$WHEN"; sleep 120; else sleep 1800; fi
    continue
  fi
  exit "$RC"
done
echo "[codex-retry] 重试 10 次仍未完成，放弃" >&2
exit 4
