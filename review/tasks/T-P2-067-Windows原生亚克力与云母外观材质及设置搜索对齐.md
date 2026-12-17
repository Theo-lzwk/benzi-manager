---
编号: T-P2-067
标题: Windows 原生亚克力与云母外观材质、多风格切换与设置搜索框底对齐
阶段: P2 · v0.3.3 外观材质升级（D13.6）
型号: gpt-6.3-astra · 推理档位 medium（自审：gpt-6.2-sol · high）
前置: 规格 S001 D1.14、S003 D13.6 §17.10；从 main（v0.3.2）开分支
可并行: 否
文档版本: D1.0
---

# T-P2-067 · Windows 原生亚克力/云母材质与设置搜索框底对齐

## 背景
`v0.3.2` 已按「B 基本通过」打标发布。用户实机反馈：
1. `v0.3.2` 的玻璃风格目前只是内置蓝暖渐变背景上的 CSS 模糊，无法透出或随窗口背后的真实桌面/窗口变化；用户希望**支持真正随背景变化的 Windows 原生亚克力（Acrylic）/ 云母（Mica）玻璃效果**，同时**保留当前的柔光渐变风格**作为可选项，方便按喜好切换。
2. 设置页的精巧搜索框建议改为**与「设置」标题底部对齐**。

## 允许修改的路径
- `app/crates/platform/Cargo.toml`（仅允许启用已有 `windows = "=0.62.2"` 的 `"Win32_UI_Controls"` 特性用于 `MARGINS`，**禁止新增任何第三方 crate**）
- `app/crates/platform/src/caption.rs`
- `app/crates/platform/src/lib.rs`
- `app/src-tauri/tauri.conf.json`（仅加 `"transparent": true`，不改版本号）
- `app/src-tauri/src/ipc.rs`
- `app/ui/src/ipc/runtime.ts`、`app/ui/src/ipc/runtime.test.ts`
- `app/ui/src/mocks/libraryMock.ts`
- `app/ui/src/state/uiPrefs.ts`、`app/ui/src/state/uiPrefs.test.ts`
- `app/ui/src/app/AppFrame.tsx`、`app/ui/src/App.test.tsx`
- `app/ui/src/app/SettingsPage.tsx`、`app/ui/src/app/SettingsPage.test.tsx`
- `app/ui/src/app/settings.css`
- `app/ui/src/app/displayLayout.test.mjs`
- `app/ui/src/theme/tokens.css`
- `app/ui/src/styles/base.css`
- `app/ui/src/styles/shell.css`
- `app/ui/src/styles/components.css`
- `review/reviews/T-P2-067-*`

不改数据库迁移，不改 `benzi-ipc` 契约，不改版本号（版本号由总工程师发版前统一升至 `0.3.3`），不新增任何第三方依赖，单测 100% 离线。

## 具体要求

### 1. Windows 原生亚克力 / 云母 DWM 材质（`benzi-platform` + `src-tauri`）
- **`app/crates/platform/Cargo.toml`**：在已有 `windows` 依赖的 `features` 列表中补充 `"Win32_UI_Controls"`（提供 `MARGINS` 结构体，无需新增依赖包）。
- **`app/crates/platform/src/caption.rs` & `lib.rs`**：
  - 定义并导出：
    ```rust
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum WindowBackdrop {
        None,
        Acrylic,
        Mica,
    }
    ```
  - 提供 `pub fn set_window_appearance(window: HWND, dark: bool, backdrop: WindowBackdrop) -> windows::core::Result<bool>`（保留原有 `set_caption_colors` 调用转发或同步保留单测）：
    1. 始终调用 `DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_flag, ...)`（`BOOL::from(dark)`，忽略不支持该属性的旧系统错误），确保 Windows 11 原生亚克力/云母底色与系统标题栏按钮随深浅主题实时切换；
    2. 当 `backdrop` 为 `Acrylic` 或 `Mica` 时：
       - 先设置 `DWMWA_SYSTEMBACKDROP_TYPE`（`DWMSBT_TRANSIENTWINDOW` 对应 `Acrylic`，`DWMSBT_MAINWINDOW` 对应 `Mica`）；
       - 若系统不支持 `DWMWA_SYSTEMBACKDROP_TYPE`（如旧版 Windows 10 返回错误），恢复默认非透视标题栏颜色并返回 `Ok(false)`（让前端优雅回退到柔光渐变）；
       - 若支持：调用 `DwmExtendFrameIntoClientArea(window, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 })` 让 DWM 材质铺满整个客户区，并将 `DWMWA_CAPTION_COLOR` 与 `DWMWA_TEXT_COLOR` 设为 `DWMWA_COLOR_DEFAULT`（`0xFFFFFFFF`）使系统标题栏与顶栏无缝融为一体，返回 `Ok(true)`；
    3. 当 `backdrop` 为 `None` 时：
       - 尝试将 `DWMWA_SYSTEMBACKDROP_TYPE` 设为 `DWMSBT_DISABLE`（旧系统报错可忽略）；
       - 调用 `DwmExtendFrameIntoClientArea(window, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 0, cyBottomHeight: 0 })` 收回客户区扩展；
       - 设置与 `tokens.css` 一致的 `DWMWA_CAPTION_COLOR` 和 `DWMWA_TEXT_COLOR`；
       - 返回 `Ok(false)`。
  - 所有 `unsafe` 块必须遵守 S001 §5，写明清晰准确的 `// SAFETY:` 注释（指向栈上有效局部变量的指针与精确 `size_of`）。
