# 任务书：T-P3-003 · 原生安卓薄壳 `.apk`（`android/`）与 GitHub Actions 云端自动构建签名

- **前置阅读**：
  1. `review/specs/S001-工程规范.md`（尤其第 3、4 节铁律、D1.15～D1.17）
  2. `review/specs/S004-v0.4跨端阅读契约.md`（第 7 节）
- **分支与工作目录**：`task/T-P3-003`（独立 worktree）
- **改动范围（`-S`）**：`ui`（跳过 cargo 镜像与预取；本任务仅新建 `android/` 与更新 GitHub Actions 工作流，不修改任何 Rust 或前端业务代码）
- **范围约束**：
  - **不更新版本号**（Android 构建版本在工作流/Gradle 中读取 `app/src-tauri/tauri.conf.json` 的 `version`，保持与桌面端完全同步，当前基线仍为 `0.3.4`）。
  - **私钥安全铁律**：严禁在仓库中写入、生成或提交任何 `.keystore` / `.jks` 文件或签名密码；Release 签名严格通过 GitHub Actions Secrets 注入。
  - **零 GMS / 极轻量**：不引入 Jetpack Compose、Material Components 大包或 Google Play Services，仅使用 S004 §7.1 锁定的精确版本依赖，Release APK 目标体积约 2–3 MB。
  - **仅允许修改以下路径**：
    - `android/**`（新建完整 Kotlin + Gradle 安卓工程、多密度应用图标与 JVM 单元测试）
    - `.github/workflows/android-ci.yml`（新建）
    - `.github/workflows/release.yml`（补充并行 `android-release` job 并上传 `benzi-manager-${VERSION}-android.apk`）
  - 不修改 `app/`、`review/specs/`、`review/tasks/`、`review/tools/`、`README.md`，不碰 `BENZI_LIBRARY` 与 `本子管理器/`。

---

## 具体要求

### 1. Gradle 工程与精确依赖（`android/`）
1. 项目结构：
   - `android/settings.gradle.kts`
   - `android/build.gradle.kts`（根构建文件）
   - `android/gradle.properties`（开启 `android.useAndroidX=true`、`android.nonTransitiveRClass=true`）
   - `android/gradle/wrapper/gradle-wrapper.properties`（锁定 Gradle `8.14.2`；**不提交二进制 `gradle-wrapper.jar`**，GitHub Actions 通过 `gradle/actions/setup-gradle@v4` 自动准备 Gradle 8.14.2）
   - `android/app/build.gradle.kts`
   - `android/app/proguard-rules.pro`（保留 `@JavascriptInterface` 方法与桥接类不被 R8 混淆/裁掉！）
   - `android/app/src/main/AndroidManifest.xml`
   - `android/app/src/main/res/**`
   - `android/app/src/main/java/com/benzi/manager/**`
   - `android/app/src/test/java/com/benzi/manager/**`（纯 Kotlin/JVM 单元测试）
2. 固定版本（与 S004 §7.1 一致）：
   - AGP：`com.android.application` `8.13.2`
   - Kotlin：`org.jetbrains.kotlin.android` `2.1.21`
   - `compileSdk = 35`、`targetSdk = 35`、`minSdk = 26`、`applicationId = "com.benzi.manager"`
   - `versionName`：从 Gradle 属性 `-PappVersion=...` 读取，默认解析 `../app/src-tauri/tauri.conf.json` 中的 `version`（保证永远与桌面版一致）；`versionCode` 按 `major * 10000 + minor * 100 + patch` 自动计算（如 `0.4.0` → `400`）。
   - 依赖：
     - `androidx.core:core-ktx:1.15.0`
     - `androidx.appcompat:appcompat:1.7.0`
     - `androidx.webkit:webkit:1.12.1`
     - `androidx.window:window:1.4.0`
     - `androidx.lifecycle:lifecycle-runtime-ktx:2.8.7`
     - `com.journeyapps:zxing-android-embedded:4.3.0`
     - `testImplementation("junit:junit:4.13.2")`
   - Release 构建配置：
     - 开启 `isMinifyEnabled = true` 与 `isShrinkResources = true`；
     - 若环境变量 `ANDROID_KEYSTORE_PATH`（配合 `ANDROID_KEYSTORE_PASSWORD`、`ANDROID_KEY_ALIAS`、`ANDROID_KEY_PASSWORD`）已提供则自动使用正式签名配置；否则仅允许 debug 构建，避免意外发布未签名 release APK。

