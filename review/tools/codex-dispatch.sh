#!/usr/bin/env bash
# Claude 调度 Codex 执行任务书（无人值守）。
# 用法：review/tools/codex-dispatch.sh -t T-P0-001 -m gpt-6.1-terra [-e medium] [-r 1] [-w 工作目录] [-x 附加说明]
# 日志：$BENZI_DATA_DIR/codex-runs/<任务>-r<轮次>-<时间戳>/{prompt.md,events.jsonl,stderr.log,last-message.md,commit-msg.txt,meta.txt}
#
# Codex 在 workspace-write 沙箱里运行：工作目录可写，资料库等其他位置由操作系统保证只读，
# 但沙箱也把 .git 设为只读，所以 Codex 不能提交。做法（D1.2 起）：
#   运行前：本脚本检查当前分支（T-P0-001 为 main，其余为 task/<任务>），T-P0-001 以外要求工作区干净；
#   运行中：Codex 把提交信息写入日志目录的 commit-msg.txt；
#   运行后：本脚本执行 git add -A，检查暂存区没有禁止的路径，再以 Codex 的提交信息提交（不推送）。
set -euo pipefail

usage() { echo "用法: $0 -t <任务编号> -m <型号> [-e 推理档位] [-r 轮次] [-w 工作目录] [-x 附加说明]" >&2; exit 2; }
die() { echo "$*" >&2; exit 1; }

TASK="" MODEL="" EFFORT="medium" ROUND="1" WORKDIR="" EXTRA=""
while getopts "t:m:e:r:w:x:" o; do
  case "$o" in
    t) TASK="$OPTARG" ;; m) MODEL="$OPTARG" ;; e) EFFORT="$OPTARG" ;;
    r) ROUND="$OPTARG" ;; w) WORKDIR="$OPTARG" ;; x) EXTRA="$OPTARG" ;; *) usage ;;
  esac
done
[[ -n "$TASK" && -n "$MODEL" ]] || usage

# 只允许 S001 附录 C 中的型号和档位
case "$MODEL" in gpt-6.2-astra|gpt-6.2-sol|gpt-6.1-terra|gpt-6-luna) ;; *) die "不允许的型号: $MODEL" ;; esac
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

# 找 Codex 命令行：优先 PATH，其次 VS Code 扩展自带的版本（取最新）
CODEX="$(command -v codex 2>/dev/null || true)"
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
if [[ "$TASK" != "T-P0-001" && -n "$(G status --porcelain)" ]]; then
  die "工作区不干净，先提交或处理这些改动，避免被并入 Codex 的提交：$(G status --porcelain | head -n 5)"
fi

DATA="$(cygpath -u "$BENZI_DATA_DIR")"
LOG="$DATA/codex-runs/${TASK}-r${ROUND}-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$LOG"
MSGFILE="$LOG/commit-msg.txt"
WMSGFILE="$(cygpath -w "$MSGFILE")"

# 沙箱内不能写用户目录：Cargo 和 pnpm 的缓存放到数据目录（不在 C 盘）
WDATA="$(cygpath -w "$DATA")"
export npm_config_store_dir="$WDATA\\cache\\pnpm-store"
export COREPACK_HOME="$WDATA\\cache\\corepack"
mkdir -p "$DATA/cache/pnpm-store" "$DATA/cache/corepack"

# 沙箱账户无法建立 Schannel TLS 连接，cargo 改走本机的 crates.io 镜像（crates-mirror.py，在沙箱外运行）。
# 每个任务独立的端口和 CARGO_HOME，并行任务互不干扰。
MIRROR_PORT=$((18700 + $(printf '%s' "$TASK" | cksum | cut -d' ' -f1) % 200))
CH="$DATA/cache/cargo-home/$TASK"
mkdir -p "$CH" "$DATA/cache/crates-mirror"
printf '[source.crates-io]\nreplace-with = "benzi-mirror"\n\n[source.benzi-mirror]\nregistry = "sparse+http://127.0.0.1:%s/"\n' "$MIRROR_PORT" > "$CH/config.toml"
export CARGO_HOME="$(cygpath -w "$CH")"
python "$(cygpath -w "$ROOT/review/tools/crates-mirror.py")" "$MIRROR_PORT" "$WDATA\\cache\\crates-mirror" > "$LOG/crates-mirror.log" 2>&1 &
MIRROR_PID=$!
trap 'kill "$MIRROR_PID" 2>/dev/null || true' EXIT

