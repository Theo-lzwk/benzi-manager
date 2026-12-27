# T-P3-034 r2 · 公共验证工具兼容性与 S01 返修

## 执行范围

用户指定 Gemini 继续承担工具总工。在原仓库 F:/Project/benzi manager 的 task/T-P3-034 工作，基线 e269016。先读 AGENTS.md、review/HANDOFF.md、S001、S007、T-P3-034 原任务书和交付记录。核实 git status，保留已有改动。只改原任务允许的 review/tools/android-check.ps1、test-android-check.ps1、webview-check.ps1、webview/ 相关脚本及测试，必要的验证文档和 review/reviews/T-P3-034-r2-交付.md、独立复审记录。不要改本任务书所在的 T-P3-033 工作区、产品、依赖、签名或版本，不合并、不推送。只用离线合成服务、隔离临时 AVD 和原有可信试用壳，不操作个人设备、浏览器或真实资料库。总工与独立复审分离，无独立上下文如实记录待复审。

## 复现证据与验收

1. 两个 Node 路径。Codex 宿主有系统 Node 24 和运行环境自带 Node。Get-Command node -CommandType Application 返回多条，test-webview-check.ps1:23、webview-check.ps1:125–127 把多个 Source 当成单个可执行文件。默认环境下 -Both 原生离线通过，WebView 离线报两条路径拼接，5.1 和 7.7.0 smoke 及 5.1 r2 都在 connect 失败且 cleanup=ok。仅在当前进程临时保留 PATH 第一项 Node 后，双宿主离线、7.7.0 smoke 150066ms、5.1 smoke 144530ms 都通过。7.7.0 原生启动 126404ms 通过。请按 PATH 优先顺序明确选一个应用，核验退出码并保留脱敏错误阶段。补临时多路径、含空格路径、单路径及找不到 Node 反例，禁止永久改 PATH 或安装软件。其他可执行文件查同类问题，按需修。
2. 单 Node、5.1、-Scenario r2 -TimeoutSeconds 480 首次进入 S01 即失败，155781ms，cleanup=ok。3 轮，collectionsDelta=3，快切前后 ID 都为 13–18，matchedWorksCount=6，maxTopDeltaPx=53，pixelMatchRatio=1，pixelExactMatch=true，extraListWorks=0，未采首帧。请核对 runner.mjs 的前后稳定条件、UI 树与截图时序、坐标参照系、重复节点命中及移动中取样。记录必要的每项相对位置和时间顺序，区分工具与产品，别先假定是惯性。验收前后均稳定、测量同一对象；不稳定须有明确失败，不可直接用最后一次样本。加可离线复现的稳定、暂时漂移、持续不稳定和实际移位反例。不得放宽阈值、忽略坐标、用截图相同直接判通过，不能用循环跑绿代替根因。若确认是产品问题，给出最小证据交 Codex。
3. 给 r3 接入留出 S04 兼容性。时间允许时，在不改 r2 断言和产品的前提下把旧成功文案与扫描请求计数分离，保留 r2 完整通过标准。r3 提示将为 2.5 秒“刷新成功”或“新增 N 部作品”，本次无 r3 候选，不要宣称验证通过，不提前实现猜测的 API。优先完成前两项。

## 最短复跑顺序

先运行环境检查，再跑廉价反例，修复后串行跑设备。PowerShell 7 没有时如实注明，交给 Codex 在同一提交补验。证据放隔离临时目录，清理自有资源。若收到此单时 Codex 正在跑模拟器，先做离线工作，等其退出再启动自己的。

~~~powershell
powershell.exe -NoProfile -File review/tools/android-check.ps1
powershell.exe -NoProfile -File review/tools/test-android-check.ps1 -Both
powershell.exe -NoProfile -File review/tools/webview/test-webview-check.ps1 -Both
$apk = './data/releases/v0.4.2-r6-preview/本子管理器试用.apk'
powershell.exe -NoProfile -File review/tools/webview-check.ps1 -TrialApk $apk -Dist ./app/ui/dist-mobile -Scenario smoke -Json
powershell.exe -NoProfile -File review/tools/webview-check.ps1 -TrialApk $apk -Dist ./app/ui/dist-mobile -Scenario S01 -TimeoutSeconds 480 -Json
powershell.exe -NoProfile -File review/tools/webview-check.ps1 -TrialApk $apk -Dist ./app/ui/dist-mobile -Scenario r2 -TimeoutSeconds 480 -Json
~~~

无 pwsh 时去掉 -Both；具备时补 pwsh 原生和 WebView smoke。记录首次失败、修复、同提交复验、构建指纹、清理、未测范围和本地提交 SHA。不要在报告里写真实路径、令牌、序列号和私人截图。完成后发给用户交接摘要，供 Codex 复核后接入。


## 补充交叉复验

同一 e269016 和原 r2 资产，单 Node 环境 pwsh 7.7.0 完整 r2 通过，263566ms，cleanup=ok。S01 前后均 15–20，3 轮，collectionsDelta=3，6 项匹配，最大偏移 0，像素完全一致，额外列表请求 0。S02、S05、S04、S11、S09 也通过。不能从这两次推定为宿主版本导致。Codex 验证已退出，可以使用隔离 AVD。