### 2. 应用图标（复用仓库最新图标）
- 从 `app/src-tauri/icons/icon.png`（512×512）高质量等比缩放生成全套 Android 启动图标（可在实现时用本机 Python/System.Drawing 或 PIL 一次生成后提交这些 PNG 资源）：
  - `android/app/src/main/res/mipmap-mdpi/ic_launcher.png`（48×48）
  - `android/app/src/main/res/mipmap-hdpi/ic_launcher.png`（72×72）
  - `android/app/src/main/res/mipmap-xhdpi/ic_launcher.png`（96×96）
  - `android/app/src/main/res/mipmap-xxhdpi/ic_launcher.png`（144×144）
  - `android/app/src/main/res/mipmap-xxxhdpi/ic_launcher.png`（192×192）
  - 以及对应的 `ic_launcher_round.png` 与 `mipmap-anydpi-v26/ic_launcher.xml` 自适应图标配置（背景色 `#14161D` + 前景内边距居中，避免三星 One UI 圆形/方圆形裁切切掉图标边缘）。

### 3. 多服务器管理与配对链接解析（`ServerStore.kt` + `PairingParser.kt` + `ServerListActivity.kt`）
1. **`PairingParser.kt`**（纯 Kotlin，可 100% JVM 单测）：
   - 解析二维码或用户输入：
     - 完整配对 URL：`<scheme>://<host>[:port]/mobile/?pair=<token>&name=<encoded>` → 提取规范化 `baseUrl`（仅允许 `http` / `https`，去除末尾 `/`）、`pairToken`、`serverName`；
     - 普通服务器地址：`http://192.168.1.10:18420` 或 `https://manga.example.com` → 自动规范化（校验 scheme、host、禁止 `javascript:`/`file:`/`content:`）。
2. **`ServerStore.kt`**（纯 Kotlin 编解码逻辑拆分以便 JVM 单测 + `SharedPreferences` 持久化）：
   - 保存多套服务器配置（`id`, `name`, `baseUrl`, `lastUsedAt`），支持新增/更新（按规范化 `baseUrl` 去重）、删除、置顶最近使用、读取上次活跃服务器。
3. **`ServerListActivity.kt`**：
   - 原生简洁深色界面（零重依赖，纯 Android View / XML Layout）：
     - 服务器列表（点击直连，长按或操作按钮编辑/删除）；
     - 「扫码配对」按钮（拉起 ZXing `ScanContract` 离线扫码，扫到配对链接直接保存并带 `?pair=...` 跳转 `WebViewActivity`）；
     - 「手动添加服务器」对话框（输入名称与 URL，即时校验格式）；
   - 启动路由：若 `intent` 未要求强制打开管理页且存在上次活跃服务器，直接进入 `WebViewActivity`；否则停留在服务器列表页。

### 4. 折叠屏零重载 WebView 宿主与原生能力（`WebViewActivity.kt` + `BenziBridge.kt` + `FoldTracker.kt`）
1. **`AndroidManifest.xml`**：
   - 权限仅申请：`INTERNET`、`ACCESS_NETWORK_STATE`、`CAMERA`（声明 `android:required="false"`，无摄像头设备也可安装）。
   - `networkSecurityConfig="@xml/network_security_config"`：允许局域网/私有网络明文 HTTP 访问（适配电脑局域网与 Tailscale HTTP 服务）。
   - `WebViewActivity` 严格声明：
     ```xml
     android:configChanges="orientation|screenSize|smallestScreenSize|screenLayout|keyboardHidden|density|uiMode"
     android:resizeableActivity="true"
     ```
