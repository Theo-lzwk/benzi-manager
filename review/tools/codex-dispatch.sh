#!/usr/bin/env bash
# 总工程师调度 Codex 执行任务书（无人值守）。
# 用法：review/tools/codex-dispatch.sh -t T-P2-050 -m gpt-6.2-sol [-e medium] [-r 1] [-w 工作目录] [-x 附加说明]
#        [-k impl|review]        默认实现，显式 review 用 gpt-6.3-astra/high
#        [-s 型号[/档位]]         自动串审默认关闭。仅数据库迁移、删除文件、跨端权限、多库隔离等高危任务显式加 -s gpt-6.3-astra/high
# 普通功能、文案、样式小修默认 medium，复杂交互和高危任务显式用 -e high 或更高。
# 普通任务、文档、文案、样式免独立复审。常规交付随提交正文，无改动的审查只留日志。
#        [-S all|ui|rust]        改动范围（默认 all）；ui 跳过 cargo 镜像与预取，rust 跳过 pnpm 预取
#        [-R 会话id]              续接被额度上限打断的那次运行（codex exec resume），工作区保留半截改动，不要求干净
#                                 （codex-auto-retry.sh 自动使用；会话 id 记在上一次日志的 meta.txt 的 thread= 行）
# 日志：$BENZI_DATA_DIR/codex-runs/<任务>-r<轮次>[-review]-<时间戳>/{prompt.md,events.jsonl,stderr.log,last-message.md,commit-msg.txt,meta.txt}
#
# Codex 在 workspace-write 沙箱里运行：工作目录可写，资料库等其他位置由操作系统保证只读，
# 但沙箱也把 .git 设为只读，所以 Codex 不能提交。做法（D1.2 起）：
#   运行前：本脚本检查当前分支（T-P0-001 为 main，其余为 task/<任务>），T-P0-001 以外要求工作区干净；
#   运行中：Codex 把提交信息写入日志目录的 commit-msg.txt；
#   运行后：本脚本检查暂存路径，用本库维护者身份提交。模型和调度信息仅留本地运行日志。
# 整段预解析，确保运行期间文件更新不会令 Bash 从旧偏移读取新脚本。
run_dispatch_stage() {
set -euo pipefail

usage() { echo "用法: $0 -t <任务编号> -m <型号> [-e 推理档位] [-r 轮次] [-w 工作目录] [-x 附加说明] [-k impl|review] [-s 复审型号[/档位]] [-S all|ui|rust]" >&2; exit 2; }
die() { echo "$*" >&2; exit 1; }

TASK="" MODEL="" EFFORT="" ROUND="1" WORKDIR="" EXTRA="" KIND="impl" SELFREVIEW="" RESUME="" SCOPE="all"
while getopts "t:m:e:r:w:x:k:s:R:S:" o; do
  case "$o" in
    t) TASK="$OPTARG" ;; m) MODEL="$OPTARG" ;; e) EFFORT="$OPTARG" ;;
    r) ROUND="$OPTARG" ;; w) WORKDIR="$OPTARG" ;; x) EXTRA="$OPTARG" ;;
    k) KIND="$OPTARG" ;; s) SELFREVIEW="$OPTARG" ;; R) RESUME="$OPTARG" ;; S) SCOPE="$OPTARG" ;; *) usage ;;
  esac
done
case "$SCOPE" in all|ui|rust) ;; *) die "不允许的 -S: $SCOPE（all、ui 或 rust）" ;; esac
[[ -z "$RESUME" || "$RESUME" =~ ^[0-9a-f-]{36}$ ]] || die "-R 需要会话 id（UUID）: $RESUME"
[[ -n "$TASK" && -n "$MODEL" ]] || usage
case "$KIND" in impl|review) ;; *) die "不允许的 -k: $KIND（impl 或 review）" ;; esac
[[ "$KIND" == "review" && -n "$SELFREVIEW" ]] && die "-s 只能和 -k impl 一起用"

if [[ -z "$EFFORT" ]]; then
  EFFORT="medium"
  if [[ "$KIND" == review || -n "$SELFREVIEW" || "$MODEL" == gpt-6.3-astra ]]; then EFFORT="high"; fi
fi
case "$MODEL" in gpt-6.3-astra|gpt-6.2-astra|gpt-6.2-sol|gpt-6.1-terra|gpt-6-luna) ;; *) die "不允许的型号: $MODEL" ;; esac
case "$EFFORT" in low|medium|high|xhigh) ;; *) die "不允许的推理档位: $EFFORT" ;; esac
[[ "$ROUND" =~ ^[0-9]+$ ]] || usage

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
WORKDIR="${WORKDIR:-$ROOT}"
WORKDIR="$(cd "$WORKDIR" && pwd)"

