# 任务书：T-P2-070 · 一体化透明标题栏、防切材质白闪、阅读器全屏零圆角与「FCK 圆角」开关

- **前置阅读**：`review/specs/S001-工程规范.md`（尤其 D1.15 按改动范围跑测）、`review/specs/S003-P2功能契约.md`（§17.11，D13.9）
- **分支与工作目录**：`task/T-P2-070`（独立 worktree，`-S all`）
- **范围约束**：
  - **不更新版本号**（保持 `0.3.3` 不变）。
  - 仅允许修改以下路径（及相关单元测试）：
    - `app/src-tauri/tauri.conf.json`
    - `app/src-tauri/capabilities/main-events.json`
    - `app/src-tauri/src/window.rs`
    - `app/src-tauri/src/ipc.rs`
    - `app/src-tauri/src/roots.rs`
    - `app/src-tauri/src/ipc/tests.rs`
    - `app/crates/core/src/query/library.rs`
    - `app/crates/platform/src/caption.rs`
    - `app/crates/platform/src/lib.rs`
    - `app/ui/src/ipc/runtime.ts`
    - `app/ui/src/ipc/runtime.test.ts`
    - `app/ui/src/state/uiPrefs.ts`
    - `app/ui/src/state/uiPrefs.test.ts`
    - `app/ui/src/app/AppFrame.tsx`
    - `app/ui/src/app/StatusBar.tsx`
    - `app/ui/src/app/StatusBar.test.tsx`
    - `app/ui/src/app/SettingsPage.tsx`
    - `app/ui/src/app/SettingsPage.test.tsx`
    - `app/ui/src/app/displayLayout.test.mjs`
    - `app/ui/src/App.test.tsx`
    - `app/ui/src/components/Icon.tsx`（如需窗口最小化/最大化/还原/关闭图标）
    - `app/ui/src/theme/tokens.css`
    - `app/ui/src/styles/base.css`
    - `app/ui/src/styles/shell.css`
    - `app/ui/src/features/viewer/viewer.css`
    - `app/ui/src/features/viewer/ReaderWindow.tsx`
    - `app/ui/src/features/viewer/Viewer.test.tsx`
  - 不修改 `review/specs/`、`review/tasks/`、`review/tools/`，不碰 `BENZI_LIBRARY` 与 `本子管理器/`。

---

## 具体要求

### 1. 一体化无原生标题栏窗口（解决亚克力/云母标题栏不透明与色差）

1. **窗口配置与权限**：
   - `app/src-tauri/tauri.conf.json` 主窗口增加 `"decorations": false`、`"shadow": true`（保留 `"transparent": true`、`"dragDropEnabled": false`）。
   - `app/src-tauri/capabilities/main-events.json` 补充 `"core:window:allow-close"`（其余 `allow-start-dragging` / `allow-minimize` / `allow-toggle-maximize` / `allow-is-maximized` 已存在）。
2. **后端窗口控制适配**（`app/src-tauri/src/window.rs`）：
   - 启动与退出时**不再**调用 `window.set_decorations(true)`（防止把系统原生标题栏重新拉出来）；
   - `window_set_fullscreen` 进入全屏时只切换 `set_fullscreen(true)` 并同步将 Windows 11 窗口四角设为 `DWMWCP_DONOTROUND`（直角），退出全屏时恢复为窗口当前圆角偏好（受 `sharpCorners` 状态控制）；
   - `app_window_decorations` 保留命令签名与返回 `Ok(())` 兼容现有前端调用及测试（无需再切换原生装饰，因已全程无原生标题栏）。
   - 同步更新 `window.rs` 内关于全屏/装饰的单元测试。
3. **顶栏集成窗口控制与拖动**（`app/ui/src/app/AppFrame.tsx` + `app/ui/src/styles/shell.css`）：
   - `.top-bar` 整体支持拖动移动窗口（给 `.top-bar` 空白拖曳区及品牌区加 `data-tauri-drag-region`，按钮与交互控件不拦截或显式不触发拖动），并支持双击顶栏空白区域切换最大化/还原；
   - `.top-bar` 右侧在 `<StatusBar />` 之后紧跟标准 Windows 风格窗口控制按钮组（`.window-controls`）：
     - 最小化（`aria-label="最小化"`，调用 `getCurrentWindow().minimize()`）
     - 最大化 / 还原（`aria-label="最大化"` / `"还原"`，调用 `getCurrentWindow().toggleMaximize()`，监听 `onResized` 同步 `isMaximized` 图标状态）
     - 关闭（`aria-label="关闭窗口"`，调用 `getCurrentWindow().close()`，触发既有 `CloseRequested` 事件，完整走托盘/询问/退出逻辑；悬停呈标准红色关闭提示 `#e81123` + 白字）
   - 在非 Tauri 测试环境（`!("__TAURI_INTERNALS__" in window)`）下安全降级不抛错。
   - `.top-bar` 高度略收紧至舒适的标题栏高度（如 `48px`～`52px`，窗口控制按钮贴齐右上角或垂直居中对齐，与信号灯间距自然）。

