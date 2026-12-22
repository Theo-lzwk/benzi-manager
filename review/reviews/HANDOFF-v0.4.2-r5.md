# 新对话总工程师交接摘要（`v0.4.2-r5` 起步基线）

> **交接日期**：2026-12-23
> **当前分支**：`preview/v0.4.2`（**严禁合并 `main`**，直到用户真机验收确认后再决定正式发布 `v0.4.2`）
> **正式发布基线（`main`）**：`v0.4.1`（`ebfab6a`，GitHub Release 已发布 Windows + 正式签名 Android APK）
> **工作区状态**：干净，无活跃 worktree；本地磁盘刚完成深度治理释放 `341.82 GB`（F 盘剩余约 `399 GB`）。

---

## 一、角色与铁律（必读）

开始任何工作前先读 [AGENTS.md](../../AGENTS.md)、[S001-工程规范.md](../specs/S001-工程规范.md)（特别是 §3 与 **D1.20 附录 D**）以及 [S004-v0.4跨端阅读契约.md](../specs/S004-v0.4跨端阅读契约.md)（已更新至 `D1.5`）：

1. **资料库只读**：`BENZI_LIBRARY` 绝不写入、改名、删除或生成文件；绝不把真实作品文件名或本地库路径写入代码、测试、提交或文档。
2. **总工程师边界**：可读写 `本子管理器/反馈/`（Markdown 确认单，使用可直接勾选的 `- [ ]` 复选框）与只读查阅 `本子管理器/` 里的反馈附件图；绝不提交 `本子管理器/`、`data/`、`review/samples/`。
3. **本轮实施路径（重要）**：
   - 用户已批准全部 `v0.4.2-r5` 方案（包含 3 个小设计确认点：亮黄+明快暖金配色、PC 详情仅多版本显示「版本」、单页书签右上角加小列数切换图标）。
   - **Codex 账号本周额度已用完（预计 2026-12-27 恢复）**，因此本轮 **`T-P3-021` / `T-P3-022` / `T-P3-023` 直接由新对话的总工程师亲自在本地分支上按顺序精准实现、跑全量回归、完成双端视觉截屏自检并打包交付**（无需苦等 Codex）。
4. **D1.20 交付防线（上轮血泪教训，必须严格执行）**：
   - **桌面 Release 构建必须带 `--features custom-protocol`**：
     `cargo build --release -p benzi-manager --features custom-protocol`（直接覆盖 `app/target/release/benzi-manager.exe`；漏掉该参数会导致程序连 `localhost:1420` 拒绝连接！）。
   - **桌面 UI 必须在 `app/ui/src/features/**` 原地精修**：严禁绕道打外部 CSS/Portal 补丁，严禁另起炉灶造反人类重复入口。
   - **双端交付前均须完成视觉截屏自检**：
     - 移动端：本地 Google Android 模拟器（`F:\Application\Android\sdk\emulator\emulator.exe -avd Medium_Phone_API_37.0 -no-window -no-audio -no-snapshot-save -gpu swiftshader_indirect`，用官方 ADB `F:\Application\Android\sdk\platform-tools\adb.exe` + `adb reverse tcp:18499 tcp:18499`，单条命令内启动→截屏→`adb emu kill`）。
     - 桌面端：通过本地预览/无头浏览器或实机窗口截屏检查全部改版页面与弹窗（严禁再出现浮层露一半、菜单超宽、底栏折两排）。
   - **磁盘治理**：保留 `data/library.db*`、`data/thumbs.db*`、`data/roots.json`、`data/backups/`、`data/releases/`、`app/target/release`、共享缓存与最近 10 次 `data/codex-runs/`；阶段完成后巡检 `app/target/debug` 若超 `15 GB` 即清理。

---

## 二、待执行的 3 份正式任务书（用户已全部批准）

按依赖顺序依次实施并在 `preview/v0.4.2` 精简提交：

1. **[T-P3-021](../../review/tasks/T-P3-021-后端设备永久会话在线状态扫描PSD嵌套修复与二维码广告增强.md)**（后端 Rust + IPC）：
   - 管理员永久会话、访客 30 天；`remote::touch` 缩短至 30s 刷新；`RemoteSessionDto` 补全 `role`/`online`/`permanent`/`deviceId` 并重生成 `bindings.ts`。
   - 扫描器跳过完好但 `pages == 0` 的纯 PSD 等压缩包并清理历史 0 页脏记录。
   - 修复嵌套作品目录误建 `0 本` 空壳系列问题，清理空壳自动系列并确保内部真实作品可见。
   - 强化 `ads/qr.rs`：取消黑白页直接跳过、扩展常见汉化组推广/社群域名（`t.me` 等）与多阈值二值化。
