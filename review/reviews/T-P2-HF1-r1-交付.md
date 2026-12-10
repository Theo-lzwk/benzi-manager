# T-P2-HF1-r1 交付说明

- 型号 / 推理档位：gpt-6.2-sol / medium
- 分支 / 提交：`task/T-P2-HF1`，本轮提交由调度脚本在运行结束后创建。

## 完成内容

- `wait_for` 的后台等待上限由 8 秒增至 30 秒，轮询间隔仍为 20 毫秒。
- 四处等待后台事件或频道关闭的 `recv_timeout` 由 5 秒增至 30 秒，共用 `BACKGROUND_TIMEOUT`。其中两处等待卷监控启动失败的通知及关闭后的频道断开，一处等待批量命令发出的库变更通知，一处等待复制清单启动后的就绪通知。这些结果依赖独立后台线程调度，提前收到结果即可结束等待。
- 两处 325 毫秒用于观察批量操作后是否有意外通知，覆盖库变更事件的 100 毫秒合并窗口，仍沿用原来的观察时长。

### 原因分析

在本机 Windows 上以旧时限做临时计时，用合成夹具运行 `page_probe_reports_image_and_resolution_errors_through_ipc`。单独运行的测量见下表。

| 阶段 | 实测耗时 | 等待内容 |
| --- | ---: | --- |
| 准备合成长路径和图片样本 | 约 4–6 毫秒 | 同步文件操作 |
| 准备数据库和模拟 IPC 应用 | 约 28–214 毫秒 | 同步初始化 |
| `start` 至调度器就绪 | 约 20–21 毫秒 | 监控卷、准备任务和启动调度器 |
| 调度器就绪后执行读页、移走根目录和检查错误 | 约 9–11 毫秒 | 全量扫描提交前的同步操作 |
| 提交全量扫描至观察到回队列 | 约 1.02–5.07 秒 | `Queued`、`RootMissing`、`attempts == 0` |

启动时，卷监控发现原根目录可用，可以提交增量补查。队列跟踪捕获到 `scan_incremental` 和 `scan_full` 同时存在，模拟卷仍在线时，全量扫描先以 `LibraryOffline` 回队列，`not_before` 随重试约每秒递增，随后达到预期的 `RootMissing`。这与 `jobs.rs` 中全量和增量扫描共享 `scan_gate`、争锁失败返回 `JobOutcome::Requeue`，以及 `dispatch.rs` 将该结果记为 `LibraryOffline` 并延后 1 秒重试的实现相符。受限到两个逻辑 CPU 的一次并行 IPC 对照中，旧时限下 30 项通过，两处后台等待分别约 23 和 22 毫秒，说明扫描竞争具有时序敏感性。本机未复现原 CI 的 8 秒失败。

`v0.2.9` 已包含长路径样本和 T-P2-010 的封面线程限制。全量扫描使用卷的 I/O 资源，封面上限只限制 `Cover` 类型，且本例的读页和长路径操作只占毫秒量级。从 `v0.2.9` 到 `v0.2.12`，目标用例、调度、扫描及卷监控代码均无直接改动，IPC 测试组新增了系列建议和目录展开预判两项，并行组负载可能不同。现有证据定位了全量扫描等待中的可变延迟，无法确认原 CI 失败对应的具体一轮重试或版本回归。临时计时和队列跟踪已移除。

## 验收标准逐条对照

| # | 验收标准 | 结果 | 证据（测试名 / 输出 / 数据） |
| --- | --- | --- | --- |
| 1 | S001 §6 全部质量关卡通过 | 通过 | 六项检查均为退出码 0，见下方命令输出。 |
| 2 | 专项验证通过并记录原因分析 | 通过 | `page_probe` 连续 20/20 次通过，单次 0.18–2.11 秒。IPC 整组 `--test-threads=1` 为 30 通过、0 失败，11.55 秒。 |
| 3 | 合并后 CI 通过 | 待验证 | 合并后由总工程师核对 CI 结果。 |

## 质量关卡输出

| 命令（在 `app/` 下执行） | 输出摘要 |
| --- | --- |
| `cargo fmt --all -- --check` | 无输出，退出码 0。 |
| `cargo clippy --workspace --all-targets -- -D warnings` | `Finished dev profile [unoptimized + debuginfo] target(s) in 1m 48s`，退出码 0。 |
| `cargo test -q --workspace` | 退出码 0。应用测试二进制摘要为 `test result: ok. 56 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.05s`。末尾文档测试为 `test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s`。 |
| `pnpm.cmd -C ui lint` | `Checking formatting...`，`All matched files use Prettier code style!`，退出码 0。 |
| `pnpm.cmd -C ui typecheck` | `$ tsc --noEmit`，退出码 0。 |
| `pnpm.cmd -C ui test` | `Test Files  15 passed (15)`，`Tests  174 passed (174)`，`Duration  14.06s`，退出码 0。 |
| `cargo test -q -p benzi-manager --bin benzi-manager page_probe`（连续 20 次） | 最后一轮 `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 55 filtered out; finished in 0.18s`。20 轮退出码均为 0。 |
| `cargo test -q -p benzi-manager --bin benzi-manager 'ipc::tests::' -- --test-threads=1` | `test result: ok. 30 passed; 0 failed; 0 ignored; 0 measured; 26 filtered out; finished in 11.55s`，退出码 0。 |

本机 PowerShell 禁止执行 `pnpm.ps1`，前端关卡通过同一 pnpm 安装提供的 `pnpm.cmd` 运行。

## 新增依赖（名称 / 版本 / 许可证 / 用途）

无。

## 偏离任务书之处及原因

无。

## 对规格的疑问

无。

## 已知问题 / 未完成

- 卷在线时，扫描锁竞争仍可能在任务记录中短暂显示 `LibraryOffline`。本机跟踪的任务均在重试后到达预期状态。若需区分争锁和卷离线，可另开产品任务。
- 原 CI 的 8 秒超时在本机未复现，合并后 CI 结果待验证。
