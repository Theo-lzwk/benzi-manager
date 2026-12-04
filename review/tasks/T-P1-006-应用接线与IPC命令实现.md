---
编号: T-P1-006
标题: 应用接线：启动流程、IPC 命令实现、事件、协议注册
阶段: P1
型号: GPT-6.2 Sol · 推理档位 超高（自审：GPT-6.2 Sol · 高）
前置: T-P0-007、T-P1-002、T-P1-003、T-P1-004、T-P1-005 已合并；规格 S002
可并行: 可以和 T-P1-007（界面，用模拟数据）同时进行
文档版本: D1.5
---

# T-P1-006 · 应用接线与 IPC 命令实现

## 背景
- 前面的任务分别做好了数据库（T-P0-006）、IPC 契约和占位命令（T-P0-007）、卷识别（T-P1-001）、扫描器（T-P1-002）、调度器（T-P1-003）、缩略图与协议处理（T-P1-004）、监控与卷监视器（T-P1-005）。本任务在 `src-tauri` 里把它们组装起来，把 21 个占位命令换成真实实现。
- 启动流程（R002 4.1）：打开数据库（约 50 ms）→ **立即显示界面** → 后台：卷检查 → 每个在线根目录排队一次增量检查 → 挂上监控。界面不等任何扫描。
- 规格：**S002 全部章节**（重点 §3、§4、§6、§8、§9）。

## 允许修改的路径
- `app/src-tauri/**`（含 `tauri.conf.json`、`capabilities/`）
- `app/crates/core/**`：只允许为查询（`library_query` / 卡片 / 详情 / 标签列表）**新增** repo 函数和查询模块 `app/crates/core/src/query/**`，以及修正接线中发现的明显缺陷（交付说明逐条列出）
- `app/crates/ipc/**`：只允许修正与 S002 不一致的地方（交付说明列出），不得改类型形状
- `app/ui/src/ipc/**`（只有在重新生成 `bindings.ts` 时）、`app/Cargo.lock`
- （D1.5，第 1 轮审查）`app/crates/ipc/**`：允许按 S002 D1.5 增加 `ServicesStatus`、`AppInfo.services` 和事件 `app:services`。`app/crates/core/src/thumbs/jobs.rs`：只允许把封面任务的资源改为 `io:<卷>` 并调整入队参数。
- `review/reviews/T-P1-006-*`

不改界面页面（T-P1-007）。

## 具体要求

### 1. 应用状态与启动
- `AppState`：`LibraryDb`、`ThumbsDb`、`Scheduler`、`VolumeMonitor`、各根目录的 `RootWatcher`、事件发射器。`setup` 里**同步**完成：读配置 → 打开两个数据库（迁移）→ 创建窗口；其余（卷监视器、调度器、增量检查、监控）放到后台线程启动，失败只记日志并通过事件 / `app_info` 体现，不阻止窗口出现。
- 数据库打不开（`db_too_new`、`migration_failed`）时：窗口照常打开，`app_info` 正常，其他命令返回对应错误，界面能显示原因（T-P1-007 负责显示）。
- `AppInfo.schemaVersion` 填真实的 `user_version`。
- 注册调度器处理器：`scan_full` / `scan_incremental`（调用 T-P1-002 的 `run_scan`，资源 `io:<卷>`，扫描线程数按 S002 §1.5）、`verify`、`fingerprint`、`cover`、`thumbs_gc`。`apply_folder_rules` 由 T-P1-008 实现，本任务注册一个返回 `Done` 的空处理器并标 TODO（T-P1-008）。
- 扫描结束后：为新增 / 指纹变化的版本排队封面任务（优先级 3）；发 `scan:finished` 和 `library:changed`。
- 监控的 `WatchBatch` → 排队 `scan_incremental`（带 `subtree`，优先级 2）；卷上线 → 重挂监控 + 排队增量检查；卷离线 → 停监控、`scheduler.wake()`。
  - （D1.4，T-P1-005 第 4 轮审查）`WatchBatch` 有三种：目录批次 → 按上面排队；`Overflow` → 排队整个根目录的增量检查（不带 `subtree`），监控继续；`Terminated` → 同样排队一次全根检查，监控已经退出，需要重挂。
  - **重挂由本任务负责，不能只等卷上线事件**：根目录短暂不可访问又在两次卷轮询之间恢复时，卷监视器看不到变化，不会发上线事件。规定：收到 `Terminated` 后，立即检查根目录能否列出。能 → 马上重挂监控，并排队一次全根检查；不能 → 每 30 秒检查一次，直到能列出后重挂，或者卷离线事件到来时停止重试。卷上线事件到来时照常重挂；已经挂着的不要重复挂。
  - 重试用调度器或一个轻量定时器都可以，但应用退出、删除根目录时要能立即取消。
  - 测试：用可注入的监控工厂，模拟「`Terminated` 后根目录立即可用」和「前两次检查不可用、第三次可用」两种情况，断言最终只挂着一个监控，并各排了一次全根检查。
