---
编号: T-P3-009
阶段: P3（v0.4.2 跨端角色分级、历史去重、Material 视觉统一与桌面端体验精修）
状态: 待派发
前置依赖: T-P3-006（已合入）
分支: task/T-P3-009（基于 preview/v0.4.2，完成后由总工程师 squash 合入 preview/v0.4.2）
参考规格:
  - review/specs/S001-工程规范.md（D1.18 必读）
  - review/specs/S004-v0.4跨端阅读契约.md（D1.1，尤其是第 8 节）
---

# T-P3-009 · 后端双角色分级/PIN 查看/历史去重/受控管理 API 与桌面端 Material 精修

## 1. 任务目标

按 `v0.4.1` 试用反馈与 `S004 D1.1` 契约，在后端与桌面端完成四块升级：
1. **轻量双角色分级（方案 A，预留方案 B 多用户演进位）+ 安全查看/刷新 PIN + 管理员受控远程管理 API**；
2. **阅读历史按作品去重合并**（后端 + 桌面端 + 跨端 API 统一每部作品仅占一条并展示当前页数/总页数）；
3. **全站桌面图标与开关升级为 Google Material Design 风格**（复用共享 `app/ui/src/components/materialIcons.ts` 与细轨道悬浮圆球 Switch）；
4. **桌面端全部 01–03 试用微调**：跨端图标直接变色、快捷浮层防遮挡、打开设置直达跨端区、列表复选框居中缩小、封面选中细框不被遮挡、Ctrl 与多选完全统一、多选图标移至搜索右侧、批量栏配图标与精简文案、归入系列大弹窗+共同标题前缀自动推荐、合集区独立系列分栏、仅显示标题模式、卡片底栏字号缩小、首页最近看过与资料库一致。

## 2. 允许修改的路径

- `app/crates/core/**`
- `app/crates/platform/**`
- `app/crates/server/**`
- `app/crates/ipc/**`
- `app/src-tauri/**`
- `app/ui/src/ipc/**`
- `app/ui/src/components/**`
- `app/ui/src/app/**`
- `app/ui/src/features/**`
- `app/ui/src/styles/**`
- `app/ui/src/state/**`
- `app/ui/src/App.tsx`、`app/ui/src/App.test.tsx`、`app/ui/src/App.css`
- 交付说明：`review/reviews/T-P3-009-r<N>-交付.md`

**严禁修改**：`app/ui/src/mobile/**`（由 `T-P3-010` 独占）、`android/**`（由 `T-P3-011` 独占）、`review/specs/`、`review/tasks/`、`review/tools/`、`本子管理器/`、`data/`、`BENZI_LIBRARY`。

## 3. 核心需求与实现约束

### 3.1 后端：迁移 19（方案 A 双角色 + `user_id` 预留）、PIN 安全查看与受控管理 API
1. **数据库迁移 `0019_remote_roles.sql`**（`version: 19`, `name: "remote_roles"`）：
   - 给 `remote_sessions` 添加 `role TEXT NOT NULL DEFAULT 'admin' CHECK (role IN ('admin', 'reader'))` 与 `user_id INTEGER NOT NULL DEFAULT 1`。
   - 保持现有全部迁移与会话测试通过。
2. **访客模式与 DPAPI PIN 保护**：
   - `remote::Config` 扩展：`guest_enabled: bool`（默认 `false`）、`guest_password_hash: Option<String>`、`pin_protected: Option<String>`、`guest_pin_protected: Option<String>`。
   - 在 `crates/platform` 提供 `protect_secret(plain: &str) -> Result<String, ...>` 与 `unprotect_secret(blob: &str) -> Result<Option<String>, ...>`：
     - Windows 上使用 Win32 DPAPI（`CryptProtectData` / `CryptUnprotectData`，`CRYPTPROTECT_UI_FORBIDDEN`，按当前 Windows 用户加密并 base64 编码，**绝不落盘明文**）；
     - 若需 `windows-sys` feature（如 `Win32_Security_Cryptography`、`Win32_Foundation`），检查 `Cargo.toml` 现有依赖（注意不得触发联网拉新 crate；若现有 `windows-sys` 未启用对应 feature，可在 `crates/platform` 用最小 `extern "system"` FFI 绑定 `crypt32.dll` 的 `CryptProtectData`/`CryptUnprotectData` 与 `kernel32.dll` 的 `LocalFree`，零额外依赖！）。
   - 首次自动生成 PIN、刷新 PIN 或设置新密码时同步更新对应 `pin_protected` / `guest_pin_protected`；新增桌面 IPC `remote_pin_reveal({ role: "admin" | "reader" }) -> { pin: string | null }`（**仅限本地 IPC，绝不暴露到 HTTP API**）。
   - `remote_pin_regenerate` 与 `remote_pairing_create` 支持可选 `role: "admin" | "reader"`（默认 `"admin"`；`"reader"` 仅在 `guest_enabled` 开启时允许；刷新 PIN 即使服务当前未启动也应正常生效并返回 `generatedPin`）。
   - 桌面端禁止将访客密码设为与管理员密码相同（后端校验，冲突返回明确中文错误）。
