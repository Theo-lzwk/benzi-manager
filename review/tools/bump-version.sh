#!/usr/bin/env bash
# Claude 的工具：统一升版本号（S001 §7）。
# 用法：review/tools/bump-version.sh 0.0.6
# 改动：app/Cargo.toml 的 workspace.package.version、app/ui/package.json、app/src-tauri/tauri.conf.json、
#       各 crate 里对工作区内部 crate 的 `version = "=旧版本"` 引用，然后更新 Cargo.lock 里的工作区包版本。
set -euo pipefail
NEW="${1:?用法: $0 <新版本号>}"
[[ "$NEW" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || { echo "版本号格式不对: $NEW" >&2; exit 2; }
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT/app"
OLD="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
[[ -n "$OLD" ]] || { echo "读不到 app/Cargo.toml 的版本号" >&2; exit 1; }
[[ "$OLD" != "$NEW" ]] || { echo "已经是 $NEW" >&2; exit 1; }
OLD_RE="${OLD//./\\.}"

sed -i "s/^version = \"$OLD_RE\"$/version = \"$NEW\"/" Cargo.toml
sed -i "0,/\"version\": \"$OLD_RE\"/s//\"version\": \"$NEW\"/" ui/package.json src-tauri/tauri.conf.json
find crates src-tauri -name Cargo.toml -not -path '*/target/*' -print0 \
  | xargs -0 sed -i "s/version = \"=$OLD_RE\"/version = \"=$NEW\"/g"
cargo update -w --offline >/dev/null 2>&1 || cargo update -w >/dev/null

echo "版本 $OLD -> $NEW"
# 只检查本项目的版本字段，第三方依赖恰好同版本号（如 image-webp = "=0.2.4"）不算残留。
grep -n "^version = \"$OLD_RE\"$" Cargo.toml && { echo "仍有旧版本号残留" >&2; exit 1; }
grep -n "\"version\": \"$OLD_RE\"" ui/package.json src-tauri/tauri.conf.json && { echo "仍有旧版本号残留" >&2; exit 1; }
grep -rn "path = \"[^\"]*\", version = \"=$OLD_RE\"" crates/*/Cargo.toml src-tauri/Cargo.toml && { echo "仍有旧版本号残留" >&2; exit 1; }
git -C "$ROOT" diff --stat