### 2. 修复切换柔光渐变时白屏闪烁（`caption.rs` + `ipc.rs` + `AppFrame.tsx`）

1. **DWM 保持扩展帧不撕毁透明表面**（`app/crates/platform/src/caption.rs`）：
   - `set_window_appearance(window, dark, backdrop, sharp_corners)`:
     - 同步 `DWMWA_USE_IMMERSIVE_DARK_MODE`；
     - 同步 `DWMWA_WINDOW_CORNER_PREFERENCE`（`sharp_corners` 为 `true` 时设 `DWMWCP_DONOTROUND`，为 `false` 时设 `DWMWCP_ROUND`；旧系统不支持时静默忽略）；
     - 对 `Acrylic`（`DWMSBT_TRANSIENTWINDOW`）和 `Mica`（`DWMSBT_MAINWINDOW`）：调用 `extend_frame(window, -1)` 与 `set_backdrop(window, backdrop)`，成功返回 `Ok(true)`；
     - 对 `Gradient` / `None`（以及原生材质失败回退）：**只调用 `set_backdrop(window, WindowBackdrop::None)`，不再调用 `extend_frame(window, 0)`**（保留已扩展帧，避免在 `transparent: true` 窗口上撤销扩展帧导致底层 Win32 白色画刷闪烁 1～2 帧！），返回 `Ok(false)`。
   - 导出 `set_window_corners(window: HWND, sharp: bool)` 供 `window.rs` 全屏切换复用（全屏强制 `true`，退出全屏恢复记住的 `sharp_corners` 偏好）。
   - 补充 `caption.rs` 单元测试验证 `DWM_WINDOW_CORNER_PREFERENCE` 映射与 `WindowBackdrop` 映射。
2. **前端防闪烁时序**（`app/ui/src/app/AppFrame.tsx` + `app/ui/src/ipc/runtime.ts`）：
   - `sync_caption`（及 `syncCaption`）增加可选参数 `sharpCorners?: boolean`（默认 `false`），`ipc.rs` 传给 `set_window_appearance` 并缓存当前窗口的 `sharp_corners` 偏好（供 `window_set_fullscreen` 退出全屏时恢复）。
   - `AppFrame.tsx` 切换材质时：
     - 当目标 `effectiveSurface` 为 `"gradient"` 或 `"solid"` 时：先同步把 `dataset.surface = effectiveSurface`、`dataset.nativeBackdrop = "false"`（让浏览器立刻绘制 100% 不透明 CSS 背景），再异步调 `syncCaption` 关闭 DWM 材质；
     - 当目标 `effectiveSurface` 为 `"acrylic"` 或 `"mica"` 时：**不要先把 `dataset.nativeBackdrop` 重置为 `"false"`**（避免亚克力↔云母切换时闪一下蓝色渐变底），等 `syncCaption` 返回后才更新 `dataset.nativeBackdrop = String(applied)`！
     - 同样保留 `revision` 乱序防抖保护。

### 3. 修复阅读器全屏四周圆角（`app/ui/src/features/viewer/viewer.css` + `window.rs`）

- `app/ui/src/features/viewer/viewer.css` 的 `dialog.viewer:not(.detail-drawer)` 显式设置 **`border-radius: 0;`**（覆盖 `components.css` 里 `dialog:not(.detail-drawer)` 的 `border-radius: var(--radius-lg)`，根治阅读器全屏四角露圆角无法充满屏幕的 bug）。
- 配合 `window.rs` 全屏时设置 `DWMWCP_DONOTROUND`，确保内容层与 OS 窗口层均 100% 直角满屏。

### 4. 新增「FCK 圆角」全局直角开关（`uiPrefs.ts` + `SettingsPage.tsx` + `tokens.css` / `base.css`）

1. **偏好与设置项**：
   - `app/ui/src/state/uiPrefs.ts` 新增 `sharpCorners: ["false", "true"]`（默认 `"false"`）。
   - `app/ui/src/app/SettingsPage.tsx`「常规」分组新增开关：
     - 标题：**FCK 圆角**
     - 说明：`将软件内所有圆角（含窗口四角）统一改为直角`