2. **折叠态与铰链检测（`FoldTracker.kt`）**：
   - 通过 `WindowInfoTracker.getOrCreate(activity).windowLayoutInfo(activity)` 监听 `FoldingFeature`；
   - 将纯映射函数 `computeFoldState(...)` 抽离为可 JVM 单元测试的纯 Kotlin 函数，输出符合 S004 §7.3 的 JSON：`{ posture, hingeWidthPx, hingeOrientation, viewportWidthDp, viewportHeightDp }`；
   - 折叠/展开变化时**绝不 reload WebView**，直接通过 `webView.evaluateJavascript` 派发 `window.dispatchEvent(new CustomEvent("benzi:foldState", { detail }))`。
3. **沉浸全屏、屏幕常亮与音量键翻页**：
   - 使用 `WindowInsetsControllerCompat` 动态切换真全屏沉浸模式 + 挖孔屏短边延伸（`LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES`）；
   - `FLAG_KEEP_SCREEN_ON` 由前端按阅读设置动态开关；
   - 重写 `dispatchKeyEvent`：仅当 `volumePageTurnEnabled == true` 时拦截 `KEYCODE_VOLUME_UP` / `KEYCODE_VOLUME_DOWN`（`ACTION_DOWN` 派发 `benzi:volumeKey` `{ direction: "up" | "down" }`，`ACTION_UP` 直接消费防止弹出系统音量条）。
   - 返回键处理：优先 `webView.goBack()`，若已在历史栈顶且在非首页则按需提示或退出；页面断连/加载失败时展示内置原生重连栏（「重试」+「切换服务器」），不露出难看的系统错误白页。
4. **版本化 JS Bridge `window.BenziNative`（`BenziBridge.kt`）**：
   - 严格实现 S004 §7.3 定义的 `apiVersion: 1` 接口：
     - `device`: `getFoldState()`, `getAppInfo()`
     - `display`: `setImmersive(enabled)`, `setKeepScreenOn(enabled)`
     - `input`: `setVolumePageTurn(enabled)`
     - `server`: `openServerManager()`, `scanQr()`, `savePairing(baseUrl, name)`
     - `media`（**ASMR 预留位**）：`capabilities()` 返回 `{ version: 0, backgroundAudio: false, mediaSession: false }`，`setMetadata(metaJson)` 与 `setPlaybackState(stateJson)` 安全无副作用存根。
   - **安全源校验**：WebView 禁用 `allowFileAccess`、`allowFileAccessFromFileURLs`、`allowUniversalAccessFromFileURLs`；桥接对象在主线程校验当前页面 `origin` 必须匹配已保存服务器或当前配对目标 `origin` 后才执行敏感调用（`savePairing` / `openServerManager` 等）。
   - 每次页面 `onPageStarted` / `onPageFinished` 幂等注入 `window.BenziNative` 包装脚本（同步最新 `FoldState`）。

### 5. GitHub Actions 云端自动化工作流
1. **新建 `.github/workflows/android-ci.yml`**：
   - 触发：`push` / `pull_request`（paths: `android/**`、`.github/workflows/android-ci.yml`）与 `workflow_dispatch`；
   - `runs-on: ubuntu-latest`，使用 `actions/checkout@v4.2.2`、`actions/setup-java@v4`（`temurin`, Java `17`）、`gradle/actions/setup-gradle@v4`（`gradle-version: 8.14.2`）；
   - 运行 `gradle -p android testDebugUnitTest assembleDebug`，并上传 Debug APK 产物方便真机尝鲜测试。