- **`app/src-tauri/tauri.conf.json`**：
  - 在 `app.windows[0]`（`"label": "main"`）中添加 `"transparent": true`，使 WebView2 底层支持透出 Windows DWM 亚克力/云母背景。
- **`app/src-tauri/src/ipc.rs`**：
  - 扩展 `sync_caption` 命令签名：`fn sync_caption<R: Runtime>(window: tauri::WebviewWindow<R>, dark: bool, backdrop: Option<String>) -> bool`：
    - 将 `backdrop.as_deref()` 解析为 `WindowBackdrop`：`"acrylic"` → `Acrylic`，`"mica"` → `Mica`，其余（含 `None` / `"gradient"` / `"solid"`）→ `None`；
    - Windows 下调用 `benzi_platform::set_window_appearance(hwnd, dark, kind)` 并返回是否成功开启原生材质（出错时 `log::debug!` 并返回 `false`）；非 Windows 返回 `false`。

### 2. 前端「外观材质」四选一偏好与透视 CSS 适配
- **`app/ui/src/state/uiPrefs.ts`**：
  - 新增界面偏好：`"surfaceStyle": ["acrylic", "mica", "gradient", "solid"]`（默认 `"acrylic"`）。
- **`app/ui/src/ipc/runtime.ts` & `libraryMock.ts`**：
  - 扩展 `syncCaption(dark: boolean, surface: "acrylic" | "mica" | "gradient" | "solid" = "gradient"): Promise<boolean>`：
    - 调用 `call<boolean>("sync_caption", { dark, backdrop: surface })`，失败或非 Tauri 环境返回 `false`；
    - `libraryMock.ts` 中 `sync_caption` 返回 `args.backdrop === "acrylic" || args.backdrop === "mica"`（方便前端测试验证原生材质开关态）。
- **`app/ui/src/app/AppFrame.tsx`**：
  - 读取 `const [surface] = useUiPref("surfaceStyle");`；
  - 将 `document.documentElement.dataset.surface = surface` 写入 DOM，并在 `theme` 或 `surface` 变化时异步调用 `syncCaption(theme === "dark", surface)`，将返回值同步写入 `document.documentElement.dataset.nativeBackdrop = applied ? "true" : "false"`（注意防止异步竞态覆盖更新的状态，且组件卸载/状态切换时正确清理）。
- **`app/ui/src/app/SettingsPage.tsx`**：
  - 在「常规」分组中、紧接「主题」下方新增：
    ```tsx
    <PrefControl
      name="surfaceStyle"
      label="外观材质"
      description="亚克力与云母会透出并跟随桌面背景变化；柔光渐变保留内置渐变玻璃效果"
      labels={{
        acrylic: "亚克力玻璃",
        mica: "云母玻璃",
        gradient: "柔光渐变",
        solid: "纯色",
      }}
    />
    ```