2. **全站强制直角样式**（`tokens.css` / `base.css`）：
   - `AppFrame.tsx` 将 `document.documentElement.dataset.sharpCorners = sharpCorners` 写入根节点，并同步传给 `syncCaption`。
   - CSS 在 `:root[data-sharp-corners="true"]` 下：
     - 将 `--radius-sm: 0px; --radius: 0px; --radius-lg: 0px;`；
     - 覆盖全站所有硬编码圆角（按钮、输入、卡片、弹窗、阅读器胶囊工具栏/翻页钮/缩略图条、侧栏凸出拉手、滚动条滑块、信号灯、单选框、滑块开关等）：
       ```css
       :root[data-sharp-corners="true"],
       :root[data-sharp-corners="true"] *,
       :root[data-sharp-corners="true"] *::before,
       :root[data-sharp-corners="true"] *::after {
         border-radius: 0 !important;
       }
       ```
     - 同时保证 `:root[data-sharp-corners="true"] input[type="radio"]:checked` 在直角下仍清晰美观（例如使用居中实心方点 `box-shadow: inset 0 0 0 3px var(--panel); background: var(--accent);` 替代圆形 `radial-gradient`）。

### 5. 收口 T-P2-072 自审 #1：短探测结束后滞后 `jobs:summary` 不尾部闪烁（`StatusBar.tsx` + `StatusBar.test.tsx`）

- 当一次零本增量静默探测（`probing`）尚未满 2000ms 就结束（`scans` 被 `scan:finished` 清空），而节流的 `jobs:summary` 仍短暂保留无失败的 `scanPhase` 时，保留短暂的尾部静默冷却（直到 `scanPhase` 消失或冷却满 1500ms；若期间出现新的发现/全量/失败则立刻解除静默），避免短探测刚结束又闪出一次「扫描：已发现 0 本」动画；补充对应回归单测。

### 6. 收口 T-P2-071 自审 #1～#3（跨入口主版本一致、扫描并发保护与顶栏计数刷新）

1. **`app/crates/core/src/query/library.rs`（约第 159 行）**：将 `candidates_sql!` 的主版本选取由 `ORDER BY id LIMIT 1` 统一为 `ORDER BY (status='ok') DESC,id LIMIT 1`（与 `editions.rs:445` 卡片查询完全一致），确保仍有正常版本的多版本作品不会被「隐藏失效文件」误排除；补充多版本查询回归测试。
2. **`app/src-tauri/src/roots.rs`（`roots_prune_missing`）**：在同一写事务开头检查目标根目录（`root_id` 为 `None` 时为任意根目录）是否存在运行中的扫描/校验/恢复任务（`SELECT EXISTS(SELECT 1 FROM jobs WHERE state='running' AND kind IN ('scan_full','scan_incremental','verify','restore_index') AND (?1 IS NULL OR (target_type='root' AND target_id=?1)))`）；若存在则直接返回 `ErrorCode::Busy`（`扫描进行中，请稍后再清理失效记录`），彻底消除与运行中扫描并发删除旧失效行的竞态；在 `app/src-tauri/src/ipc/tests.rs` 补回归单测。
3. **`app/ui/src/app/AppFrame.tsx`（`changeLibrary`）**：收到 `change.reset` 时同步调用 `roots.reload()`，保证设置页执行全库清理失效记录后，顶栏信号灯的已添加本数与缺失计数立刻刷新。

---

## 质量关卡（S001 D1.15：只跑受影响 crate 与相关测试）

在 `app/` 目录执行：
- `cargo fmt --all -- --check`
- `cargo clippy -p benzi-platform -p benzi-core -p benzi-manager --all-targets -- -D warnings`
- `cargo test -q -p benzi-platform`
- `cargo test -q -p benzi-core query`
- `cargo test -q -p benzi-manager window`
- `cargo test -q -p benzi-manager prune_missing`
- `pnpm -C ui lint`
- `pnpm -C ui typecheck`
- `pnpm -C ui test src/ipc/runtime.test.ts src/state/uiPrefs.test.ts src/app/StatusBar.test.tsx src/app/SettingsPage.test.tsx src/app/displayLayout.test.mjs src/App.test.tsx`

按 S001 第 9 节写 `review/reviews/T-P2-070-r1-交付.md`，提交到 `task/T-P2-070` 分支。