- 退出时：`scheduler.shutdown(2 s)`、停止监控和卷监视器。
- 选择文件夹对话框：注册 `tauri-plugin-dialog`（Rust 侧，确切版本，许可证 MIT / Apache-2.0），capability 只开 `dialog:allow-open`。界面通过 `src/ipc/dialog.ts` 调用（T-P1-007 编写，内部 `invoke("plugin:dialog|open", { options: { directory: true, multiple: false } })`），不新增 npm 依赖（沙箱里装不了 npm 包）。
- 启动性能（审查人在沙箱外用 2.5 万本的库测）：从进程启动到 `app_info` 和首个 `library_query` 返回 < 1 秒（R002 第 5 节：冷启动到封面墙可操作 < 1.5 秒）。

### 2. 命令实现（S002 §3.2 的 21 个）
- 全部按 S002 §3 的类型和校验规则实现，错误按 §6 在**一个地方**从核心错误转换。耗时命令 `async` + `spawn_blocking`（或等效）。
- `library_query`：P1 用 SQL 实现（P2 换成位图索引）。`text` 对 `works.title_norm` 做子串匹配（输入同样 NFKC + 小写）；`includeTags` 全部包含、`excludeTags` 全部排除；`ratingMin`；`rootId`；`status`（`ok` = 数据库状态 ok，且离线卷上的作品也算 ok，展示时再标 offline）；排序 `added` / `title`（`title_norm`）/ `rating`（空值最后）/ `last_read`（`progress.updated_at`，空值最后）/ `page_count` / `random`（`randomSeed` 决定，同一种子结果稳定）。目标：2.5 万本 < 50 ms（任意组合）。
- `library_cards`：一次最多 200 个，超过 → `invalid_argument`；`status` 为 `offline` 当且仅当所在卷离线；`coverRev` 按 S002 §2.1；`tags` 最多 8 个（手动优先，其次按命名空间顺序）。目标：200 张卡片 < 20 ms。
- `work_set_rating`：校验 0–10、步长 0.5；写 `rating_source = 'manual'`。
- `work_add_tag` / `work_remove_tag`：按 S002 §3.2（手动来源、否决表）。完成后发 `library:changed`（`updated`）。
- `edition_open`：卷离线 → `library_offline`；文件不存在 → `not_found`（同时把版本标为 missing 并发 `library:changed`）；成功后调用 `scheduler.set_reader_active(true)`，并在最后一次 `edition_open` / `progress_set` 之后 30 秒没有新调用时自动恢复（S002 §1.5 阅读让路）。
- `covers_set_viewport` → `scheduler.set_visible("cover", ids)`。
- `roots_add` 按 S002 §3.3；`roots_remove` 先停监控、取消该根目录的任务，再级联删除（并排队 `thumbs_gc`）。
  - 运行中的任务：`roots_remove` 通过调度器取消该根目录 `running` 的任务（排队中的已由 `roots::delete` 在同一事务里取消）。
  - **重启窗口**（T-P0-006 r2 自审问题 4）：删根事务已提交、运行中任务还没取消时程序退出，启动恢复会把它重新排队。处理函数开始前必须核对目标根目录 / 版本仍存在，不存在则把任务置为 `cancelled`（不算失败、不重试）。测试：伪造一条指向不存在根目录的 `running` 任务，启动恢复后它最终为 `cancelled`。
