# 任务书：T-P3-001 · 独立跨端 HTTP 服务（`crates/server`）与桌面「设置 → 跨端访问」

- **前置阅读**：
  1. `review/specs/S001-工程规范.md`（尤其第 3 节铁律、D1.15～D1.17）
  2. `review/specs/S004-v0.4跨端阅读契约.md`（第 1～5 节）
- **分支与工作目录**：`task/T-P3-001`（独立 worktree）
- **改动范围（`-S`）**：`all`（涉及 Rust 与桌面前端设置页）
- **范围约束**：
  - **不更新版本号**（保持 `0.3.4` 不变，发版前由总工程师统一升级到 `0.4.0`）。
  - **依赖已预锁定**：`app/crates/server/Cargo.toml` 及 `app/Cargo.lock` 已由总工程师预先配置并拉取全部所需 Rust 依赖（`axum`、`pbkdf2`、`hmac`、`subtle`、`if-addrs`、`qrcode`、`tokio`、`tower`、`tower-http`、`sha2`、`base64`、`getrandom`、`http`、`bytes`、`percent-encoding` 等），**本任务不新增任何外部 Rust 或 npm 依赖**。
  - **严格解耦**：`app/crates/server` 绝不依赖 `tauri` 或任何 GUI crate。
  - **安全红线**（S001 §3.8 & S004 §1.2）：
    - `BENZI_LIBRARY` 绝对只读；
    - 服务默认关闭（`remote.enabled = false`）；
    - HTTP API 绝不暴露删版本/回收站、删广告页、改根目录、改设置、备份恢复，绝不在任何 JSON 响应或错误文本中返回宿主机绝对路径或 `rel_path`；
    - 移动端片假名注音接口只读查询内置词典与本地 `gloss_cache`，严禁触发外网请求。
  - **仅允许修改以下路径（及相关单元测试）**：
    - `app/crates/core/migrations/library/0017_remote_sessions.sql`（新建）
    - `app/crates/core/src/db/migrate.rs`
    - `app/crates/core/src/db/repo/mod.rs`
    - `app/crates/core/src/db/repo/remote.rs`（新建）
    - `app/crates/core/src/db/repo/editions.rs`（仅在 `CardFields` 透出 `work_kind` 或提供读 `works.kind` 辅助）
    - `app/crates/core/src/query/mod.rs`（`WorkDetail` 透出 `kind`）
    - `app/crates/core/src/thumbs/render.rs`、`app/crates/core/src/thumbs/mod.rs`（公开自适应 WebP 转码函数 `render_page_webp`）
    - `app/crates/server/build.rs`
    - `app/crates/server/src/**`（实现完整独立 HTTP 服务与测试）
    - `app/crates/ipc/src/contract.rs`
    - `app/crates/ipc/src/dto.rs`
    - `app/src-tauri/Cargo.toml`（已声明 `benzi-server` 依赖，如无需改动可不动）
    - `app/src-tauri/src/main.rs`
    - `app/src-tauri/src/state.rs`
    - `app/src-tauri/src/ipc.rs`
    - `app/src-tauri/src/ipc/tests.rs`
    - `app/src-tauri/src/remote.rs`（新建，桌面端托管 `benzi-server` 与 IPC 命令实现）
    - `app/ui/src/ipc/bindings.ts`（通过 `pnpm -C ui gen:ipc` 生成）
    - `app/ui/src/mocks/libraryMock.ts`
    - `app/ui/src/components/Icon.tsx`（新增 `info` 圆圈感叹号/信息图标，以及按需新增 `qrcode` / `phone` / `copy` 图标）
    - `app/ui/src/app/RemoteSettingsGroup.tsx`（新建）
    - `app/ui/src/app/RemoteSettingsGroup.test.tsx`（新建）
    - `app/ui/src/app/SettingsPage.tsx`
    - `app/ui/src/app/SettingsPage.test.tsx`
    - `app/ui/src/app/settings.css`
  - 不修改 `review/specs/`、`review/tasks/`、`review/tools/`、`README.md`，不碰 `BENZI_LIBRARY` 与 `本子管理器/`。

