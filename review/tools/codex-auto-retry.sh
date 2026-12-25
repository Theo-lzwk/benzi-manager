#!/usr/bin/env bash
# 额度中断时，按服务端恢复时刻加 3 分钟续跑同一阶段。无恢复时间返回 75。
# 用法：codex-auto-retry.sh [--at 时间] <派单参数>，或 --from-log <已结束的日志目录> -S <范围>
# 整段预解析，确保运行期间文件更新不会令 Bash 从旧偏移读取新脚本。
run_dispatch_stage() {
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DISPATCH="$ROOT/review/tools/codex-dispatch.sh"
wait_for_target() {
  local now
  now=$(date +%s)
  if (( $1 > now )); then sleep "$(( $1 - now ))" || exit 1; fi
}
if [[ "${1:-}" == "--at" ]]; then
  target=$(date -d "$2" +%s) || exit 2
  if [[ "$2" =~ ^[0-9]{1,2}:[0-9]{2}$ ]] && (( target < $(date +%s) )); then
    target=$(date -d "tomorrow $2" +%s) || exit 2
  fi
  wait_for_target "$target"
  shift 2
fi
LOG=""
if [[ "${1:-}" == "--from-log" ]]; then
  LOG="$2"; shift 2
  [[ -f "$LOG/meta.txt" && -f "$LOG/events.jsonl" ]] || exit 2
fi
SCOPE=all
args=("$@")
for ((i=0; i<${#args[@]}; i+=2)); do
  if [[ "${args[i]}" == -S ]]; then SCOPE="${args[i+1]}"; fi
done
previous=0
env_retry=0
saved_base="${BENZI_TASK_BASE:-}"
while true; do
  RC=1
  if [[ -z "$LOG" ]]; then
    OUT="$("$BASH" "$DISPATCH" "$@" 2>&1)"; RC=$?
    echo "$OUT"
    (( RC != 0 )) || exit 0
    LOG="$(printf '%s\n' "$OUT" | sed -n 's/^日志: //p' | tail -n 1)"
    [[ -f "$LOG/events.jsonl" ]] || exit "$RC"
  fi
  META="$LOG/meta.txt"
  [[ -f "$META" ]] || exit "$RC"
  if [[ "$RC" == 70 ]] || grep -qx 'result=70' "$META"; then
    # 只切换已安装的受信任 CLI，保持 workspace-write、原模型与权限不变。
    (( env_retry < 1 )) || exit 70
    alt="${BENZI_RECOVERY_CLI:-}"
    if [[ -z "$alt" ]]; then
      alt="$(ls -t "$HOME"/.vscode/extensions/openai.chatgpt-*/bin/windows-x86_64/codex.exe 2>/dev/null | head -n 1 || true)"
    fi
    [[ -n "$alt" && -x "$alt" ]] || exit 70
    export CODEX_BIN="$alt"
    env_retry=1
    target=0
    echo "运行服务中断，改用本机备用 CLI 重新执行当前阶段。"
  else
  target=$(python "$(cygpath -w "$ROOT/review/tools/quota-retry.py")" "$(cygpath -w "$LOG")" | tr -d '\r')
  status=$?
  if (( status == 75 )); then echo "额度已耗尽，未提供恢复时间，保留现场并停止。"; exit 75; fi
  (( status == 0 )) || exit "$RC"
  [[ "$target" -gt "$previous" ]] || exit 75
  previous=$target
  fi
  field() { sed -n "s/.* $1=\([^ ]*\).*/\1/p" "$META" | head -n 1; }
  saved_base="${saved_base:-$(field base)}"
  [[ -z "$saved_base" ]] || export BENZI_TASK_BASE="$saved_base"
  scope_in_log="$(field scope)"
  SCOPE="${scope_in_log:-$SCOPE}"
  TASK="$(sed -n 's/^task=\([^ ]*\).*/\1/p' "$META" | head -n 1)"
  ROUND="$(field round)"; KIND="$(field kind)"; MODEL="$(field model)"; EFFORT="$(field effort)"
  SELFREVIEW="$(field selfreview)"
  WD="$(sed -n 's/^workdir=//p' "$META" | head -n 1)"
  THREAD="$(sed -n 's/^thread=//p' "$META" | head -n 1)"
  [[ "$(git -C "$WD" branch --show-current)" == "task/$TASK" ]] || exit 2
  HEAD_BEFORE="$(git -C "$WD" rev-parse HEAD)" || exit 2
  NEXT=(-t "$TASK" -m "$MODEL" -e "$EFFORT" -r "$ROUND" -w "$WD" -k "$KIND" -S "$SCOPE")
  [[ "$KIND" == "impl" && -n "$SELFREVIEW" && "$SELFREVIEW" != "-" ]] && NEXT+=(-s "$SELFREVIEW")
  [[ -n "$THREAD" ]] && NEXT+=(-R "$THREAD")
  if [[ ( $target == 0 || -z "$THREAD" ) && -z "$(git -C "$WD" status --porcelain)" ]]; then
    # 不把已失效的运行服务上下文带到新环境。
    NEXT=(-t "$TASK" -m "$MODEL" -e "$EFFORT" -r "$ROUND" -w "$WD" -k "$KIND" -S "$SCOPE")
    [[ "$KIND" == impl && -n "$SELFREVIEW" && "$SELFREVIEW" != "-" ]] && NEXT+=(-s "$SELFREVIEW")
  elif [[ -z "$THREAD" ]]; then
    echo "缺少原会话，保留现场并停止。"; exit 75
  fi
  if (( target > 0 )); then
  now=$(date +%s)
  remaining=$((target-180-now))
  (( remaining > 0 )) || remaining=0
  echo "[$TASK $KIND] 距恢复还有 $((remaining/3600)) 小时 $((remaining/60%60)) 分 $((remaining%60)) 秒，恢复时间 $(date -d "@$((target-180))" '+%F %T %Z')，检查时间 $(date -d "@$target" '+%F %T %Z')。"
  # 睡眠中宿主退出时，同一队列下次启动仍按原日志和恢复时刻继续。
  if [[ -n "${BENZI_QUOTA_CHECKPOINT:-}" ]]; then
    checkpoint="$(cygpath -u "$BENZI_QUOTA_CHECKPOINT")"
    printf '%s\n%s\n' "$HEAD_BEFORE" "$(basename "$LOG")" > "$checkpoint.tmp" || exit 1
    mv -f "$checkpoint.tmp" "$checkpoint" || exit 1
    if [[ -n "${BENZI_QUEUE_ARGS:-}" && "$target" -gt "$now" ]]; then
      powershell.exe -NoProfile -NonInteractive -File "$(cygpath -w "$ROOT/review/tools/resume-once.ps1")" "$TASK" "$target" ||
        echo "无法注册系统任务，当前进程仍按恢复时间等待。"
    fi
  fi
  wait_for_target "$target"
  [[ -z "${checkpoint:-}" ]] || rm -f "$checkpoint"
  fi
  [[ "$(git -C "$WD" rev-parse HEAD)" == "$HEAD_BEFORE" ]] || exit 2
  set -- "${NEXT[@]}"
  LOG=""
done

}
run_dispatch_stage "$@"
