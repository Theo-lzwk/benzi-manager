# T-P3-021 — 后端设备永久会话、在线状态、扫描 PSD/嵌套系列修复与二维码广告增强

- **所属阶段**：`v0.4.2-r5`（基于 `preview/v0.4.2`）
- **必读规格**：
  - [S001-工程规范.md](../specs/S001-工程规范.md)（严格遵守第 3 节铁律：资料库只读、绝不将真实文件名写入代码/测试/交付说明、无 `unwrap`/`expect`/`panic!`、D1.20 磁盘治理）
  - [S004-v0.4跨端阅读契约.md](../specs/S004-v0.4跨端阅读契约.md)（尤其是 §8.4、§8.5）

---

## 一、任务目标

集中解决 `v0.4.2-r4` 真机验收中暴露的 4 项后端核心问题，并补齐桌面独立设备管理窗口所需的 IPC 字段。

### 1. 角色会话有效期分级 + 设备在线/离线状态感知
1. **管理员永久会话、访客 30 天**（`app/crates/core/src/db/repo/remote.rs`、`app/crates/server/src/auth.rs`）：
   - `role == "admin"` 签发永久有效会话（如常量 `ADMIN_TTL` / 永不过期哨兵时间，并让 HTTP Cookie `Max-Age` 设为 10 年或长期，直到主动 `logout` 或电脑端撤销才失效）；
   - `role == "reader"` 维持 30 天 `TTL`（`2_592_000_000 ms`）。
   - 保持同设备去重逻辑（`device_id` 或同非空 `(device_name, user_agent)` 合并替换）。
2. **设备在线/离线状态刷新与 DTO 扩展**（`remote.rs`、`auth.rs`、`app/crates/ipc/src/dto.rs`、`app/src-tauri/src/remote.rs`）：
   - 将 `remote::touch` 的最小更新间隔从 `300_000 ms`（5 分钟）调整为 `30_000 ms`（30 秒），让 `last_seen_at` 能实时反映设备在线状态；
   - `RemoteSessionDto` 补全字段：`role: String`（`"admin" | "reader"`）、`online: bool`（`now - last_seen_at <= 120_000`）、`permanent: bool`、`deviceId: Option<String>`；
   - 同步更新 `app/crates/ipc/tests/wire-fixtures.json`、`app/src-tauri/src/ipc/tests.rs` 并运行 `cargo run -q -p benzi-ipc --bin gen-bindings` 更新 `app/ui/src/ipc/bindings.ts`。

### 2. 扫描器跳过无漫画图片的压缩包（如纯 PSD 的 ZIP/CBZ）
- **根因定位**：`app/crates/core/src/scan/listing.rs` 对 `.zip`/`.cbz` 统计完 `pages == 0` 且无读取错误（压缩包完好无损、只是里面不包含任何受支持的漫画图片格式）后，仍把该压缩包 push 进 `editions` 入库，导致资料库出现 `ZIP · 0 页` 的脏作品。
- **修复要求**：
  - 压缩包解析成功（`found.error.is_none()`）但 `found.pages == 0` 时，**跳过该文件不入库**（损坏/无法读取的压缩包仍照常记录扫描 issue，不静默吞错）；
  - 在 `reconcile` / 扫描入库阶段，当既有 0 页有效压缩包版本不再被列出时，按正常移除/清理流程将其清除，使重新扫描后历史纯 PSD 压缩包自动消失；
  - 补充合成测试：构造仅含 `.psd`/`.txt` 的完好 ZIP，验证扫描后不会入库为漫画作品，同时验证含正常图片的 ZIP 正常入库。

### 3. 修复嵌套作品目录误建 `0 本` 空壳系列
- **根因定位**：`app/crates/core/src/scan/listing.rs`、`app/crates/core/src/scan/reconcile.rs`、`app/crates/core/src/folders/series.rs`。当一个作品文件夹内嵌套了子目录（如多层嵌套正文或单一子作品目录）时，父目录可能被误归类为多卷系列目录并创建一个 `0 本` 的空系列，而真正有图片的嵌套子作品却没显示在该系列中或丢失归属。
- **修复要求**：
  - 梳理目录分类与自动建系列条件：只有真正包含 **≥ 2 个**有效作品/卷（或明确多卷子目录均含有效作品）时才自动建立文件夹系列；单个作品目录嵌套一层子目录时，不强行建 `0 本` 空壳系列，内部真实作品须正确入库并可见；
  - 系列列表查询（`series_list` 与 HTTP `GET /api/v1/library/series`）过滤掉或扫描结束后自动清理 `work_count == 0` 的空壳自动系列（保留用户手动创建或仍有作品的系列；绝不删任何作品或本地文件）；
  - 补充合成目录树集成测试：覆盖「父文件夹嵌套单个子作品文件夹」场景，验证不会生成 `0 本` 空系列且子作品可正常检索浏览。

### 4. 二维码广告识别增强（`app/crates/core/src/ads/qr.rs`）
- **根因定位**：
  1. `detect()` 开头跳过全部黑白/灰度图（`p[0] == p[1] && p[1] == p[2]` 直接 `return false`），导致大量汉化组黑白广告尾页完全不检测；
  2. `allowed()` 域名白名单过窄（仅 10 个日站域名），拦截了汉化组常用的 `t.me`、`telegram.me`、群引导/短链等常见广告二维码；
  3. 仅用单一固定亮度阈值（`< 200000`），在浅灰/彩色或反色背景上解码容易失败。
- **修复要求**：
  - **移除「纯黑白/灰度图直接跳过」的限制**；
  - 扩展 `allowed()` 白名单与广告特征匹配：覆盖常见汉化组推广/社群/赞助/跳转域名（如 `t.me`、`telegram.me`、`discord.gg`、`discord.com`、`afdian.com`、`afdian.net`、`qm.qq.com`、`jq.qq.com`、`b23.tv`、`linktr.ee`、`lit.link`、`profcard.info`、`bit.ly`、`tinyurl.com`、`skeb.jp`、`gumroad.com`、`subscribestar.adult`、`fanbox.cc` 等），同时保持严谨 URL 校验避免把纯正文文字误判为广告；
  - 在 `region()` 中增加多档自适应二值化阈值尝试（例如常规阈值 + 偏暗/偏亮自适应阈值，保持低耗时与 1600px 缩放上限），提升复杂背景二维码检出率；
  - 补充合成单测：生成包含黑白二维码（含 `t.me/...` 等链接）的合成测试图，验证 `detect()` 能稳定检出，且普通无二维码黑白漫画页不误报。

---

## 二、允许修改路径
- `app/crates/core/**`
- `app/crates/server/**`
- `app/crates/ipc/**`
- `app/src-tauri/**`
- `app/ui/src/ipc/**`（仅由 `gen-bindings` 生成）
- `review/reviews/T-P3-021-r*-交付.md`

**严禁修改**：`app/ui/src/{app,features,pages,components,styles,mobile}/**`、`android/**`、`review/specs/**`、`review/tasks/**`、`本子管理器/**`、`data/**`。

---

## 三、验收与测试命令（在 `app/` 目录运行）
```powershell
cargo run -q -p benzi-ipc --bin gen-bindings
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -q -p benzi-core -p benzi-ipc -p benzi-server -p benzi-manager
```