PREV=""
if (( ROUND > 1 )); then
  PREV="3. 先阅读上一轮审查记录 review/reviews/${TASK}-r$((ROUND-1))-审查.md，逐条处理其中的「必须修改」，并在交付说明里逐条说明处理方式。"
fi

cat > "$LOG/prompt.md" <<EOF
你是本项目的程序员。请执行任务 ${TASK}（第 ${ROUND} 轮）。本次运行的型号 / 推理档位：${MODEL} / ${EFFORT}（写进交付说明）。

1. 先完整阅读 AGENTS.md（如果已存在）、review/specs/S001-工程规范.md（尤其第 3 节「绝对禁止」）和任务书 ${TASKFILE}。
2. 严格按任务书执行，只修改任务书允许修改的路径。
${PREV}

运行环境说明（重要）：
- 你在 Codex 沙箱中运行。工作目录可写；工作目录之外（包括资料库、用户目录 ~/.cargo、~/.rustup）只读。
- **.git 目录在沙箱里是只读的**：可以用 git status / diff / log / ls-files / check-ignore 等只读命令，
  但不要执行 git init / remote / fetch / add / commit / checkout / switch / branch / reset 等写操作（会因权限失败）。
- 分支已由总工程师准备好，当前分支：${BRANCH}。
- CARGO_HOME（${CARGO_HOME}）和 pnpm 存储目录已指向数据目录下（可写）。不要安装新的 Rust 工具链（沙箱内无法写入 ~/.rustup）。
- 沙箱里 cargo 直连 crates.io 会因 Schannel 报 SEC_E_NO_CREDENTIALS，所以 CARGO_HOME/config.toml 已把 crates.io 替换为本机镜像
  （http://127.0.0.1:${MIRROR_PORT}/，由总工程师在沙箱外运行）。照常使用 cargo 即可，**不要**修改这个 config.toml，也不要自己写下载脚本绕过；
  Cargo.lock 里仍是标准的 crates.io 源。镜像不可用时写进「已知问题」。

完成后：
- 按 S001 第 9 节写 review/reviews/${TASK}-r${ROUND}-交付.md。
- 把这次提交的提交信息写入文件 ${WMSGFILE}（UTF-8；Conventional Commits 格式，空一行后正文第一行写 \`Task: ${TASK}-r${ROUND}\`）。
  调度脚本会在你结束后执行 git add -A 并用这条信息提交。不写这个文件就不会提交。
- 不要推送、合并或打标签，这些由总工程师在审查后处理。
这是无人值守运行：不要等待任何确认。遇到无法解决的阻塞（例如缺少工具、权限不足），把原因写进交付说明的「已知问题」，照常写提交信息后结束。

${EXTRA}
EOF

# 数据目录不在工作目录内时（例如 git worktree），额外授予写权限
ADD_DIR=()
case "$DATA/" in "$WORKDIR"/*) ;; *) ADD_DIR=(--add-dir "$WDATA") ;; esac

{
  echo "task=$TASK round=$ROUND model=$MODEL effort=$EFFORT branch=$BRANCH"
  echo "workdir=$WORKDIR"
  echo "codex=$CODEX ($("$CODEX" --version 2>/dev/null | tr -d '\r'))"
  echo "start=$(date -Iseconds)"
} > "$LOG/meta.txt"

set +e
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
RC=$?
set -e
echo "end=$(date -Iseconds) exit=$RC" >> "$LOG/meta.txt"

# ---- 沙箱外代为提交 ----
COMMIT="未提交"
FORBID='^(本子管理器/|data/|review/samples/|review/reviews/.*-审查\.md$)'
[[ "$TASK" != "T-P0-001" ]] && FORBID='^(本子管理器/|data/|review/samples/|review/reviews/.*-审查\.md$|review/specs/|review/tasks/|review/tools/)'
if [[ -s "$MSGFILE" ]]; then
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
    { tr -d '\r' < "$MSGFILE"; printf '\nModel: %s (%s)\nDispatched-By: codex-dispatch.sh\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\n' "$MODEL" "$EFFORT"; } > "$LOG/commit-msg.final.txt"
    G commit -q --author="Codex <codex@localhost>" -F "$(cygpath -w "$LOG/commit-msg.final.txt")"
    COMMIT="已提交 $(G log -1 --format='%h %s') 到 $BRANCH"
  fi
fi
echo "commit=$COMMIT" >> "$LOG/meta.txt"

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
exit "$RC"
