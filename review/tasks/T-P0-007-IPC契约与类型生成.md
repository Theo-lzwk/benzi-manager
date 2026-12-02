---
编号: T-P0-007
标题: IPC 契约 crate 与 TypeScript 类型生成
阶段: P0
型号: GPT-6.2 Sol · 推理档位 中（自审：GPT-6.2 Astra · 高）
前置: T-P0-002、T-P0-HF1 已合并；规格 S002 D1.0
可并行: 可以和 T-P0-006、T-P1-001 同时进行（不改 benzi-core；Cargo.lock / app/Cargo.toml 的冲突由总工程师合并时处理）
文档版本: D1.0
---

# T-P0-007 · IPC 契约 crate 与 TypeScript 类型生成

## 背景
- 规格：**S002 第 3、4、5、6、9.1 节**（必读）。
- 目标：IPC 的全部类型只在 Rust 里定义一次，自动生成 TypeScript 绑定；界面从此只能从生成的文件导入（S001 §5）。
- 现在 `app/ui/src/App.tsx` 里手写了 `AppInfo` 接口，字段是 snake_case；`benzi-core::config::AppInfo` 直接被序列化给界面。本任务改成走契约 crate 的 DTO，字段改为 camelCase。

## 允许修改的路径
- 新建 `app/crates/ipc/**`（包名 `benzi-ipc`）
- `app/Cargo.toml`（只加 workspace 成员）、`app/Cargo.lock`
- `app/src-tauri/**`
- `app/ui/src/**`、`app/ui/eslint.config.mjs`、`app/ui/.prettierignore`、`app/ui/package.json`（只能加 scripts，不加依赖）
- `review/reviews/T-P0-007-*`

不改 `app/crates/core/**`（T-P0-006 正在改）。

## 具体要求

### 1. `benzi-ipc` crate
- 依赖只有 `serde`（derive）、`serde_json`、`ts-rs`、`thiserror`（确切版本）。不依赖 Tauri、不依赖 `benzi-core`。
- 定义 S002 §3.4 的**全部**类型、§4 的全部事件载荷、§6.1 的 `IpcError` 和 `ErrorCode`。字段名、可空性、枚举取值和 S002 完全一致：
  - `#[serde(rename_all = "camelCase")]`（结构体）/ `#[serde(rename_all = "snake_case")]`（枚举）；
  - 不使用 `skip_serializing_if`；
  - id 用 newtype（`WorkId(i64)` 等，`#[serde(transparent)]`），TS 侧导出为 `type WorkId = number`；
  - 所有 `i64` / `u64` 在 TS 里是 `number`，禁止 `bigint`；
  - `JobsSummary.queued` 是长度 4 的元组，`Settings.heartRatings` 是长度 3 的元组。
- `IpcError` 提供构造函数（`IpcError::new(code, message)`、`.with_detail(..)`），`retryable` 由 `code` 推出（S002 §6.1）。
- **命令表**：一个静态列表，每项包含命令名（snake_case）、参数类型（可选）、返回类型；覆盖 S002 §3.2 的全部 22 个命令。**事件表**：S002 §4 的 6 个事件名和载荷类型。实现方式自选（声明宏、`const` 数组 + `ts-rs` 的 `TS::name()` 等），但命令名和类型只能写一处。
- 二进制 `gen-bindings`：生成 `app/ui/src/ipc/bindings.ts`，内容依次是：
  1. 文件头注释：自动生成、勿手改、生成命令；
  2. 全部类型（`export type` / `export interface`）；
  3. `export const commands = { appInfo: (): Promise<AppInfo> => call("app_info"), rootsAdd: (args: AddRootArgs): Promise<RootDto> => call("roots_add", { args }), … }`；
  4. `export const EVENTS = { scanProgress: "scan:progress", … } as const` 和一个事件名 → 载荷类型的映射类型（`EventPayloads`），以及 `export function onEvent<K extends keyof EventPayloads>(name: K, handler: (payload: EventPayloads[K]) => void): Promise<() => void>`（内部调用 runtime.ts 的 `listenRaw`）。
  - 输出必须确定（多次运行逐字节相同，类型按名字排序）。
