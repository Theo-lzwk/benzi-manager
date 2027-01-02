# 验证入口 · Windows PowerShell

按[测试矩阵](TEST_MATRIX.md)选范围，按[场景](SCENARIOS.md)记录证据。同提交每项权威测试一次，复审、终审共用。失败留首错，未命中或缺条件记未测。

## 离线确定性测试

在独立 PowerShell 进程、仓库根目录开始。仅使用小型临时数据、模拟网络和隔离账号。覆盖迁移、权限、备份、IPC / HTTP 契约、扫描损坏包和 UI 逻辑。禁止个人数据库、真实内容与对外请求。下列命令逐项检查退出码，失败先定位。

```powershell
$env:BENZI_LIBRARY = $null
$env:BENZI_API_PROXY = $null
$env:BENZI_DATA_DIR = (New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))).FullName
Set-Location app
pnpm.cmd -C ui lint
pnpm.cmd -C ui typecheck
pnpm.cmd -C ui test
pnpm.cmd -C ui build
pnpm.cmd -C ui build:mobile
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked -- --skip library_is_usb_without_seek_penalty --skip data_volume_and_drive_polling --skip jobs_stress_ten_thousand --skip sources::tests::budget_checks:: --skip budget::exact_boundary_and_overflow
cargo build -p benzi-manager
```

- 与 [Windows CI](../.github/workflows/ci.yml) 同步。移动资源须在 Rust 编译前生成。直接运行 Vite 构建不查类型，Tauri 打包钩子统一查一次。结束后核对路径，仅清理本次新建的临时目录。
- 默认跳过设备探测、万任务压力、微字节预算探针与已有 ignored 项。禁止批量启用 ignored。保留 scanner 等临时目录测试，写入、损坏、删除和恢复只用一次性夹具。

## 真实库只读验收

仅用于多作品冒烟和发版性能参考。另开进程，核实 BENZI_LIBRARY 指向 `J:\benzi`、根在线且无重定向，BENZI_DATA_DIR 为库外全新目录。条件不明立即停止，不回退个人库、样本或模拟成绩。禁用索引副本、改包、删页、回收站和上传。只记录匿名统计。

冒烟核对扫描、检索和阅读结果。发版用 Release 正常配置，按 [S001 §11](specs/S001-工程规范.md) 记录实测分布。人为缩预算和理论并发只观察，不退修。

## Android 与视觉检查

回到仓库根目录。先执行 `powershell.exe -NoProfile -File review/tools/android-check.ps1`。缺 PATH 不能断言未安装。核对 SDK、AVD、镜像、加速与 aapt。跨宿主用 `powershell.exe -NoProfile -File review/tools/test-android-check.ps1 -Both`。

- 只对可信的 com.benzi.manager.trial 使用 -TrialApk。核实包名、哈希与目标设备，使用临时实例，不碰个人设备数据，不全局重启 ADB。失败区分工具、启动、安装、页面与清理。原生启动只证明 S00，WebView 和真机分别验证。T-P3-034 仅用户指派时执行。
- 需要原生构建时在独立进程配置 Android SDK、JDK 17 与 Gradle 8.14.2，运行 `gradle --offline -p android testDebugUnitTest`，试用壳另用 `gradle --offline -p android -PbenziTrial=true assembleDebug`。缓存缺失不得静默换版本。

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