2. **更新 `.github/workflows/release.yml`**：
   - 保留现有 Windows 构建与发布流程完全不变，改为拆分为两个并行构建 job（`build-windows` 与 `build-android`）以及一个汇总发布 job（`publish-release`）——或保持结构简洁清晰，确保同一个 GitHub Release 同时附带：
     - `benzi-manager-${VERSION}-x64-setup.exe`
     - `benzi-manager-${VERSION}-x64-setup.exe.sig`
     - `benzi-manager-${VERSION}-portable-x64.zip`
     - `latest.json`
     - `benzi-manager-${VERSION}-android.apk`
   - `build-android` job 从 `app/src-tauri/tauri.conf.json` 同步读取 `VERSION`，从 Secrets（`ANDROID_KEYSTORE_BASE64`、`ANDROID_KEYSTORE_PASSWORD`、`ANDROID_KEY_ALIAS`、`ANDROID_KEY_PASSWORD`）解码临时 keystore 并签名 `assembleRelease`，生成后校验 APK 存在且体积合理（打印大小），并在 `always()` 步骤清理临时 keystore。若 Secrets 缺失则输出清晰错误提示告知需要配置哪 4 个 Secret。

### 6. JVM 单元测试（`android/app/src/test/java/com/benzi/manager/`）
编写覆盖以下核心逻辑的纯 Kotlin 单元测试（将在 GitHub Actions 云端自动运行）：
- `PairingParserTest.kt`：完整配对 URL 解析、普通 HTTP/HTTPS URL 规范化、非法 scheme（`file://`、`javascript:`）拦截、含中文/特殊字符服务名解码；
- `ServerStoreCodecTest.kt`：多服务器序列化/反序列化、按 URL 去重、更新最近使用、删除、损坏 JSON 容错；
- `FoldStateTest.kt`：合屏/半折/展屏 `FoldingFeature` 映射、无铰链普通手机/平板回退判定、JSON 序列化字段校验；
- `OriginGuardTest.kt`：JS Bridge 同源校验（允许同源、拒绝跨源/端口不一致/非法 URL）。

---

## 验收标准

| # | 验收标准 |
|---|---|
| 1 | `android/` 工程结构完整、全部依赖版本精确固定且许可证合规，无任何 `.keystore`/`.jks` 或私钥残留 |
| 2 | 应用图标已从 `app/src-tauri/icons/icon.png` 正确生成全部 5 档密度 `ic_launcher.png` 与自适应图标配置 |
| 3 | `AndroidManifest.xml` 正确配置 `configChanges` 与 `resizeableActivity="true"` 保障 Fold 8 折叠/展开零重载，且 `proguard-rules.pro` 保护全部 `@JavascriptInterface` |
| 4 | 完整实现多服务器管理、ZXing 离线扫码、真全屏沉浸、屏幕常亮、音量键翻页（仅阅读器启用时拦截）及 `window.BenziNative` v1（含 `media` 预留位与源校验） |
| 5 | `.github/workflows/android-ci.yml` 与 `.github/workflows/release.yml` 语法合法、版本与 Windows 同步、Secrets 校验明确且支持同步发布 `benzi-manager-${VERSION}-android.apk` |
| 6 | 4 组纯 Kotlin 单元测试覆盖核心逻辑（说明：因本机无 JDK 17 / Android SDK，本地完成 YAML/Kotlin/Manifest/图标尺寸与内容静态校验，并由总工程师在推送后通过 GitHub Actions `android-ci.yml` 跑通真编译与单测） |

---

## 质量关卡（本机无 Android SDK 时的本地检查）

本任务不改 `app/` 下 Rust 或 TS 代码（跳过 cargo 与 vitest），但必须在交付前运行以下静态校验脚本并贴出输出：
- 验证 5 档 `mipmap-*/ic_launcher.png` 尺寸精确为 `48/72/96/144/192`；
- 验证 `.github/workflows/android-ci.yml` 与 `.github/workflows/release.yml` YAML 解析无语法错误（可用 Python 检查或基本结构验证）；
- 验证 `android/` 不含任何绝对路径、真实资料库文件名或 keystore 文件；
- 列出所有依赖名称、精确版本与许可证核对表。

按 S001 第 9 节写 `review/reviews/T-P3-003-r1-交付.md`，提交到 `task/T-P3-003` 分支。
