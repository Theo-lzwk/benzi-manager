#!/usr/bin/env bash
# 总工程师调度 Codex 执行任务书（无人值守）。
# 用法：review/tools/codex-dispatch.sh -t T-P2-050 -m gpt-6.3-astra [-e medium] [-r 1] [-w 工作目录] [-x 附加说明]
#        [-k impl|review]        impl（默认）= 实现；review = Codex 自审（S001 §8/§10，D1.12 起统一用 gpt-6.2-sol/high）
#        [-s 型号[/档位]]         实现提交成功后，自动用这个型号接着跑一轮自审（档位默认 high，推荐 -s gpt-6.2-sol/high）
#        [-S all|ui|rust]        改动范围（默认 all）；ui 跳过 cargo 镜像与预取，rust 跳过 pnpm 预取
#        [-R 会话id]              续接被额度上限打断的那次运行（codex exec resume），工作区保留半截改动，不要求干净
#                                 （codex-retry.sh 自动使用；会话 id 记在上一次日志的 meta.txt 的 thread= 行）
# 日志：$BENZI_DATA_DIR/codex-runs/<任务>-r<轮次>[-review]-<时间戳>/{prompt.md,events.jsonl,stderr.log,last-message.md,commit-msg.txt,meta.txt}
#
# Codex 在 workspace-write 沙箱里运行：工作目录可写，资料库等其他位置由操作系统保证只读，
# 但沙箱也把 .git 设为只读，所以 Codex 不能提交。做法（D1.2 起）：
#   运行前：本脚本检查当前分支（T-P0-001 为 main，其余为 task/<任务>），T-P0-001 以外要求工作区干净；
#   运行中：Codex 把提交信息写入日志目录的 commit-msg.txt；
#   运行后：本脚本执行 git add -A，检查暂存区没有禁止的路径，再以 Codex 的提交信息提交（不推送）。
# 整段预解析，确保运行期间文件更新不会令 Bash 从旧偏移读取新脚本。
run_dispatch_stage() {
set -euo pipefail

usage() { echo "用法: $0 -t <任务编号> -m <型号> [-e 推理档位] [-r 轮次] [-w 工作目录] [-x 附加说明] [-k impl|review] [-s 自审型号[/档位]] [-S all|ui|rust]" >&2; exit 2; }
die() { echo "$*" >&2; exit 1; }

TASK="" MODEL="" EFFORT="medium" ROUND="1" WORKDIR="" EXTRA="" KIND="impl" SELFREVIEW="" RESUME="" SCOPE="all"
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

# 允许的型号和推理档位（S001 D1.12：实现默认 gpt-6.3-astra/medium，自审统一 gpt-6.2-sol/high）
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
  # S001 D1.20：退出时回收本次任务临时 cargo-home 与自审 target，并仅保留最近 10 次 codex-runs 供排错。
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

PREV=""
if (( ROUND > 1 )); then
  PREV="3. 先阅读上一轮审查记录 review/reviews/${TASK}-r$((ROUND-1))-审查.md，逐条处理其中的「必须修改」，并在交付说明里逐条说明处理方式。"
fi

# 预览分支派单时由总工程师固定任务起点，自动复审沿用同一提交。
if [[ -n "${BENZI_TASK_BASE:-}" ]]; then
  BASE="$(G rev-parse --verify --end-of-options "${BENZI_TASK_BASE}^{commit}")" || die "无效任务起点"
  G merge-base --is-ancestor "$BASE" HEAD || die "任务起点不在当前分支历史中"
else
  BASE="$(G merge-base main HEAD 2>/dev/null || echo main)"
fi
COMMON_ENV="$(cat <<EOF
运行环境说明（重要）：
- 你在 Codex 沙箱中运行。工作目录可写；工作目录之外（包括资料库、用户目录 ~/.cargo、~/.rustup）只读。
- **.git 目录在沙箱里是只读的**：可以用 git status / diff / log / ls-files / check-ignore 等只读命令，
  但不要执行 git init / remote / fetch / add / commit / checkout / switch / branch / reset 等写操作（会因权限失败）。
- 分支已由总工程师准备好，当前分支：${BRANCH}。
- 改动范围（S001 D1.15）：本次 -S ${SCOPE}。**只跑与本任务改动直接相关的检查与测试**（纯前端跳过全部 cargo；局部后端只跑受影响 crate 与测试过滤词，跳过无关的 pnpm 或全工作区测试）；全量回归由总工程师发版前在 main 统一运行。
- CARGO_HOME（${CARGO_HOME:-未启用}）和 pnpm 存储目录已指向数据目录下（可写），相关依赖已在沙箱外预取。不要安装新的 Rust 工具链。
- 若启用了 Rust 镜像，cargo 的 crates.io 已替换为本机镜像（http://127.0.0.1:${MIRROR_PORT:-0}/，由总工程师在沙箱外运行）。照常使用 cargo 即可，
  **不要**修改 CARGO_HOME/config.toml，也不要自己写下载脚本绕过；Cargo.lock 里仍是标准的 crates.io 源。镜像不可用时写进「已知问题」。
- 不要同时运行多个 cargo 命令（会互相等待包缓存锁），依次执行。
- 磁盘治理（S001 D1.20）：不要在 data/cache 下新建持久化 target 目录，不要在 data/ 下遗留一次性测试目录（测试请使用 tempfile 自动清理）。

**节省额度：限制命令输出（S001 D1.6，必须遵守）**。你每执行一步，之前的全部输出都会被重新发送，大段输出会迅速耗尽额度：
- 测试用 \`cargo test -q\`（或加 \`2>&1 | Select-String -Pattern 'test result|FAILED|panicked|error' \`）；失败时只单独重跑失败的那几项看细节。
- \`cargo clippy\` / \`cargo build\` / \`pnpm\` 只看最后几十行或错误行（\`| Select-Object -Last 40\`）。
- 读文件先用 \`rg -n\` / \`Select-String\` 定位，再按行号范围读（\`Get-Content 文件 | Select-Object -Skip N -First M\`）；不要用 \`Get-Content -Raw\` 整文件读大文件，规格文档只读和任务相关的章节。
- \`git diff\` 先看 \`--stat\`，再只看需要的文件。
- 不要重复读同一段内容；已经读过的，记住要点即可。
EOF
)"

if [[ -n "$RESUME" ]]; then
cat > "$LOG/prompt.md" <<EOF
请从中断处继续完成同一个任务（${TASK} 第 ${ROUND} 轮，$( [[ "$KIND" == "review" ]] && echo "自审" || echo "实现" )），之前的全部指示不变。
${EXTRA}
工作区保留了你中断前的改动，先用 git status / git diff 确认当前状态，再接着做；已经完成的部分不要重做。
**注意：提交信息文件的位置变了**，请写入 ${WMSGFILE}（之前那个路径作废）。
**节省额度**：命令输出尽量少——\`cargo test -q\`、只看失败项和最后几十行、按行号范围读文件、\`git diff\` 先看 \`--stat\`（S001 D1.6）。
这是无人值守运行：不要等待任何确认。
EOF
elif [[ "$KIND" == "review" ]]; then
cat > "$LOG/prompt.md" <<EOF
你是本项目的**审查员**，不是作者。任务 ${TASK} 第 ${ROUND} 轮的实现已经提交在当前分支 ${BRANCH} 上。
请在总工程师审查之前做一轮**自审**：找出问题、修好能修的、把其余的写清楚。本次运行的型号 / 推理档位：${MODEL} / ${EFFORT}（写进自审报告）。

1. 阅读 AGENTS.md、review/specs/S001-工程规范.md（第 3、5、10 节）、任务书 ${TASKFILE}、交付说明 review/reviews/${TASK}-r${ROUND}-交付.md。
2. 用只读命令查看本轮全部改动：git diff ${BASE}..HEAD（以及 git diff ${BASE}..HEAD --stat）。**以代码为准，不要只信交付说明。**
3. 逐项检查：
   a. 任务书的验收标准逐条：有没有对应的实现，以及测试或数据作为证据。
   b. S001 第 3 节「绝对禁止」：资料库只读、不出现真实文件名、只改允许的路径、禁止 unwrap / expect / panic! 等。
   c. 正确性：边界条件、错误处理、并发与取消、资源释放、Windows 路径（长路径、非 ASCII）。
   d. 测试是否真的覆盖验收标准；有没有为了通过而写的空测试或被跳过的测试。
   e. 新增依赖的许可证是否在 S001 允许的范围内。
   f. 按 S001 §6 和本轮 -S 范围依次运行相关质量关卡，记录结果。
4. 处理发现的问题：
   - 明确、局部、在任务书允许的路径内就能改好的：直接修改，并重跑相关检查。
   - 涉及设计取舍、和规格冲突、或者改动较大的：不改，写进自审报告。
   - 不要修改交付说明（它记录的是作者的说法）。
5. 写 review/reviews/${TASK}-r${ROUND}-自审.md，保持简短、只写事实：
   - 第一行下面写：型号 / 推理档位；结论（建议通过 / 建议不通过）。
   - 验收标准逐条表：# / 标准 / 结果 / 证据（文件:行号 或 测试名）。
   - 发现的问题表：# / 严重度（必须修改 / 建议 / 小问题）/ 位置（文件:行号）/ 描述 / 处理（已修复 / 未修复及原因）。
   - 质量关卡结果（每条命令一行：通过 / 失败 + 关键输出）。
   - 「请总工程师重点看」：最多 5 条，每条带文件:行号和理由。
6. 把提交信息写入文件 ${WMSGFILE}（UTF-8；有代码修改用 fix: …，只有报告用 review: …；空一行后正文第一行写 \`Task: ${TASK}-r${ROUND}-自审\`）。
   调度脚本会在你结束后提交。不要推送、合并或打标签。
这是无人值守运行：不要等待任何确认。

${COMMON_ENV}

${EXTRA}
EOF
else
cat > "$LOG/prompt.md" <<EOF
你是本项目的程序员。请执行任务 ${TASK}（第 ${ROUND} 轮）。本次运行的型号 / 推理档位：${MODEL} / ${EFFORT}（写进交付说明）。

1. 先完整阅读 AGENTS.md（如果已存在）、review/specs/S001-工程规范.md（尤其第 3 节「绝对禁止」）和任务书 ${TASKFILE}。
2. 严格按任务书执行，只修改任务书允许修改的路径。
${PREV}

${COMMON_ENV}

完成后：
- 按 S001 第 9 节写 review/reviews/${TASK}-r${ROUND}-交付.md。
- 把这次提交的提交信息写入文件 ${WMSGFILE}（UTF-8；Conventional Commits 格式，空一行后正文第一行写 \`Task: ${TASK}-r${ROUND}\`）。
  调度脚本会在你结束后执行 git add -A 并用这条信息提交。不写这个文件就不会提交。
- 不要推送、合并或打标签，这些由总工程师在审查后处理。
这是无人值守运行：不要等待任何确认。遇到无法解决的阻塞（例如缺少工具、权限不足），把原因写进交付说明的「已知问题」，照常写提交信息后结束。

${EXTRA}
EOF
fi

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
    { tr -d '\r' < "$MSGFILE"; printf '\nModel: %s (%s)\nDispatched-By: codex-dispatch.sh\n' "$MODEL" "$EFFORT"; } > "$LOG/commit-msg.final.txt"
    G commit -q --author="Codex <codex@localhost>" -F "$(cygpath -w "$LOG/commit-msg.final.txt")"
    COMMIT="已提交 $(G log -1 --format='%h %s') 到 $BRANCH"
  fi
fi
if [[ $RC -ne 0 ]]; then
  python "$(cygpath -w "$ROOT/review/tools/dispatch-result.py")" --failure "$(cygpath -w "$LOG")" "$RC" || RC=$?
else
  python "$(cygpath -w "$ROOT/review/tools/dispatch-result.py")" "$(cygpath -w "$LOG")" "$(cygpath -w "$WORKDIR")" || RC=$?
fi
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

# 实现提交成功后自动接一轮自审（exec 不会触发 EXIT trap，先手动停掉镜像，自审那次会重新启动）
# 续接时 Codex 可能发现上次其实已经做完并提交（额度只卡在最后一条消息），这时没有新改动，也照样接自审
if [[ "$KIND" == "impl" && -n "$SELFREVIEW" && $RC -eq 0 && ( "$COMMIT" == 已提交* || ( -n "$RESUME" && "$COMMIT" == "没有可提交的改动" ) ) ]]; then
  [[ -n "$MIRROR_PID" ]] && kill "$MIRROR_PID" 2>/dev/null || true; trap - EXIT; sleep 1
  SR_MODEL="${SELFREVIEW%%/*}"; SR_EFFORT="high"; [[ "$SELFREVIEW" == */* ]] && SR_EFFORT="${SELFREVIEW#*/}"
  echo; echo "===== 接着自审：$SR_MODEL / $SR_EFFORT ====="
  exec "$BASH" "$ROOT/review/tools/codex-dispatch.sh" -t "$TASK" -m "$SR_MODEL" -e "$SR_EFFORT" -r "$ROUND" -w "$WORKDIR" -k review -S "$SCOPE"
fi
exit "$RC"

}
run_dispatch_stage "$@"
