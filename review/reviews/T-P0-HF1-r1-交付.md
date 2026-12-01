# T-P0-HF1-r1 交付说明
- 型号 / 推理档位：gpt-6.1-terra / medium
- 分支 / 提交：task/T-P0-HF1；提交由调度脚本在运行结束后执行

## 完成内容
- 首次渲染的标题断言使用 `__APP_VERSION__`，IPC 返回后等待并断言测试版本标题；保留目录、可读状态、调用及主题切换断言。

## 验收标准逐条对照
| # | 验收标准 | 结果 | 证据（测试名 / 输出 / 数据） |
|---|---|---|---|
| 1 | 前端 lint、typecheck、test 通过 | 通过 | 三项命令均退出 0；测试 1 项通过 |
| 2 | 临时更改包版本后测试通过并恢复 | 通过 | 临时设为 `8.8.8-check`，测试 1 项通过；已按原字节恢复，git diff 无包文件变更 |
| 3 | 测试文件没有当前版本号字面量 | 通过 | 检查测试文件，标题使用构建常量和独立测试版本 |
| 4 | 只修改允许路径 | 通过 | git status / diff 检查：测试文件及本交付说明 |

## 质量关卡输出
在 `app/` 下执行；PowerShell 禁止执行 `pnpm.ps1`，改用等价的 `pnpm.cmd`。

```text
cargo fmt --all -- --check
（无输出，退出码 0）

cargo clippy --workspace --all-targets -- -D warnings
Blocking waiting for file lock on package cache
（等待期间中止，未完成）

cargo test --workspace
Updating `benzi-mirror` index
（等待期间中止，未完成）

cargo clippy --offline --workspace --all-targets -- -D warnings
error: no matching package named `time-macros` found
location searched: `benzi-mirror` index (which is replacing registry `crates-io`)

cargo test --offline --workspace
error: no matching package named `time-macros` found
location searched: `benzi-mirror` index (which is replacing registry `crates-io`)

pnpm.cmd -C ui lint
Checking formatting...
All matched files use Prettier code style!

pnpm.cmd -C ui typecheck
$ tsc --noEmit

pnpm.cmd -C ui test
Test Files  1 passed (1)
Tests  1 passed (1)
```

## 新增依赖（名称 / 版本 / 许可证 / 用途）
无。

## 偏离任务书之处及原因
无。

## 对规格的疑问
无。

## 已知问题 / 未完成
Cargo 在线检查在更新镜像索引及等待缓存锁时长时间无进展，故中止；离线缓存缺少 `time-macros`，clippy 和 Rust 测试未完成，需在镜像可用且依赖齐全的环境重跑。
