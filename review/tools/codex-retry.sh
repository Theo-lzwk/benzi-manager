#!/usr/bin/env bash
# 兼容原派单入口，统一使用恢复时间加三分钟与同阶段续派。
exec "$BASH" "$(dirname "$0")/codex-auto-retry.sh" "$@"