---

## 具体要求

### 1. Core 层扩展（`benzi-core`）
1. **数据库迁移 `0017_remote_sessions.sql`**：
   - 按 S004 §2.3 创建 `remote_sessions` 表与 `remote_sessions_expires` 索引；
   - 在 `migrate.rs` 的 `LIBRARY_MIGRATIONS` 注册 `version: 17, name: "remote_sessions"`，保证旧库平滑升级且所有迁移校验测试通过。
2. **远程配置与会话仓库（`db/repo/remote.rs`）**：
   - 读写 `settings` 表中 S004 §2.4 定义的 7 个 `remote.*` 键（`enabled`, `bind_mode`, `port`, `external_url`, `trust_proxy`, `server_name`, `password_hash`），严格校验端口范围 `1024..=65535`、`external_url` 仅允许 `http://` / `https://` 且去除末尾 `/`、`server_name` 长度 `1..=64`。
   - 提供 `remote_sessions` 的增（存 32 字节 `token_hash`）、按哈希查（过滤已过期）、节流更新 `last_seen_at`、列出活跃会话、按 ID 注销、全部注销及过期清理。
3. **作品媒体类型透出（`editions.rs` + `query/mod.rs`）**：
   - 在 `CardFields` 与 `WorkDetail` 中新增 `pub kind: String`（从 `works.kind` 读出，默认 `"comic"`），保证向后兼容现有调用与测试。
4. **安全自适应 WebP 转码能力（`thumbs/render.rs`）**：
   - 新增公开函数 `pub fn render_page_webp(bytes: &[u8], max_edge: u32, quality: u8) -> Result<Vec<u8>, ThumbError>`：
     - 复用已有 `page_rgb`（安全尺寸上限 1 亿像素 + EXIF 自动转正 + 透明底合成白底）+ `resize`（仅当 `max(w, h) > max_edge` 时等比缩小，绝不放大）+ `webp::Encoder` 编码。

### 2. 独立 HTTP 服务 Crate（`app/crates/server`）
严格遵循 S004 §2～§4 实现，核心模块建议拆分为：
- `backend.rs`：定义 `ServerBackend` trait（不依赖 Tauri）。
- `auth.rs`：
  - PBKDF2-HMAC-SHA256（100,000 次迭代，16 字节随机盐）密码/PIN 哈希与 `subtle::ConstantTimeEq` 校验；首次启用自动生成 6 位数字 PIN。
  - 一次性配对码管理（内存态，32 字节 base64url，TTL 300s，单次消费即销毁，刷新即作废旧码）。
  - 会话 Token 签发、Cookie（`benzi_session`，`HttpOnly; SameSite=Lax; Path=/`）与 `Authorization: Bearer` 鉴权中间件。
  - IP 维度滑动窗口防爆破限流器（15 分钟内 5 次失败锁 60s、10 次锁 300s，返回 `429` + `Retry-After`，成功清零，限流表上限 4,096 条；仅在 `trust_proxy == true` 时解析 `X-Forwarded-For`）。
- `network.rs`：
  - 基于 `if-addrs` + UDP 路由表探测（不发包）枚举候选地址，按 `lan` / `tailscale`（`100.64.0.0/10`）/ `external` / `loopback` 分类并标注默认推荐地址；
  - 使用 `qrcode = "=0.14.1"` 生成 `QrMatrix { size, modules }`。
- `image_cache.rs`：
  - 有界 64 MiB LRU 内存缓存 + 有界并发转码信号量（上限 4），实现 S004 §4.5 的四档画质（`original` / `high` / `medium` / `data_saver`）、小图直出短路、`ETag` / `If-None-Match`（`304`）与 `X-Benzi-Image-Mode` 响应头。
- `assets.rs` + `build.rs`：
  - `build.rs` 扫描 `../../ui/dist-mobile` 生成编译期内嵌静态文件表（目录不存在时生成空表不报错）；
  - 运行期优先检查 `BENZI_MOBILE_DIST_DIR`（严格防路径穿越），提供 `/mobile/` 静态文件与 SPA fallback、`Cache-Control` 区分（`assets/*` immutable，`index.html` no-cache），以及 `GET /` → `302 /mobile/`。
