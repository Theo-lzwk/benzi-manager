# 验证工具入口 · Windows PowerShell 5.1 与 PowerShell 7

所有命令从仓库根目录执行。先查看 [测试矩阵](TEST_MATRIX.md) 决定验证范围。只用合成数据、临时目录和已授权环境。环境检查、原生 APK 启动、联网 WebView、真机分别记录。禁止仅凭 PATH、浏览器截图或旧报告判定设备状态。

## 验证分流

| 目的 | 从仓库根执行或查阅 |
| --- | --- |
| 快速检查模拟器工具 | `powershell.exe -NoProfile -File review/tools/android-check.ps1 -Json` |
| 跨宿主回归，默认不启动设备 | `powershell.exe -NoProfile -File review/tools/test-android-check.ps1 -Both` |
| 手势回归 | `pnpm -C app/ui test --maxWorkers=2 usePinchScale.test.ts usePullToRefresh.test.ts useSegmentSwipe.test.ts` |
| 双端构建 | `pnpm -C app/ui build` 成功后再执行 `pnpm -C app/ui build:mobile` |
| 交互与视觉 | [场景清单](SCENARIOS.md)，公共 WebView 命令待 [T-P3-034](tasks/T-P3-034-WebView验证固化.md) 实现 |
| 最终发布 | [S001 §6](specs/S001-工程规范.md)，需用户授权。工具自测不会自动发版 |

## Android 一键入口

```powershell
powershell.exe -NoProfile -File ./review/tools/android-check.ps1
# 使用试用单指定的本地 APK。下例对应 0.4.3-r1/r2，以后按当前候选替换
powershell.exe -NoProfile -File ./review/tools/android-check.ps1 -Avd Medium_Phone_API_37.0 -TrialApk "./data/releases/v0.4.2-r6-preview/本子管理器试用.apk"
```

- 第一条仅检查，列出 SDK、工具是否存在、AVD、系统镜像和加速。逐项看结果，缺少构建工具不代表不能启动。路径改变可传 `-Sdk '实际 SDK 根目录'`。多个 AVD 时显式指定 `-Avd`。默认启动等待 210 秒，慢机可传 `-TimeoutSeconds 360`。
- 第二条仅对可信任的本地试用包使用。脚本按已有 AVD 的分辨率和系统镜像创建全新临时实例，不复制原设备用户数据。选择空闲端口，核实 AVD 身份后定向安装，确认 ServerListActivity 在前台，然后关闭临时模拟器并清理。预留约 10 GB 临时盘空间及 4 GB 可用内存。试用包与正式包不互换，禁止连接不明设备、卸载用户应用、清空原 AVD 或全局重启 ADB。
- 失败分开报告 SDK 未定位、工具缺失、镜像不匹配、加速失败、开机超时、安装失败、页面未进入前台、清理失败。日志句柄可能延迟释放。只允许清理本次实例的目录，发生路径或身份异常立即停止。
- Windows 的 aapt 可能无法解析中文路径，脚本将 APK 临时复制成 ASCII 文件名并输出 SHA256、包名和版本。只接受 com.benzi.manager.trial。不要把签名材料、配对码或真实设备号写入报告。

### 跨宿主回归

在 Windows 使用独立子进程运行，可用 pwsh 替换 powershell.exe。只有一端时去掉 -Both，记录另一端未测。指定 -Both 必须能访问两个宿主，不要硬编码 Codex 运行时路径。

```powershell
$apk = './data/releases/v0.4.2-r6-preview/本子管理器试用.apk'
powershell.exe -NoProfile -File review/tools/test-android-check.ps1 -Both -TrialApk $apk
```

依次验证无效 SDK、模板探测、缺失 APK 和可选的隔离启动。原生入口的 -Json 输出 [v1 摘要](SCENARIOS.md)，失败返回非零，排障时去掉 -Json。发现成功后另看 acceleration、aapt 等布尔值。原生 PASS 仅证明 S00，WebView 另计。

维护脚本时兼容 5.1。配置写入用 .NET UTF8Encoding(false)，读取显式 UTF8。不要提前截断模拟器版本输出。区分 ADB stdout、stderr 和退出码，处理 CR CR LF。只允许身份核实后的定向安装和退出，保留超时与锁文件清理重试。

## 本机已核实的定位线索

本机示例可变，不是资料库或程序默认路径。SDK 查找顺序为显式参数、ANDROID_HOME、ANDROID_SDK_ROOT、android/local.properties 的 sdk.dir、用户目录默认位置、本机备用位置。脚本仅在子进程设置变量，不修改系统 PATH。