- **CSS 材质分级（`tokens.css`、`base.css`、`shell.css`、`components.css`）**：
  - **`gradient`（柔光渐变）**，以及 **`acrylic`/`mica` 但 `data-native-backdrop` 不为 `"true"` 时的回退**：
    - 完整保留 `v0.3.2` 的柔和蓝暖环境渐变 `--ambient` + 半透明毛玻璃层级，确保旧系统/浏览器预览永远美观不黑屏。
  - **`acrylic` / `mica` 且 `data-native-backdrop="true"`（Windows 11 真透视玻璃）**：
    - `html, body, .app-frame` 的背景设为 `transparent`（让 Windows DWM 亚克力/云母真正透出桌面壁纸与底层窗口！）；
    - 顶栏 `.top-bar`、侧栏 `.sidebar`、凸出拉手 `.sidebar-edge-toggle`、设置分组 `.settings-group`、统计/根目录/重复作品卡片使用更通透、轻盈的半透明表层（例如浅色 `rgb(255 255 255 / 38%–48%)`、深色 `rgb(24 27 34 / 42%–52%)`），加上清晰 1px 高光描边，确保**桌面背景随窗口移动清晰透出变化**的同时，所有文字与图标保持高对比度清晰可读；
    - 弹窗 `dialog`、上下文菜单 `.context-menu`、工具栏浮层 `.toolbar-popover` 保持 `--glass-bg-strong` 高不透明度，防止多层文字互透；
    - 虚拟化封面墙 `.tile` 与文字列表行依然**不加** `backdrop-filter`，保证大资料库滚动 60fps 流畅；
    - 阅读器 `.viewer` 保持原有不透明 `--reader-bg`，看本子时绝不透出桌面干扰画面。
  - **`solid`（纯色）**：
    - `html, body, .app-frame` 使用不透明 `var(--bg)`，表面/卡片使用 `var(--panel)`/`var(--surface)`，关闭玻璃模糊与环境渐变，清爽高对比。
  - 保留 `@media (prefers-reduced-transparency: reduce)` 实底回退。

### 3. 设置页搜索框与「设置」标题底部对齐
- 在 `app/ui/src/app/settings.css` 中：
  - 将 `.settings-page .page-heading` 的 `align-items` 改为 `flex-end`（并适当微调 `.settings-page .page-heading input` 的底边距如 `margin-bottom: 3px` 或 `2px`，使 28px 高搜索框底边与 29px 字号 `<h2>设置</h2>` 的文字底缘视觉齐平）。

## 测试
1. `app/crates/platform/src/caption.rs`：单测验证 `WindowBackdrop` 映射与浅/深色 `COLORREF` 颜色表。
2. `app/ui/src/ipc/runtime.test.ts` & `uiPrefs.test.ts`：验证 `surfaceStyle` 四个合法值、默认 `"acrylic"`、`syncCaption(dark, surface)` 传参及返回值回退处理。
3. `app/ui/src/app/SettingsPage.test.tsx` & `App.test.tsx`：
   - 验证「常规 → 外观材质」四选项可切换并持久化 `benzi.ui.surfaceStyle`、恢复默认值还原为 `"acrylic"`；
   - 验证切换材质会同步 `document.documentElement.dataset.surface`、`data-native-backdrop` 并调用 `sync_caption`（含 `backdrop` 参数）。
4. `app/ui/src/app/displayLayout.test.mjs`：
   - 保持全部既有布局断言通过；
   - 新增断言验证真透视原生材质态（`data-native-backdrop="true"` 下 `acrylic`/`mica`）的透明底色规则、`solid` 实底规则、以及 `.settings-page .page-heading` 底对齐（`align-items: flex-end`）。
5. S001 §6 全部六项质量关卡 + `pnpm -C ui build` 通过。

## 验收标准
| # | 标准 |
|---|---|
| 1 | S001 §6 全部六项质量关卡 + `pnpm -C ui build` 通过 |
| 2 | Windows 11 原生亚克力（`DWMSBT_TRANSIENTWINDOW`）与云母（`DWMSBT_MAINWINDOW`）真透视背景生效，旧系统优雅回退，阅读器保持不透明 |
| 3 | 「设置 → 常规 → 外观材质」提供「亚克力玻璃 / 云母玻璃 / 柔光渐变 / 纯色」四选一，完整保留 `v0.3.2` 柔光渐变风格 |
| 4 | 设置页搜索框与「设置」标题底部对齐 |
| 5 | 严守 S001 §3：无新增第三方依赖，无真实文件名，无资料库写入 |

## 交付
按 S001 §9 写 `review/reviews/T-P2-067-r1-交付.md`，提交信息写入调度提示指定的 `commit-msg.txt`。
