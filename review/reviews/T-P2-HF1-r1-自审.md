# T-P2-HF1-r1 自审
型号 / 推理档位 gpt-6.2-sol / medium

结论 **建议通过**。合并后 Windows CI 待验证。

## 验收标准

| # | 标准 | 结果 | 证据 |
| --- | --- | --- | --- |
| 1 | S001 §6 全部质量关卡通过 | 通过 | 本轮六项关卡均退出 0，见下。 |
| 2 | 专项验证通过，交付说明记录原因分析 | 通过 | `page_probe_reports_image_and_resolution_errors_through_ipc` 复跑 20/20 次通过，耗时 0.09–5.45 秒。IPC 整组单线程 30/30 项通过。交付说明 `review/reviews/T-P2-HF1-r1-交付.md:16` 记录旧时限下调度器就绪约 20–21 毫秒，扫描回队列约 1.02–5.07 秒，分别对应 `app/src-tauri/src/ipc/tests.rs:895` 和 `app/src-tauri/src/ipc/tests.rs:960`。 |
| 3 | 合并后 CI 通过 | 待验证 | `.github/workflows/ci.yml:51` 在 Windows 运行工作区测试。 |

本轮提交只涉及任务允许的 IPC 测试和交付说明，依赖变更为零。测试使用临时目录和合成夹具，覆盖 Windows 超 260 个 UTF-16 码元的非 ASCII 路径、图片错误和根目录缺失（`app/src-tauri/src/ipc/tests.rs:847`）。修改处的 `unwrap` 适用 S001 §5 测试例外。超时上限为 30 秒，轮询间隔仍为 20 毫秒，四处正向接收等待使用同一上限，两处 325 毫秒用于断言观察窗口内没有额外通知。应用测试无跳过，工作区已有的 4 处忽略分别用于 3 项性能测试和 1 项显式只读资料库验证。

## 发现的问题

| # | 严重度 | 位置 | 描述 | 处理 |
| --- | --- | --- | --- | --- |
| 1 | 小问题 | `app/src-tauri/src/ipc/tests.rs:350` | 多个后台等待失败时原本都指向同一个辅助函数断言。 | 已修复。添加 `#[track_caller]`，使失败位置指向具体等待调用。 |
| 2 | 建议 | `app/src-tauri/src/jobs.rs:168`、`app/crates/core/src/jobs/dispatch.rs:518` | 全量和增量扫描共用扫描锁。锁竞争可将在线卷的扫描任务暂记为 `LibraryOffline`，并按延后 1 秒回队列处理。作者计时记录支持这一延迟来源，原 CI 超时的具体等待阶段仍未确认。 | 未修复。区分争锁和离线涉及产品状态语义，超出测试热修范围。 |

## 质量关卡

- `cargo fmt --all -- --check` 通过，退出 0，无输出。
- `cargo clippy --workspace --all-targets -- -D warnings` 通过，退出 0，`Finished dev profile`。
- `cargo test -q --workspace` 通过，退出 0，应用测试 56 项通过、0 失败、0 忽略。
- `pnpm.cmd -C ui lint` 通过，退出 0，`All matched files use Prettier code style!`。
- `pnpm.cmd -C ui typecheck` 通过，退出 0，`tsc --noEmit`。
- `pnpm.cmd -C ui test` 通过，退出 0，15 个测试文件、174 项测试通过。
- `cargo test -q -p benzi-manager --bin benzi-manager page_probe` 连续 20 次通过，每次 1 项通过、0 失败、0 忽略。
- `cargo test -q -p benzi-manager --bin benzi-manager 'ipc::tests::' -- --test-threads=1` 通过，退出 0，30 项通过、0 失败、0 忽略，9.58 秒。

## 请总工程师重点看

- `.github/workflows/ci.yml:51` — 合并后核对 Windows CI。若再次超时，按断言位置区分 `app/src-tauri/src/ipc/tests.rs:895` 的调度器就绪与 `app/src-tauri/src/ipc/tests.rs:960` 的扫描回队列。
- `app/crates/core/src/jobs/dispatch.rs:518` — 确认是否另开产品任务，区分扫描争锁与卷离线。