3. **HTTP 服务端认证与管理员受控接口（`app/crates/server`）**：
   - `POST /api/v1/auth/login`、`POST /api/v1/auth/pair`、`GET /api/v1/auth/me` 均返回 `role`（`"admin" | "reader"`）和 `userId`（`1`）。
   - 登录校验密码时先比对管理员哈希（匹配签发 `admin`），不匹配且 `guest_enabled == true` 时比对访客哈希（匹配签发 `reader`）。
   - 新增接口：
     - `GET /api/v1/library/series?q=&limit=`（已登录可读）：返回 `{ items: [{ seriesId, name, workCount }] }`。
     - `POST /api/v1/works/series`（**仅 `admin`**，`reader` 返回 `403`）：接收 `{ workIds, name, autoOrdinal? }`（`workIds` 1..=200，非空 `name` 1..=128 字符），调用核心 `works::add_series` 逻辑并回调 `notify_work_updated`，返回 `{ seriesId, name, assigned }`。
     - `POST /api/v1/works/trash`（**仅 `admin`**，`reader` 返回 `403`）：接收 `{ workIds }`（1..=100），在 `ServerBackend` 新增 `trash_works(&self, work_ids: &[WorkId]) -> Result<(usize, usize), ErrorCode>`（在 `src-tauri` 复用 `edition_trash` 安全通道将各作品有效版本移入系统回收站，绝不永久删除，绝不泄露物理路径；并通知前端刷新），返回 `{ trashed, failed }`。
   - `GET /api/v1/works/{id}` 补全字段：`addedAt`（ms）与 `lastReadAt`（ms 或 `null`）。
4. **阅读历史按作品去重合并**：
   - 在 `crates/core/src/db/repo/history.rs` 实现按作品去重的分页查询（保留底层 `reading_sessions` 完整会话记录供统计页使用）：每部作品只返回其最新一条阅读记录，包含当前最新 `end_page`、`page_count`、`ended_at`、`session_count`（该作品历史记录条数）；删除单条去重历史时，支持按 `work_id` 清理该作品历史（或保留原 `history_delete` 兼容 `sessionIds` 并新增可选 `workIds`），防止删完一条又冒出同一作品的旧记录。
   - 桌面 IPC `history_list` 与跨端 `GET /api/v1/library/history` 默认返回去重结果（保留现有字段兼容，新增 `sessionCount` 字段）。更新相关 Rust 单元测试与 `bindings.ts`（运行 `cargo run -p benzi-ipc --bin gen-bindings` 或同步更新类型）。

### 3.2 桌面端 UI：Material Design 图标/开关与全部 01–03 精修
1. **统一 Google Material Design Rounded 图标与悬浮圆球开关**：
   - 更新 `app/ui/src/components/Icon.tsx`，全部改从 `materialIcons.ts` 渲染（`viewBox="0 0 24 24"`, `fill="currentColor"`, `stroke="none"`），兼容所有已有图标名并补充 `multiSelect` / `series` / `eye` / `eyeOff` / `save` / `bookmark` / `onlineLookup` / `copy` 等；
   - 升级 `SettingsSwitch`（`SettingsCards.tsx` + `settings.css` / `components.css`）为 Material 细半透明胶囊轨道（约 `34px × 14px`）+ 略高于轨道的悬浮圆球滑块（`20px × 20px`，柔和投影，开启主题高亮色、关闭纯白/浅灰，平滑缓动过渡），并推广至应用内所有开关型切换。
