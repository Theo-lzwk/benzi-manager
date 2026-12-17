---
编号: T-P2-065
标题: Hitomi 搜索提速、宿主机内存缓存与查找弹窗侧键返回及会话缓存
阶段: P2 · v0.3.2 性能与体验优化（D13.4）
型号: gpt-6.3-astra · 推理档位 medium（自审：gpt-6.2-sol · high）
前置: 规格 S001 D1.14、S003 D13.4 §17.8；从 main（v0.3.1）开分支
可并行: 否
文档版本: D1.0
---

# T-P2-065 · Hitomi 搜索提速、缓存与查找弹窗侧键返回

## 背景
`v0.3.1` 全部验收通过并已打标。用户实机反馈 Hitomi 搜索速度偏慢，且选错候选后按鼠标侧键会直接关闭查找弹窗导致必须重新搜索：
1. **搜索慢的根因**：
   - `app/src-tauri/src/net.rs` 每次 HTTP 请求都重新构造 `reqwest::blocking::Client`，一次 5 词 B-tree 搜索 + 8 条画廊 `.js` 约 45 次请求，等于串行做 45 次完整 TCP+TLS 握手；
   - `Hitomi::search_candidates` 逐词串行遍历 B-tree、逐条串行拉取 `.js`，且 `Throttle::delay` 对每个 464 字节分片都休眠 50 ms；
   - 缺少短时内存缓存：`galleriesindex/version`、高频上层 B-tree 节点与刚搜完拉回的 `galleries/<id>.js` 均未缓存，点进候选做「标签差异预览」还会再次联网重拉同一个 `.js`。
2. **返回与重搜痛点**：
   - `AppFrame.tsx` 的 `dismissLayer()` 在鼠标侧键后退时向顶层 `<dialog>` 派发 `cancel`，当前 `SingleLookup` 的 `Modal.onClose` 直接调用 `close()` 关闭整个弹窗；
   - 关闭并重新打开同一作品的「在线查找」时，上次搜索结果未做会话缓存，被迫二次等待搜索。

## 允许修改的路径
- `app/crates/core/src/plugins/mod.rs`
- `app/crates/core/src/plugins/hitomi.rs`
- `app/crates/core/tests/plugins.rs`
- `app/src-tauri/src/net.rs`
- `app/src-tauri/src/metadata.rs`
- `app/ui/src/features/tags/OnlineLookup.tsx`
- `app/ui/src/features/tags/OnlineLookup.test.tsx`
- `review/reviews/T-P2-065-*`

不改数据库迁移，不改 IPC 契约类型，不改版本号（版本号由总工程师发版前统一升至 `0.3.2`），不新增第三方依赖，所有单测 100% 离线。

## 具体要求

### 1. 插件并发检索签名与 Hitomi 并发加速（`plugins/mod.rs`、`plugins/hitomi.rs`、`metadata.rs`）
- 将 `Plugin::search_candidates` 签名中的 `fetch` 参数由 `&mut dyn FnMut(...)` 升级为 `&(dyn Fn(PluginRequest) -> ResultOf<Vec<u8>> + Sync)`（同步更新 `metadata.rs` 中 `search_with` 的 `send` 为 `impl Fn(...) + Sync`，以及 `plugins.rs` 测试调用点）。
- 在 `Hitomi::search_candidates` 中：
  - 使用 `std::thread::scope` 并发执行：
    1. 最多 5 个关键词的 B-tree 检索 + `.data` 读取（每个词一个 scoped 线程，汇总各词命中结果；遇到网络/超时/取消/解析错误正确传播；同次搜索仍先取一次 `version` 与根节点 `root` 再并发查各词，避免重复拉根节点）；
    2. 排序取前 8 个画廊 ID 后，并发拉取最多 8 条 `galleries/{id}.js`（按原排序顺序组装候选结果，单条 `NotFound` / `ParseFailed` 跳过，致命错误传播）。
  - 严禁使用 `unwrap()` / `expect()` / `panic!`；线程 join 失败按 `PluginError::Network` 安全返回。

### 2. 宿主连接池复用、取消静态分片休眠与短时内存响应缓存（`app/src-tauri/src/net.rs`）
- **Keep-Alive 连接池复用**：
  - 在 `net.rs` 中以 `LazyLock<Mutex<HashMap<(Option<String>, String), Client>>>`（按 `(proxy_url, user_agent)` 键缓存，上限例如 8 个，超出清空重建）复用 `reqwest::blocking::Client`，保留 `https_only(true)`、`no_proxy()`、`redirect(Policy::none())`、`retry(never())` 及单次请求的 `.timeout(Duration::from_secs(config.timeout_secs.into()))`（超时仍在单次请求上生效，不破坏用户动态修改超时秒数）。
- **静态 CDN 限流优化**：
  - `Throttle::delay` 保持 `"eh"`（4 次突发后 5 秒）与 `"chaika"`（500 ms）不变；`"hitomi"`（静态只读 CDN）取消单次分片 50 ms 串行等待（返回 `Duration::ZERO`），让并发检索与拉取真正跑满 Keep-Alive 连接。