| 用途 | 入口 |
| --- | --- |
| Android Studio | `F:\Application\Andriod Studio\bin\studio64.exe`，目录实际拼写为 Andriod。变化时查 `$env:LOCALAPPDATA\Google\AndroidStudio*\.home` |
| SDK | `F:\Application\Android\sdk`，默认路径缺失时检查此处 |
| 模拟器 / ADB | SDK 下 `emulator\emulator.exe`、`platform-tools\adb.exe` |
| AVD 与镜像 | `$HOME\.android\avd\Medium_Phone_API_37.0.ini` 指向 Medium_Phone.avd，启动使用 -list-avds 的名字。镜像为 android-37.0 / google_apis_playstore / x86_64，WHPX |
| 构建与签名核查 | SDK 下 platforms/android-35/android.jar、build-tools/35.0.0/aapt.exe、apksigner.bat。使用 apksigner verify 核验指定产物，不读取私钥 |
| Java 与 Gradle | 仓库主工作区 data/cache/android-build 下 jdk17/bin/java.exe 和 gradle-8.14.2/bin/gradle.bat。PATH 可能优先 Java 8。缓存未入库，新 worktree 应指定主工作区缓存或独立配置同版本 |
| 原生入口 | android/app/build.gradle.kts、android/app/src/main/AndroidManifest.xml、android/app/src/main/java/com/benzi/manager/，启动 ServerListActivity，阅读承载 WebViewActivity |
| 版本来源 | app/src-tauri/tauri.conf.json，可被 Gradle appVersion 覆盖。用实际 APK 清单和桌面提交分别核实 |

## 按需进行原生构建

在独立 PowerShell 进程中执行，按本机路径调整。只修改前端且原生接口兼容时可复用试用壳。Gradle 缓存缺失时明确记录缺少的依赖，禁止静默改版本。

```powershell
$env:ANDROID_HOME = 'F:\Application\Android\sdk'
$env:ANDROID_SDK_ROOT = $env:ANDROID_HOME
$cache = (Resolve-Path './data/cache/android-build').Path
$env:JAVA_HOME = "$cache/jdk17"
$gradle = "$cache/gradle-8.14.2/bin/gradle.bat"
& $gradle --offline -p android testDebugUnitTest
if ($LASTEXITCODE) { throw '原生单测失败' }
# 仅需要重建隔离试用壳时执行
& $gradle --offline -p android -PbenziTrial=true assembleDebug
if ($LASTEXITCODE) { throw '试用构建失败' }
powershell.exe -NoProfile -File ./review/tools/android-check.ps1 -TrialApk ./android/app/build/outputs/apk/debug/app-debug.apk
```

## 联动与真机检查

1. 先核实桌面候选提交、移动端静态资源版本、试用壳包名与哈希。原生壳版本可以早于本轮网页，禁止把旧桌面服务当候选。测试 PC 服务使用隔离 BENZI_DATA_DIR、合成资料库和测试账号，限本机回环。禁止连接个人服务或复制生产凭据。
2. 使用 Android Studio Device Manager 新建独立测试 AVD 或使用已授权的测试设备。前述自动启动脚本会结束实例，不能把已关闭实例当作交互环境。手动测试时只针对确认过身份的测试序列号使用 adb -s。需要访问 PC 回环时可用定向 adb reverse 映射测试端口，结束后仅移除本次映射。遵循现有连接与来源校验，不关闭鉴权。
3. 在实际 WebView 验证连接、当前页面标识、同按钮开关和返回层、横滑与边缘返回冲突、后台恢复、刷新权限与队列完成。对应 0.4.3 特别检查 06、10、11。另用真机检查折叠姿态、边缘手感、系统字号和安全区。没有条件的逐项写未验证。
4. 只保留脱敏截图和必要错误片段。报告分列设备类型、APK 标识、服务提交、测试数据、动作、预期、结果、未测原因。仅进入服务器列表不能证明阅读功能通过。

## 桌面、网页与其他工具

- 在仓库根用 `Get-Command git,node,pnpm,cargo,rustc` 及各自版本命令定位。依赖版本以锁文件和 CI 为准。前端 ESLint、Prettier、TypeScript、Vitest、Vite 由 app/ui/package.json 管理。Rust 运行 cargo fmt、clippy、test。正式试用 Windows 构建在 app 目录执行 `cargo build --release -p benzi-manager --features custom-protocol`，先确认移动资产已生成，别与前端构建并发。
- 桌面 Vite 入口 `pnpm -C app/ui dev`，手机入口 `pnpm -C app/ui dev:mobile` 后访问 `http://127.0.0.1:1421/mobile/`。先把 BENZI_API_PROXY 指向隔离合成测试服务，勿盲连默认服务。Vite 验证不覆盖 Tauri 原生 IPC 或 Android WebView。
- Chromium 本机缓存见 `$env:LOCALAPPDATA\ms-playwright\chromium-*\chrome-win64\chrome.exe` 和 `chromium_headless_shell-*\chrome-headless-shell-win64\chrome-headless-shell.exe`。浏览器缓存不保证安装 Playwright 模块。先用 `pnpm -C app/ui exec node -p "require.resolve('playwright')"` 检查，缺失时使用已有 Node WebSocket 与本机 Chromium CDP，独立临时用户目录、随机回环端口，关闭自己启动的实例。不要借用其他项目依赖或个人浏览器。当前未内置完整公共 Mock/截图框架。
- 局部改动按受影响布局抽查，跨端终验可用桌面 960×625、1320×850，手机 332×748、390×844，折叠 690×960、840×970、940×615。按风险组合日夜、渐变、大字、弹层边缘和触控。复用同一候选的截图，避免所有状态与分辨率机械全排列。
- CI 与发版核查入口为 .github/workflows/ci.yml、android-ci.yml、release.yml。GitHub 操作须遵循授权，不用发布流程代替本地测试。