- `routes.rs` + `dto.rs`：
  - 完整实现 S004 §4 定义的全部 REST v1 端点：
    - 公开：`GET /api/v1/health`、`POST /api/v1/auth/pair`、`POST /api/v1/auth/login`
    - 认证：`GET /api/v1/auth/me`、`POST /api/v1/auth/logout`
    - 书库：`GET /api/v1/library/works`、`GET /api/v1/library/facets`、`GET /api/v1/library/collections`、`GET /api/v1/library/tags`、`GET /api/v1/library/history`、`GET /api/v1/library/favorites`、`POST /api/v1/library/gloss`（只读本地词典 + `gloss_cache`，严禁联网）
    - 作品：`GET /api/v1/works/{workId}`、`PUT /api/v1/works/{workId}/rating`、`PUT /api/v1/works/{workId}/notes`
    - 漫画命名空间：`GET /api/v1/comic/editions/{id}/pages`、`GET /api/v1/comic/editions/{id}/pages/{index}`、`GET /api/v1/comic/editions/{id}/cover`、`GET /api/v1/comic/editions/{id}/thumb/{index}`、`PUT /api/v1/comic/editions/{id}/progress`（带 `clientUpdatedAt` 防旧覆盖）、`POST /api/v1/comic/editions/{id}/favorites`、`DELETE /api/v1/comic/favorites/{favoriteId}`
    - 预留多媒体命名空间（认证后返回 `501 not_implemented`）：`/api/v1/audio/editions/{id}/tracks`、`/api/v1/audio/editions/{id}/tracks/{index}`、`/api/v1/audio/editions/{id}/progress`、`/api/v1/novel/editions/{id}/chapters`、`/api/v1/novel/editions/{id}/chapters/{index}`、`/api/v1/novel/editions/{id}/progress`。
  - 全部响应附安全头（`X-Content-Type-Options: nosniff`、`X-Frame-Options: DENY`、`Referrer-Policy: no-referrer`）和 128 KiB JSON body 上限。
- `lib.rs`：`RemoteServerHandle` 支持 `start(config, backend)`、优雅 `shutdown()`、动态获取当前 `SocketAddr`（支持测试传端口 `0` 自动分配）与在线刷新配对码。

### 3. 桌面端接线与 IPC（`benzi-ipc` + `app/src-tauri`）
1. 在 `benzi-ipc` 按 S004 §5.1 注册命令与 DTO：`remote_status`、`remote_settings_set`、`remote_pairing_create`、`remote_sessions_list`、`remote_sessions_revoke`，并运行 `pnpm -C ui gen:ipc` 更新 `app/ui/src/ipc/bindings.ts` 及 `libraryMock.ts`。
2. 在 `app/src-tauri/src/remote.rs` 实现 `TauriServerBackend` 与 `RemoteServerManager`：
   - 当 `remote.enabled == true` 且后台服务就绪时自动启动内嵌 HTTP 服务（注意测试/mock 环境若无需要不占用真实固定端口）；
   - 当移动端写入进度/评分/感想/收藏时，通过 `Events::updated(work_id)` / `Events::send(Event::Favorites)` 实时通知桌面窗口刷新；
   - 在 `Service::shutdown()` 时优雅关闭 HTTP 服务释放端口。
3. 在 `app/src-tauri/src/ipc/tests.rs` 补充 5 个新命令的路由遍历覆盖，保证 `invokes_every_command_through_the_registered_handler` 通过（测试内不开启真实外部监听端口或使用端口 `0` 后立即关闭）。