2. **[T-P3-022](../../review/tasks/T-P3-022-桌面端UI拨乱反正features原地精修设备窗口与系列合集回归.md)**（桌面端 UI，`features/**` 原地精修）：
   - 彻底修复 `r4` 6 个视觉回归：侧栏底部恢复单排、「显示」浮层防右裁切、「更多」改紧凑竖条、状态分段去掉误塞漏斗/仅筛选按钮用漏斗、排序菜单左对齐、删除重复「合集总览」并整合进侧栏「合集」（含删除/缩放/更多）。
   - 新增独立「设备连接管理」弹窗（显示在线/已断开状态、角色与单台移除）。
   - 首页最近阅读底栏收紧减高；列表模式封面撑满整行 + 加大标题字号 + 墙/列表互切保留滚动位置。
   - 系列总览缩小搜索框/按钮右移/空封面改为透明磨砂「无」/支持缩放；系列内部缩小标题与无底色改名图标、长标题不截断、删除进更多、更多移至下方工具栏右侧无底色。
   - PC 详情信息栏固定首选「作者 / 社团 / 原作 / 语言」（未确认带 ✓/✕）；「版本」仅在多版本（>1）时显示；`Rating.tsx` 补清爽重置评分按钮；摘要标签去下划线。
3. **[T-P3-023](../../review/tasks/T-P3-023-移动端书架跟手滚动详情重构单页书签分组历史设置与阅读器重构.md)**（手机端 UI）：
   - 监听 `benzi:qrResult` 彻底打通 WebView 内扫码重连 + 前台 60s 轻量保活心跳。
   - 浅色亮黄+明快暖金 / 深色纯亮黄主题统一；修复书架第二行标题截断、多选第一排顶边框裁切、内屏左导航微裁；筛选生效时漏斗高亮。
   - 内屏搜索框上移到书架同行右侧并缩至 2/3、魔法棒移右；外屏功能栏右对齐；顶底栏 1:1 跟随手指同步移动；提前预取 + 异步解码消除快滑续页卡顿。
   - 详情页降低背景虚化强度、长标题自适应缩小字号不溢出封面高度、锁死评分与重置键不漂移、信息栏固定作者/社团并全列对齐、缩小标签标题与芯片字号并横向紧凑流式排布。
   - 单页书签按作品分组 + 调顺缩放 + 右上角小列数切换图标；历史页改名「阅读历史」、缩小时间字号、去掉背景框/进度条/继续阅读按钮、红色删除图标紧跟阅读时长右侧。
   - 设置页去掉服务端页脚、主/子页统一标准页头、缩小胶囊搜索框置于页头下、强化分组/主副标题排版层级。
   - 阅读器滑动翻页不连带图片晃动、进入默认隐藏 HUD、全宽通栏顶底栏、顶栏仅留返回+标题、书签（橙色）/评分（红心快捷评分）/黑白背景切换/设置放底栏、HD/阅读模式/翻页方向收进居中圆角设置浮窗。

---

## 三、用户真机参考截图索引（只读参考，严禁泄露真实文件名）

所有上一轮桌面端与手机端反馈截图均位于 `本子管理器\反馈\反馈\附件\`（详见 [v0.4.2-r4-试用确认单.md](../../本子管理器/反馈/v0.4.2-r4-试用确认单.md)）：
- 桌面端批注：`Pasted image 20261222231303.png`（首页底栏占高）、`231543.png`（侧栏两排）、`231753.png`（排序不齐）、`231814.png`（状态栏错塞漏斗）、`231836.png`（显示浮层露一半）、`231919.png`（更多菜单超宽）、`232357.png`（纯 PSD 0 页 ZIP）、`232514.png` / `232807.png` / `232857.png` / `233229.png`（系列页排版/搜索框/空封面/长标题）。
- 手机端批注（本对话中用户直接上传，已全部精确转化为 `T-P3-023` 细则）：含内屏书架标题截断、详情头图长标题与重置键漂移、信息栏对齐与标签紧凑化、阅读历史极简对齐、外屏设置参考页头与排版、通栏阅读器与居中设置弹窗参考图。

---

## 四、环境与交付捷径

- **真机**：Samsung Galaxy Z Fold 8（ADB 序列号 `RFGL91XBLAL` / `SM_F971B`）。手机已安装正式 Release 签名预览 APK，后续用户说「更新app」直接用 `F:\Application\Android\sdk\platform-tools\adb.exe -s RFGL91XBLAL install -r <apk>` 无损覆盖安装并拉起 `com.benzi.manager/.ServerListActivity`（无需卸载）。
- **Android 打包**：本轮未改 `android/` 源码的话，若只需更新移动端 Web UI，直接编入桌面 `benzi-manager.exe` 即可自动下发到手机 WebView；若改了 `android/`，push `preview/v0.4.2` 后 `android-ci.yml` 会自动产出正式签名 `benzi-android-preview/app-release.apk`。
- **全量验证命令**（在 `app/` 目录）：
  ```powershell
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test -q --workspace
  pnpm -C ui lint && pnpm -C ui typecheck && pnpm -C ui test && pnpm -C ui build && pnpm -C ui build:mobile
  cargo build --release -p benzi-manager --features custom-protocol
  ```
- **交付验收单**：写入 `本子管理器/反馈/v0.4.2-r5-试用确认单.md`（保留旧反馈单不动，全部用 `- [ ]` 复选框）。