# 读取 Windows 用户级 / 系统级环境变量（即使本进程启动后才设置的也能拿到）
winenv() { powershell.exe -NoProfile -Command "[Environment]::GetEnvironmentVariable('$1','$2')" | tr -d '\r'; }
export BENZI_LIBRARY="${BENZI_LIBRARY:-$(winenv BENZI_LIBRARY User)}"
export BENZI_DATA_DIR="${BENZI_DATA_DIR:-$(winenv BENZI_DATA_DIR User)}"
[[ -n "$BENZI_LIBRARY" && -n "$BENZI_DATA_DIR" ]] || die "BENZI_LIBRARY / BENZI_DATA_DIR 未设置"
WINPATH="$(winenv Path User);$(winenv Path Machine)"
export PATH="$(cygpath -p "$WINPATH" 2>/dev/null):$PATH"

# 找 Codex 命令行：CODEX_BIN 环境变量 → PATH → Codex 桌面版自带的（较新，支持新型号）→ VS Code 扩展自带的（取最新）
CODEX="${CODEX_BIN:-}"
[[ -n "$CODEX" ]] || CODEX="$(command -v codex 2>/dev/null || true)"
if [[ -z "$CODEX" ]]; then
  app_dir="$(powershell.exe -NoProfile -Command '(Get-AppxPackage OpenAI.Codex | Sort-Object Version | Select-Object -Last 1).InstallLocation' 2>/dev/null | tr -d '\r' || true)"
  if [[ -n "$app_dir" && -f "$app_dir/app/resources/codex.exe" ]]; then CODEX="$app_dir/app/resources/codex.exe"; fi
fi
if [[ -z "$CODEX" ]]; then
  CODEX="$(ls -t "$HOME"/.vscode/extensions/openai.chatgpt-*/bin/windows-x86_64/codex.exe 2>/dev/null | head -n 1 || true)"
fi
[[ -n "$CODEX" ]] || die "找不到 codex 命令行"