- **单实例**（T-P1-003 r1 自审问题 7）：启动时独占打开数据目录下的锁文件 `benzi.lock`（Windows 共享模式不允许其他进程写），拿不到锁说明已有实例在用同一数据目录：把已有窗口调到前台（`tauri-plugin-single-instance`，许可证需符合 S001 §4）后退出，绝不同时打开同一个库。测试：同一数据目录第二次获取锁失败。
- 数据目录校验（T-P0-006 r1 审查问题 2）：启动时 `BENZI_DATA_DIR` 与资料库任一根目录重叠（互相包含）时拒绝启动并给出明确错误，绝不在资料库里建库。
- `settings_get` / `settings_set` 按 S002 §1.7，设置变化即时生效（线程数、静默时间、封面参数——封面参数变化导致 `rev` 全部变化，界面会自动重新请求）。
- `folders_list`、`folder_rule_set`：本任务返回 `not_implemented`（T-P1-008 实现）。

### 3. 事件（S002 §4）
- 一个事件中心负责节流 / 合并：`scan:progress` ≤ 4 次/秒/扫描；`library:changed` 合并 250 ms、超过 1,000 个 id 发 `reset`；`thumb:ready` 合并 100 ms；`jobs:summary` ≤ 1 次/秒且只在变化时；`volume:changed` 即时。
- 合并逻辑写成不依赖 Tauri 的纯 Rust 组件并单独测试（用假时钟或可注入的时间）。

### 4. 协议
- 用 `register_asynchronous_uri_scheme_protocol` 注册 `benzi`，处理函数在后台线程调用 T-P1-004 的 `protocol::parse` / `handle`；`ProtocolContext` 用真实组件实现（封面等待用 `scheduler.enqueue_and_wait`）。
- 不得在主线程上做文件或数据库操作。

### 5. 一致性测试
- 核心的 `ErrorCode` 和 `benzi-ipc` 的 `ErrorCode` 一一对应（逐个变体比较字符串）。
- T-P0-007 的「防止漏注册」测试继续通过；另外对每个已实现的命令，用模拟运行时 + 临时数据目录调用一次，断言返回形状正确（至少：`roots_add`（临时目录作为根）→ 扫描完成 → `library_query` 有结果 → `library_cards` → `work_set_rating` → `work_add_tag` → `work_get` → `edition_open` → `progress_set`）。
- `bindings.ts` 如有变化必须重新生成并提交（`bindings_up_to_date` 测试）。

### 6. 命令行
`benzi query-bench --db <library.db 路径>`：对已有数据库跑 `library_query` 的若干组合和 `library_cards`，输出 p50 / p95。审查人用真实库扫描出的数据库和合成 2.5 万本的数据库各跑一次。

## 验收标准
| # | 标准 |
|---|---|
| 1 | S001 §6 的全部质量关卡通过；`cargo build -p benzi-manager` 和 `pnpm -C ui build` 通过 |
| 2 | 21 个命令中除 `folders_list` / `folder_rule_set` 外全部实现，第 5 节的端到端测试通过 |
| 3 | 启动不等待扫描；数据库打不开时窗口仍能打开并能显示原因 |
| 4 | 事件节流 / 合并有单元测试 |
| 5 | 协议处理不在主线程；`ProtocolContext` 真实实现有测试（临时库 + 临时图片） |
| 6 | 审查人实测：2.5 万本 `library_query` < 50 ms、200 张卡片 < 20 ms、启动到首个查询 < 1 秒 |
| 7 | 没有写入资料库；没有真实文件名；新增依赖许可证符合 S001 §4 |