### 4. 桌面设置页「跨端访问」与 `ⓘ` 教程弹窗（`app/ui`）
1. `Icon.tsx` 新增 `info` 圆圈感叹号/信息图标（严格清晰可辨）。
2. 新建 `RemoteSettingsGroup.tsx` 接入 `SettingsPage.tsx`：
   - 分组头/开关旁显眼位置提供 **`ⓘ` 图标按钮**（`aria-label="跨端访问与远程部署教程"`），点击打开简洁清晰的教程弹窗（支持 `Esc` 与遮罩关闭），完整呈现 S004 §5.2 三段指南：
     1. 局域网扫码直连（含 Windows 防火墙勾选「专用网络」放行提醒）；
     2. 外出远程访问（Tailscale 加密私有内网 / Nginx・Caddy 反向代理填写外部 Base URL）；
     3. 未来 NAS Docker 独立部署与手机端一键切服预告。
   - 一键启停开关、状态徽章、端口/绑定模式/服务名/外部访问地址（Base URL）/信任反代设置表单；
   - 扫码配对区（服务运行时）：候选地址下拉（带局域网推荐 / Tailscale / 外部地址标签）+ 纯 SVG 二维码渲染（由 `QrMatrixDto` 渲染）+ 倒计时 + 刷新配对码 + 复制链接；
   - 密码/PIN 区：首次自动生成 6 位 PIN 时显示一次性提醒条（可复制/关闭），支持修改自定义密码（6–64 位，可勾选改密同时注销全部设备）；
   - 已连接设备列表与单设备注销 / 全部注销按钮。
   - 遵循现有设置页玻璃/亚克力/云母/浅色深色与 `FCK 圆角` CSS 变量规范。

---

## 验收标准

| # | 验收标准 |
|---|---|
| 1 | `app/crates/server` 零依赖 `tauri`，`cargo tree -p benzi-server` 不含任何 tauri/webview crate |
| 2 | 数据库迁移 17 幂等升级，新老库通过迁移校验测试 |
| 3 | 服务默认关闭；启用后绑定配置地址，首次无密码自动生成 6 位 PIN 并仅存 PBKDF2 慢哈希 |
| 4 | 扫码配对码 5 分钟 TTL、单次消费后再次使用失败、刷新后旧码失效；登录与配对均正确签发 HttpOnly Cookie 与 Bearer Token |
| 5 | 防爆破限流生效：5 次失败锁 60s 返回 `429` + `Retry-After`，认证成功后清零；未认证访问受保护 API 一律 `401` |
| 6 | 书库、筛选、合集、历史、收藏、详情、片假名只读注音（不发外网）、评分、感想笔记、进度同步（含防旧覆盖与桌面事件回调）、单页收藏增删全部通过端到端 HTTP 集成测试 |
| 7 | 漫画图片同时支持 `original` 原图直出与 `high`/`medium`/`data_saver` 实时自适应 WebP 压缩（含 `ETag`/`304` 与缓存命中验证）；预留 `/api/v1/audio/*` 与 `/api/v1/novel/*` 返回 `501 not_implemented` |
| 8 | 响应 DTO 与错误文本经断言验证不含任何宿主机绝对路径或 `rel_path`，且绝不暴露删文件/改根目录等高危端点 |
| 9 | 桌面「设置 → 跨端访问」完整可用：`ⓘ` 图标按钮可弹出三段教程弹窗、支持启停/改密/SVG 二维码/外部地址/已连接设备注销，且通过 Vitest 单元测试 |

---

## 质量关卡（S001 D1.15：按改动范围执行）

在 `app/` 目录执行：
- `cargo fmt --all -- --check`
- `cargo clippy -p benzi-core -p benzi-server -p benzi-ipc -p benzi-manager --all-targets -- -D warnings`
- `cargo test -q -p benzi-core remote`
- `cargo test -q -p benzi-core migrate`
- `cargo test -q -p benzi-core render`
- `cargo test -q -p benzi-server`
- `cargo test -q -p benzi-ipc`
- `cargo test -q -p benzi-manager ipc::tests`
- `cargo test -q -p benzi-manager remote`
- `pnpm -C ui lint`
- `pnpm -C ui typecheck`
- `pnpm -C ui test src/app/RemoteSettingsGroup.test.tsx src/app/SettingsPage.test.tsx`

按 S001 第 9 节写 `review/reviews/T-P3-001-r1-交付.md`，提交到 `task/T-P3-001` 分支。