- 测试：
  - `bindings_up_to_date`：在内存中生成，与仓库里的 `bindings.ts` 逐字节比较，不一致时失败并提示命令（S002 §5）。
  - 每个 DTO 至少一个 `serde_json` 往返测试，核对 camelCase 字段名、`null`、枚举字符串；`IpcError` 的序列化形状。
  - 命令表没有重名，事件表没有重名，命令名都是 snake_case。

### 2. `src-tauri`
- 依赖 `benzi-ipc`。`app_info` 返回 `benzi_ipc::AppInfo`（从 `benzi_core::config::AppInfo` 转换；`schemaVersion` 暂填 `0`，T-P1-006 接上数据库后再填实际值）。
- 其余 21 个命令全部注册为**占位实现**：签名和 S002 一致（参数名 `args`），直接返回 `Err(IpcError::new(ErrorCode::NotImplemented, "此功能尚未实现"))`。耗时命令标 `async`。
- 测试（S002 §5「防止漏注册」）：用 `tauri::test` 的模拟运行时（`tauri` 的 `test` 特性，只加在 `[dev-dependencies]`），对命令表里的每个命令发一次调用（参数用各类型的默认值或最小合法值），断言返回的不是「命令不存在」类错误；`app_info` 断言能返回正确形状。
- CSP：按 S002 §9.1 在 `img-src` 里加上 `http://benzi.localhost benzi:`（`csp` 和 `devCsp` 都改）。协议本身由 T-P1-004 实现，本任务不注册协议。

### 3. 界面
- `src/ipc/bindings.ts`（生成）、`src/ipc/runtime.ts`、`src/ipc/protocol.ts`、`src/ipc/index.ts`（S002 §5）：
  - `runtime.ts`：`call<T>(cmd, payload?)` 调用 `invoke`，把任何拒绝规范成 `IpcError`（拒绝值已经是 `IpcError` 形状就原样返回，否则包成 `{ code: "internal", message: "未知错误", detail: String(e), retryable: false }`）；`isIpcError(e)` 类型守卫；`listenRaw(name, handler)`。
  - `protocol.ts`：`coverUrl(editionId, rev)`、`pageUrl(editionId, index, rev)`，Windows 用 `http://benzi.localhost/`，其他平台 `benzi://localhost/`（S002 §9.1）；参数校验（id 是非负整数，rev 是 1–32 位小写十六进制，否则抛错）。
- `App.tsx` 改为通过 `commands.appInfo()` 取数据，使用生成的 `AppInfo`（camelCase）；界面行为不变（显示版本、数据目录、资料库状态、主题切换）。
- ESLint：`no-restricted-imports` 禁止 `src/ipc/` 以外导入 `@tauri-apps/api/core`、`@tauri-apps/api/event`；`bindings.ts` 加入 ESLint 忽略和 `.prettierignore`。
- `package.json` 可以加脚本 `"gen:ipc": "cd .. && cargo run -p benzi-ipc --bin gen-bindings"`。
- 测试（vitest + `@tauri-apps/api/mocks`）：`App.test.tsx` 改用 `mockIPC` 返回生成类型的数据；`runtime.ts` 的错误规范化（IpcError 原样、字符串、Error 对象）；`protocol.ts` 的 URL 和非法参数；ESLint 限制本身不需要测试，但交付说明里贴一次「在 `src/App.tsx` 临时导入 `@tauri-apps/api/core` 时 lint 报错」的输出（贴完恢复）。

## 验收标准
| # | 标准 |
|---|---|
| 1 | S001 §6 的全部质量关卡通过（含 `pnpm -C ui lint / typecheck / test`）；`cargo build -p benzi-manager` 通过 |
| 2 | `bindings.ts` 由生成器产出、提交、可复现；`bindings_up_to_date` 测试存在且在改动 DTO 不重新生成时会失败（交付说明贴一次失败输出） |
| 3 | S002 §3.4 / §4 / §6.1 的全部类型、22 个命令、6 个事件都在 `bindings.ts` 里，字段名和可空性一致；没有 `bigint` |
| 4 | 21 个占位命令已注册，有测试证明；`app_info` 正常工作，界面显示与改动前一致 |
| 5 | `src/ipc/` 以外没有导入 `@tauri-apps/api/core` / `event`，ESLint 规则生效；界面没有手写的 IPC 类型 |
| 6 | 新增依赖（`ts-rs` 等）许可证符合 S001 §4 并列出；没有写入资料库，没有真实文件名 |