- **有界内存响应缓存（仅限 `hitomi` 只读 GET）**：
  - 新增 `ResponseCache`（纯内存，不写盘；支持 `NetGuard` 注入或默认静态实例，方便单测隔离）：
    - 缓存键：`(proxy_url: Option<String>, url: String, range: Option<String>)`（切换代理自动隔离，避免串用旧环境响应）；
    - 仅缓存 `plugin.info().id == "hitomi"` 且 `request.method == Method::Get` 的成功响应（含 `version`、`.index` 分片、`.data` 分片、`galleries/<id>.js`）；
    - TTL：`10 分钟`（600 秒）；容量上限：`1024` 条且总字节数不超过 `8 MiB`，写入前淘汰过期与最旧条目；
    - **安全底线**：读取缓存**必须**放在 `authorize()`（总开关、来源开关、配置校验）、`check_cancel()` 与 HTTPS/`allowed_hosts` 校验**之后**；若用户关闭联网总开关或禁用 Hitomi，即使缓存里已有数据也必须立刻返回 `Disabled` / `SourceDisabled`，绝不绕过授权！
    - 命中缓存直接返回缓存字节，不再发起 HTTP 请求（因此点击搜索出的 Hitomi 候选进入「标签差异预览」时，直接命中刚缓存的 `galleries/<id>.js`，零网络等待）。

### 3. 查找弹窗鼠标侧键 / Esc 逐级返回与单作品会话搜索缓存（`OnlineLookup.tsx`）
- **鼠标侧键 & Esc 逐级返回**：
  - `SingleLookup` 传给 `<Modal>` 的 `onClose` 逻辑改为：
    - 若正在 `importing`，忽略关闭；
    - 若当前处于 `preview`（「标签差异预览」），调用 `setPreview(undefined)` 退回「候选列表」（保留当前搜索结果与滚动/查询状态，不关闭弹窗、不重搜）；
    - 若当前不在 `preview`，再调用 `close()` 关闭弹窗。
  - 注意：`AppFrame.tsx` 收到鼠标侧键后退（`button === 3`）时已通过 `dismissLayer()` 向顶层 `<dialog>` 派发 `cancel` 事件，`<Modal>` 的 `onCancel` 会 `preventDefault()` 并触发 `onClose()`；因此上述改动可同时让**鼠标侧键后退**与 **`Esc` 键**自然实现「预览 → 候选列表 → 关闭弹窗」的两级返回。
  - 弹窗底部的「取消」按钮仍直接关闭弹窗（导入中禁用）。
- **单作品会话搜索缓存**：
  - 在 `OnlineLookup.tsx` 中维护模块级有界内存缓存（最多保留 50 个 `workId`，TTL 15 分钟），结构为 `{ query: string; providers: string[]; result: MetadataSearchResult; at: number }`（并导出测试辅助清理函数以便单测隔离）；
  - 打开 `SingleLookup` 读取完 `workGet` / `pluginsList` 后：
    - 若当前 `workId` 存在未过期缓存，且缓存中的候选/查询对应至少一个当前仍启用的可搜索来源：
      - 恢复 `query`、`selected`（仅保留当前仍启用的来源）与 `result`（过滤掉已被用户停用的来源的候选与错误）；
      - 仍然遵守**打开弹窗不自动发联网请求**；
  - 每次用户点击「搜索」成功后写入/刷新当前 `workId` 的缓存；
  - 用户主动修改搜索词或切换来源复选框时仍按原逻辑清空当前展示结果，准备发起新搜索；
  - 确认导入（`confirmImport`）或屏蔽/取消屏蔽标签不影响回退到候选列表继续查看。

## 测试
1. `app/crates/core/tests/plugins.rs`：适配并发 `fetch` 签名，补充验证多词并发 B-tree 检索与前 8 条画廊拉取按预期排序返回（无数据竞争、单条 404 不影响其余候选）。
2. `app/src-tauri/src/net.rs`：
   - 验证 `hitomi` 响应缓存生效（二次同 URL/Range 请求不重复调用底层 `HostTransport`，例如搜索后立即预览同 `galleries/<id>.js` 仅发 1 次传输）；
   - 验证关闭总开关或停用 `hitomi` 后，即使缓存已热仍返回 `Disabled` / `SourceDisabled`；
   - 验证代理变更时缓存键隔离、容量上限淘汰有效。
3. `app/ui/src/features/tags/OnlineLookup.test.tsx`：
   - 验证处于「标签差异预览」时触发 `<dialog>` `cancel` 事件（鼠标侧键后退 / `Esc` 路径）仅退回候选列表、不关闭弹窗且不重新发搜索请求，再次触发 `cancel` 才关闭弹窗；
   - 验证关闭弹窗后重新打开同一作品的「在线查找」，直接复用上次搜索候选（不自动发起二次 `metadata_search`），而点击「搜索」仍可刷新；
   - 验证停用某来源后重开弹窗不会泄露已停用来源的旧候选。
4. S001 §6 全部六项质量关卡 + `pnpm -C ui build` 通过。

## 验收标准
| # | 标准 |
|---|---|
| 1 | S001 §6 全部六项质量关卡 + `pnpm -C ui build` 通过 |
| 2 | `net.rs` 复用 Keep-Alive 连接池、`hitomi` 取消分片休眠并支持并发 B-tree 检索与画廊拉取，带权限后置校验的有界内存响应缓存（预览免二次拉取） |
| 3 | 查找弹窗在预览态按鼠标侧键后退或 `Esc` 退回候选列表（保留结果），关闭重开同一作品自动恢复会话搜索缓存且不自动联网 |
| 4 | 严守 S001 §3：无真实文件名，无资料库写入，无新增依赖，单测 100% 离线 |

## 交付
按 S001 §9 写 `review/reviews/T-P2-065-r1-交付.md`，提交信息写入调度提示指定的 `commit-msg.txt`。