# 任务书必须唯一存在
shopt -s nullglob
files=("$WORKDIR"/review/tasks/"$TASK"-*.md)
[[ ${#files[@]} -eq 1 ]] || die "在 $WORKDIR/review/tasks/ 下找不到唯一的 $TASK 任务书"
TASKFILE="review/tasks/$(basename "${files[0]}")"

# 分支与工作区检查（git 写操作只由本脚本在沙箱外执行）
G() { git -C "$WORKDIR" -c core.quotepath=false "$@"; }
node "$(cygpath -w "$ROOT/review/tools/identity.cjs")" check-install "$WORKDIR"
BRANCH="$(G symbolic-ref --short HEAD 2>/dev/null || true)"
if [[ "$TASK" == "T-P0-001" ]]; then EXPECT="main"; else EXPECT="task/$TASK"; fi
[[ "$BRANCH" == "$EXPECT" ]] || die "当前分支是「$BRANCH」，应为「$EXPECT」。请先准备好分支 / worktree"
if [[ "$TASK" != "T-P0-001" && -z "$RESUME" && -n "$(G status --porcelain)" ]]; then
  die "工作区不干净，先提交或处理这些改动，避免被并入 Codex 的提交：$(G status --porcelain | head -n 5)"
fi

DATA="$(cygpath -u "$BENZI_DATA_DIR")"
SUFFIX=""; [[ "$KIND" == "review" ]] && SUFFIX="-review"
[[ -n "$RESUME" ]] && SUFFIX="$SUFFIX-resume"
LOG="$DATA/codex-runs/${TASK}-r${ROUND}${SUFFIX}-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$DATA/codex-runs"
mkdir "$LOG" || die "不能复用已有日志目录 $LOG"
MSGFILE="$LOG/commit-msg.txt"
WMSGFILE="$(cygpath -w "$MSGFILE")"

# 沙箱内不能写用户目录：Cargo 和 pnpm 的缓存放到数据目录（不在 C 盘）
WDATA="$(cygpath -w "$DATA")"
export npm_config_store_dir="$WDATA\\cache\\pnpm-store"
export COREPACK_HOME="$WDATA\\cache\\corepack"
mkdir -p "$DATA/cache/pnpm-store" "$DATA/cache/corepack"

# 沙箱账户无法建立 Schannel TLS 连接，cargo 改走本机的 crates.io 镜像（crates-mirror.py，在沙箱外运行）。
# 每个任务独立的端口和 CARGO_HOME，并行任务互不干扰。纯前端任务（-S ui）跳过镜像与 cargo 预取。
MIRROR_PID=""
MIRROR_PORT=""
CH=""
cleanup_runtime() {
  [[ -n "$MIRROR_PID" ]] && kill "$MIRROR_PID" 2>/dev/null || true
  # S001 D1.20：退出时回收本次任务临时 cargo-home 与复审 target，并仅保留最近 10 次 codex-runs 供排错。
  if [[ -n "$CH" && -d "$CH" ]]; then
    rm -rf "$CH" 2>/dev/null || true
  fi
  rm -rf "$DATA"/cache/cargo-review-"$TASK"-* 2>/dev/null || true
  if [[ -d "$DATA/codex-runs" ]]; then
    local old_runs
    old_runs="$(ls -1dt "$DATA/codex-runs"/T-*-r*/ 2>/dev/null | tail -n +11 || true)"
    if [[ -n "$old_runs" ]]; then
      while IFS= read -r dir; do
        if grep -Fqx "$(basename "$dir")" "$DATA"/codex-runs/*.quota 2>/dev/null; then continue; fi
        [[ -n "$dir" && -f "$dir/meta.txt" ]] && grep -q '^commit=' "$dir/meta.txt" && rm -rf "$dir" 2>/dev/null || true
      done <<< "$old_runs"
    fi
  fi
}
trap cleanup_runtime EXIT
if [[ "$SCOPE" != "ui" ]]; then
  MIRROR_PORT=$((18700 + $(printf '%s' "$TASK" | cksum | cut -d' ' -f1) % 200))
  CH="$DATA/cache/cargo-home/$TASK"
  mkdir -p "$CH" "$DATA/cache/crates-mirror"
  printf '[source.crates-io]\nreplace-with = "benzi-mirror"\n\n[source.benzi-mirror]\nregistry = "sparse+http://127.0.0.1:%s/"\n' "$MIRROR_PORT" > "$CH/config.toml"
  export CARGO_HOME="$(cygpath -w "$CH")"
  python "$(cygpath -w "$ROOT/review/tools/crates-mirror.py")" "$MIRROR_PORT" "$WDATA\\cache\\crates-mirror" > "$LOG/crates-mirror.log" 2>&1 &
  MIRROR_PID=$!
  for _ in $(seq 1 20); do curl -s -o /dev/null "http://127.0.0.1:$MIRROR_PORT/config.json" && break; sleep 0.5; done

  # 在沙箱外预取依赖：沙箱里经镜像拉索引很慢，先在这里准备好（失败不阻塞，写进日志）
  if [[ -f "$WORKDIR/app/Cargo.lock" ]]; then
    ( cd "$WORKDIR/app" && cargo fetch --locked ) > "$LOG/prefetch-cargo.log" 2>&1 || echo "cargo fetch 失败，见 prefetch-cargo.log" >&2
  fi
fi
if [[ "$SCOPE" != "rust" && -f "$WORKDIR/app/ui/package.json" ]]; then
  ( cd "$WORKDIR/app" && pnpm -C ui install --frozen-lockfile ) > "$LOG/prefetch-pnpm.log" 2>&1 || echo "pnpm install 失败，见 prefetch-pnpm.log" >&2
fi

# 预览分支派单时由总工程师固定任务起点，自动复审沿用同一提交。
if [[ -n "${BENZI_TASK_BASE:-}" ]]; then
  BASE="$(G rev-parse --verify --end-of-options "${BENZI_TASK_BASE}^{commit}")" || die "无效任务起点"
  G merge-base --is-ancestor "$BASE" HEAD || die "任务起点不在当前分支历史中"
else
  BASE="$(G merge-base main HEAD 2>/dev/null || echo main)"
fi
# 续跑复用同一角色提示，避免重新引入旧的审查和报告要求。
if [[ "$KIND" == "review" ]]; then
  cat > "$LOG/prompt.md" <<EOF
【反吹毛求疵铁律与否决门槛】
你的目标是帮助项目安全、顺畅地交付，不是炫耀你能构造多刁钻的理论反例。只有满足以下 4 条之一的真实问题，才允许判‘不通过’：① 丢数据或误写资料库；② 越权或泄露隐私；③ 崩溃或真实死锁；④ 用户正常操作条件下可稳定复现的功能错误或未完成任务目标。凡是需要把内存预算缩小数百倍、靠测试插桩卡死线程才能构造的理论并发边缘，或轻微超性能参考值，一律标为 [观察] 并直接判‘通过’。无阻断问题时干脆利落放行，就是最专业的审查。
用 git diff ${BASE}..HEAD 核对任务差异，git log ${BASE}..HEAD 查提交正文。以代码差异和已有测试证据为准，不重复跑全量测试；仅当怀疑某处存在真实阻断缺陷时，定点运行 1 个最小复现用例。
授权范围内局部小修直接记录，交总工一次核准，无需另开复审。其余只记录。单独一行写“结论：通过”或“结论：不通过”，观察项另起一行。无改动只写日志中的提交信息，不创建报告或空提交。
EOF
else
  cat > "$LOG/prompt.md" <<EOF
【奥卡姆剃刀反过度防御约束】
① 优先最朴素的现成方案，数据库或 SQLite 能解决的绝不手写复杂内存状态机。
② 只防真实存在的风险，不为假想的未来场景提前加锁、加表或加抽象层。
③ 辅助防御代码不得比核心业务更臃肿，超出预期立刻停下简化。
按 -S ${SCOPE} 和实际影响选测，保留命令、退出状态与首错。相同提交每项权威测试一次，零命中、缺条件如实记未测。返修只处理已授权的阻断项。
EOF
fi
if [[ -n "$RESUME" ]]; then
  cat >> "$LOG/prompt.md" <<EOF
从原中断点续跑，保留角色和边界。用 git status 和 git diff 核对未提交差异，复用有效证据。以下提交信息路径替代旧路径。
EOF
fi
cat >> "$LOG/prompt.md" <<EOF
任务 ${TASK} 第 ${ROUND} 轮，角色 ${KIND}，分支 ${BRANCH}。开场只读 AGENTS.md、S001 相关节、review/HANDOFF.md 当前一页和 ${TASKFILE} 的目标、授权路径与验收。按需查源码，默认不读归档。
派单轮次不等于累计返修。初次开发计 0，返修满 2 轮仍需继续时交总工按 S001 §6.2–6.3 先做第三方评估，不自行调用或自行进入第 3 轮。满 3 轮立即停工交总工报告用户。
暂停项不恢复。已批目标与方案内的局部调整由总工决定，仅 S001 §1.1 四类变更须停工请示用户。资料库只读，禁用个人数据。仅改获准路径，沙箱内 Git 只读，禁止自行提交、合线、推送或打标。勿修改镜像配置或遗留测试目录。
禁止填写 AI 署名、共同作者、模型及调度尾注。
仅在拟提交差异均获准时写 ${WMSGFILE}（UTF-8）。首行 Conventional Commits 标题，空一行后正文 5～10 行，以 Task: ${TASK}-r${ROUND} 开始，写“变更：具体内容”“检查：命令及结果”“风险：风险或观察项”。复审可写“变更：仅审查”，检查写 git diff 与证据核对结果，并给出结论。常规任务不另写交付或复审文件，复杂任务确需留档时共用一份轻量记录。
${EXTRA}
EOF

# 数据目录不在工作目录内时（例如 git worktree），额外授予写权限
ADD_DIR=()
case "$DATA/" in "$WORKDIR"/*) ;; *) ADD_DIR=(--add-dir "$WDATA") ;; esac

{
  echo "task=$TASK round=$ROUND kind=$KIND model=$MODEL effort=$EFFORT branch=$BRANCH selfreview=${SELFREVIEW:--} resume=${RESUME:--} scope=$SCOPE base=$BASE"
  echo "workdir=$WORKDIR"
  echo "codex=$CODEX ($("$CODEX" --version 2>/dev/null | tr -d '\r'))"
  echo "start=$(date -Iseconds)"
} > "$LOG/meta.txt"

set +e
if [[ -n "$RESUME" ]]; then
  # resume 不接受 -s / -C / --add-dir：沙箱用 -c 配置，工作目录用 cd，额外可写目录用 writable_roots（TOML 字面量字符串）
  RES_CFG=()
  [[ ${#ADD_DIR[@]} -gt 0 ]] && RES_CFG=(-c "sandbox_workspace_write.writable_roots=['$WDATA']")
  ( cd "$WORKDIR" && "$CODEX" exec resume \
    -m "$MODEL" \
    -c "model_reasoning_effort=\"$EFFORT\"" \
    -c 'sandbox_mode="workspace-write"' \
    -c 'sandbox_workspace_write.network_access=true' \
    "${RES_CFG[@]}" \
    --skip-git-repo-check \
    --json \
    -o "$(cygpath -w "$LOG/last-message.md")" \
    "$RESUME" - < "$LOG/prompt.md" > "$LOG/events.jsonl" 2> "$LOG/stderr.log" )
else
  "$CODEX" exec \
    -m "$MODEL" \
    -c "model_reasoning_effort=\"$EFFORT\"" \
    -s workspace-write \
    -c 'sandbox_workspace_write.network_access=true' \
    -C "$(cygpath -w "$WORKDIR")" \
    "${ADD_DIR[@]}" \
    --skip-git-repo-check \
    --json \
    -o "$(cygpath -w "$LOG/last-message.md")" \
    - < "$LOG/prompt.md" > "$LOG/events.jsonl" 2> "$LOG/stderr.log"
fi
RC=$?
set -e
echo "end=$(date -Iseconds) exit=$RC" >> "$LOG/meta.txt"
# 会话 id（额度中断后续接用）
THREAD="$(grep -o '"thread_id":"[0-9a-f-]*"' "$LOG/events.jsonl" | head -n 1 | cut -d'"' -f4 || true)"
[[ -z "$THREAD" && -n "$RESUME" ]] && THREAD="$RESUME"
echo "thread=$THREAD" >> "$LOG/meta.txt"

# ---- 沙箱外代为提交 ----
COMMIT="未提交"
FORBID='^(本子管理器/|data/|review/samples/|review/reviews/.*-审查\.md$)'
[[ "$TASK" != "T-P0-001" ]] && FORBID='^(本子管理器/|data/|review/samples/|review/reviews/.*-审查\.md$|review/specs/|review/tasks/|review/tools/)'
RESULT_TOOL="$(cygpath -w "$ROOT/review/tools/dispatch-result.py")"
if [[ $RC -eq 0 ]]; then
  python "$RESULT_TOOL" --pre-commit "$(cygpath -w "$LOG")" "$(cygpath -w "$WORKDIR")" || RC=$?
else
  python "$RESULT_TOOL" --failure "$(cygpath -w "$LOG")" "$RC" || RC=$?
fi
if [[ $RC -eq 0 && -s "$MSGFILE" ]]; then
  G add -A
  BAD="$(G diff --cached --name-only | grep -E "$FORBID" || true)"
  if [[ -n "$BAD" ]]; then
    G reset -q
    COMMIT="拒绝提交：暂存区含禁止的路径 $(echo "$BAD" | wc -l) 个（已取消暂存，文件保留）"
    echo "$BAD" > "$LOG/forbidden-paths.txt"
    [[ $RC -eq 0 ]] && RC=3
  elif G diff --cached --quiet; then
    COMMIT="没有可提交的改动"
  else
    tr -d '\r' < "$MSGFILE" > "$LOG/commit-msg.final.txt"
    G commit -q -F "$(cygpath -w "$LOG/commit-msg.final.txt")"
    COMMIT="已提交 $(G log -1 --format='%h %s') 到 $BRANCH"
  fi
fi
if [[ $RC -eq 0 && -n "$(G status --porcelain)" ]]; then RC=65; fi
printf 'commit=%s\nresult=%s\n' "$COMMIT" "$RC" >> "$LOG/meta.txt"

echo "退出码: $RC"
echo "日志: $LOG"
echo "提交: $COMMIT"
if [[ -s "$LOG/last-message.md" ]]; then
  echo "----- Codex 最后一条消息 -----"
  tail -n 40 "$LOG/last-message.md"
else
  echo "----- stderr 末尾 -----"
  tail -n 20 "$LOG/stderr.log"
fi

# 仅显式 -s 串审。exec 不触发 EXIT trap，先回收本次运行资源。
# 续接时 Codex 可能发现上次其实已经做完并提交（额度只卡在最后一条消息），这时没有新改动，也照样接复审
if [[ "$KIND" == "impl" && -n "$SELFREVIEW" && $RC -eq 0 && ( "$COMMIT" == 已提交* || ( -n "$RESUME" && "$COMMIT" == "没有可提交的改动" ) ) ]]; then
  cleanup_runtime; trap - EXIT; sleep 1
  SR_MODEL="${SELFREVIEW%%/*}"; SR_EFFORT="high"; [[ "$SELFREVIEW" == */* ]] && SR_EFFORT="${SELFREVIEW#*/}"
  echo; echo "===== 接着复审：$SR_MODEL / $SR_EFFORT ====="
  export BENZI_TASK_BASE="$BASE"
  exec "$BASH" "$ROOT/review/tools/codex-dispatch.sh" -t "$TASK" -m "$SR_MODEL" -e "$SR_EFFORT" -r "$ROUND" -w "$WORKDIR" -k review -S "$SCOPE"
fi
exit "$RC"

}
run_dispatch_stage "$@"