2. **侧栏跨端连接图标与设置（01）**：
   - 左侧栏跨端连接按钮（`RemoteQuickPopover.tsx`）：**取消绿点指示器**，直接用图标颜色表达状态：未开启 → 默认中性灰，运行正常 → 绿色（`#22c55e` / 主题绿），存在 `lastError` 或加载失败 → 黄色/琥珀色（`#f59e0b`）；
   - 优化 `RemoteQuickPopover` 宽度与内部配对地址 `<select>` 选项展示（如缩短标签或允许清晰显示完整「局域网（推荐）· IP:端口」，彻底解决「局域网」被遮挡问题）；
   - 点击快捷浮层「打开完整设置」后，跳转到设置页并自动 `scrollIntoView({ behavior: "smooth", block: "start" })` 定位到「跨端访问」区块（并可短暂高亮提示）；
   - 「跨端访问」设置内：
     - 新增「查看/隐藏当前 PIN」行（调用 `remote_pin_reveal`，默认隐藏为 `••••••`，点击眼睛图标切换明文展示并支持一键复制）；
     - 点击「随机刷新 6 位 PIN」后无论服务启停均**就地**立即展示新 PIN 并给出清晰提示（不再滚在页面顶部看不见，也兼容停止状态刷新）；
     - 新增「只读访客访问」区块：Material 开关启停、独立访客 PIN 查看/刷新/自定义、扫码配对区支持切换「管理员码 / 只读访客码」，已连接设备列表标明角色徽章（「管理员」/「只读访客」）。
3. **资料库多选、批量栏、系列推荐与合集系列分栏（02）**：
   - 列表模式复选框：缩小尺寸（约 `16px × 16px`）并严格垂直水平居中对齐；
   - 封面卡片选中外框：线宽调细（`2px`），改为外层/覆盖层绘制（如 `::after` 覆盖在封面上方或 `outline` 外扩），绝不被封面图遮挡；
   - **`Ctrl+单击` / `Shift+单击` 与多选模式完全统一**：任何方式进入选中态（点多选图标、长按卡片、`Ctrl+单击`、`Shift+单击`、`Ctrl+A`）都展示一致的复选框与选中细框，状态逻辑合并无分叉；
   - 「多选」按钮改为 Material `multiSelect` 图标按钮（带 `title="多选"` 与激活高亮态），统一放到**搜索框右侧**；
   - 底部批量栏（`BatchActions.tsx`）：每个操作按钮配对应 Material 图标，文案统一精简为：`在线查找`、`归入系列`、`加 Tag`、`移除 Tag`、`评分`、`取消`；
   - 「归入系列」弹窗：加宽放大（更宽敞易读），并根据当前选中的作品标题列表**自动计算共同标题前缀/清洗后的推荐系列名**（剥离 `[作者]`/`(社团)`/`[中国翻訳]`/`[DL版]` 及末尾卷号如 `1`/`2`/`第3話`/`上`/`下`），在输入框下方以可点击推荐胶囊列出候选系列名（若只有 1 本则给出清洗后的主标题推荐），点选一键填入；
   - **侧栏「合集」区新增独立「系列」分栏**：在左侧栏合集区域下方（或同级独立折叠组）新增可折叠的「系列」分栏，列出已有系列及本数，单击直接按该系列筛选资料库；
   - 资料库显示选项（`DisplayOptions`）新增 **「仅显示标题」** 开关，开启后封面卡片隐藏底栏（格式/页数/评分），只保留干净封面与标题。
4. **卡片底栏、主页最近看过与历史页（03 + 历史去重）**：
   - 资料库卡片底栏（`.tile-meta`：格式 · 页数 · 爱心评分）字号再小一档（比标题小一档，如 `11px–11.5px`）；
   - 主页「最近看过」（`HomePage.tsx`）卡片底栏与资料库保持完全一致（复用同一底栏结构与交互式快捷爱心评分浮层，同时在合适位置保留简洁的最近阅读时间/进度提示）；
   - 桌面端「阅读历史」（`HistoryPage.tsx`）：每部作品只显示一条（去重后最新记录），清晰显示阅读页数（如 `第 12 / 36 页`）与最近阅读时间。

## 4. 验收命令与测试要求

按 S001 要求补齐/更新 Rust 与 Vitest 测试（覆盖迁移 19、管理员/访客权限 403、DPAPI PIN 保护与揭示、历史去重、共同前缀系列名推荐、多选/Ctrl 统一、批量栏图标文案、跨端图标三态着色、打开设置定位等），全部门禁全绿：
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test -q --workspace`
- `pnpm -C ui lint && pnpm -C ui typecheck && pnpm -C ui test`
- 写 `review/reviews/T-P3-009-r1-交付.md` 并本地提交到 `task/T-P3-009`（不推送、不合并）。
