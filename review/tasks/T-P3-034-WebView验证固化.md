# T-P3-034 · Gemini Neon 固化 Android WebView 验证

## 复制给 Gemini 的启动命令

> 请作为本项目总工程师执行 review/tasks/T-P3-034-WebView验证固化.md。直接落实公共验证工具、自动回归、独立复审和使用说明，完成后提交本地交付。先核实 r2 成功方法和当前公共脚本，复用已有能力。不要重做 r2 业务，不动真实资料库、个人设备或签名，不发布。若某环境无法实跑，交付已验证部分，逐项说明阻塞与下一步。

## 固定输入

| 字段 | 本轮值 |
| --- | --- |
| 目标 | 将 0.4.3-r2 一次性成功的 AVD + WebView 方法做成 Codex 和 Gemini 共用的离线工具 |
| 前置 | 先读 GEMINI.md、AGENTS.md、S001 安全红线及 [HANDOFF](../HANDOFF.md)、[验证手册](../VALIDATION.md)、[场景协议](../SCENARIOS.md) |
| 基线 | 从含本任务书及双版本 android-check.ps1 的本地提交开始，核对 git status、git log 和 38a790a 的祖先关系。不要重置用户工作。总工在干净基线上准备 task/T-P3-034 |
| 参考 | [r2 交付第 2 节](../reviews/T-P3-033-r2-返修-交付.md)、[复审](../reviews/T-P3-033-r2-返修-审查.md)。优先取回你在 r2 自己生成且仍可访问的脱敏脚本，禁止遍历私人对话库或复制登录态。找不到就依据报告和当前源码重建必要部分，明示推断 |
| 工具 | Windows PowerShell 5.1 与 pwsh 7，两者均须兼容。已有 AVD 启动、包名校验、原生前台确认、清理和 JSON 结果，不得复制出第二套 |
| 输入产物 | 已验证的试用壳，app/ui/dist-mobile，当前应用源码 SHA。不存在时先生成前端构建，缺少可信 APK 或镜像时停止相应设备步骤 |
| 输出 | 共用命令、固定场景、自动化正反例、脱敏 JSON、文档、独立复审和本地交付。不得改用户产品行为 |

## 权限和分工

依 S001，G 负责 review/tools 下的工具脚本与工程文档，D 负责场景设计、用例与隔离复现，R 以新上下文独立验证并报告问题。不得让开发角色绕过工具目录限制。无独立会话能力时写待独立复审。仅总工可改以下工具及入口。

- review/tools/android-check.ps1、test-android-check.ps1、review/tools/webview/ 下的公共脚本、合成数据和测试，按需新增 review/tools/webview-check.ps1。
- review/VALIDATION.md、SCENARIOS.md、TEST_MATRIX.md、COMPONENTS.md、HANDOFF.md 的相关段落及 review/reviews/T-P3-034-r<N>-交付.md、同轮自审与审查记录。
- app/、android/、真实数据与样本只遵守原权限。禁止更改业务代码、Manifest、Gradle、CI、签名、版本、依赖、任务书、规范或打开调试后门。只用现有 Node、PowerShell、ADB 和已验证环境。不要为了执行测试全局安装软件。

## 固定命令接口

以下是**需要实现的目标接口**。当前已实现的原生检查与测试入口保持兼容。建议使用单独的 webview-check.ps1，公用同一套受控 AVD 生命周期。脚本仅通过受支持参数选择固定场景，禁止任意脚本路径、命令字符串和任意远程地址。

```powershell
# 从仓库根执行。5.1 用 powershell.exe，7 用 pwsh
powershell.exe -NoProfile -File review/tools/android-check.ps1 -Json
powershell.exe -NoProfile -File review/tools/test-android-check.ps1
$apk = './data/releases/v0.4.2-r6-preview/本子管理器试用.apk'
powershell.exe -NoProfile -File review/tools/webview-check.ps1 -TrialApk $apk -Dist ./app/ui/dist-mobile -Scenario smoke -Json
pwsh -NoProfile -File review/tools/webview-check.ps1 -TrialApk $apk -Dist ./app/ui/dist-mobile -Scenario r2 -Json
```

- 必须支持 -Sdk、-Avd、-TrialApk、-Dist、-TimeoutSeconds、-Scenario、-Json。默认 smoke，r2 一次启动跑 S01、S02、S04、S05、S09 的访客 UI 分支、S11。支持按编号单独复现。可选 -EvidenceDir 指向隔离输出目录，每次使用独立子目录，不覆盖既有文件。
- 若宿主缺少 pwsh，优先在 5.1 完成可执行部分。另一端由具备对应宿主的复审会话运行同一提交，不能用同一宿主冒充。脚本保持 ASCII 源码或 5.1 可识别的带 BOM 源码。配置文件用 UTF-8 无 BOM。不要把中文路径直接写成依赖本机代码页的脚本字面量。

## 实现顺序与关键陷阱

1. **一次启动，统一清理。** 将现有原生脚本的生命周期按需抽成共用函数，保留原参数和错误码。WebView 验证必须发生在确认 ServerListActivity 已恢复之后、finally 清理之前。现有独立进程返回时模拟器已经关闭，不能先调用该进程再盲接一个设备。始终核实临时 AVD 名称与序列号，严禁选择第一个设备、adb kill-server、删除全部反向映射或杀死所有模拟器。
2. **隔离服务。** 用回环地址和动态空闲端口启动 Node 合成服务，默认 80 本确定性作品，使用稳定 ID、简易本地封面、作者、合集、系列、书签及管理员与访客账号。首批扩展夹具仅需 empty、short、long、慢响应和失败。接口形状以 mobile/api.ts、useLibraryRefresh.ts 和实际路由为准。不要读取真实库、生产地址或外部资源。未匹配 API 报错，禁止全部兜底成功。
3. **核实资源。** 挂载 /mobile/ 到本次构建的 index.html，正确处理 /mobile/index.html、静态资源路径、查询参数和 MIME 类型。拒绝越界文件和目录穿越。验证页面确实请求了本次构建的 JS，出现数据后再开始交互，记录构建指纹。禁止只凭 HTTP 200 或 Activity 名报告 WebView 通过。
4. **定向映射和连接。** 使用已验证的临时设备，adb reverse 仅添加本次空闲端口映射，拒绝覆盖旧映射。通过 UI 层级、控件标识、焦点和相邻标签定位地址框，不能只按第几个 EditText 或绝对坐标输入。核实输入及连接结果。保留原来源校验，禁止关闭鉴权。不要依赖 WebView 开启远程调试。ADB 文本流按退出码和业务信号判断，二进制截图使用无损字节流或单独的设备临时文件并定向拉取。
5. **事件驱动。** 设置启动、连接、场景、清理的独立超时和总超时。按 UI 就绪、稳定锚点和请求计数等待。只对明确的启动瞬态做有限重试。重复执行不得把首轮失败改报为通过。高成本截图仅记录前后关键帧与失败帧，日志保留必要摘要。
6. **资源回收。** 正常、失败、超时都要撤销自己创建的 reverse，停止本次服务，结束自己的 AVD 并清理自己创建的临时目录。不得覆盖首个失败原因。身份不明时保留现场并报告 BLOCKED，禁止无差别清理。输出目录与临时目录隔离。禁止将真实设备号、令牌、私人路径和截图写入仓库。

## 固定验收

| ID | 复现与断言 |
| --- | --- |
| smoke | 原生启动、地址填写、回环连接、当前构建资源加载、合成书架首屏可交互，退出无本次映射与实例残留 |
| S01 | 80 本以上滚动到中段，至少 3 轮约 150ms 快切“收藏→书架→我的→书架”。对比可见作品与像素偏移，额外 listWorks=0。稳定画面只证明最终位置，未采首帧不得宣称无闪烁 |
| S02 | 单指左滑“合集→系列→书签”，再右滑，首尾不循环，不误开详情 |
| S05 | 更多菜单第一项为刷新，再点关闭，点外部不穿透 |
| S04 | 顶部下拉越阈值，POST /api/v1/library/refresh 恰好一次，轮询完成并回刷当前列表一次。低于阈值为零次。对照动作前计数，不将初始化混入 |
| S09 | 访客入口只刷新列表，扫描请求零次。Mock 不代表真实鉴权验证 |
| S11 | 从详情进入合成作者页，工具栏右对齐且功能齐备，保留作者约束，局部刷新不触发全库扫描 |

失败用例至少包含缺失入口文件、错误 APK、连接失败、服务超时与场景中断。验证非零退出、错误阶段和资源回收。真实折叠姿态、多指手感、真实后端鉴权与入库链路不得由单指或 Mock 代替。支持不了的断言明确列为人工检查或 NOT_RUN。

## 交付和复审

- 复用 [JSON 协议](../SCENARIOS.md)。-Json stdout 唯一对象，必须区分 shell 启动、WebView、自动断言、截图人工复核和未测。不得为使脚本全绿改产品逻辑或降级标准。
- 同一候选上 5.1 与 7 分别跑原生检查和 WebView smoke，至少一个宿主跑完整 r2。冷启动后再跑单场景，核查重复执行无残留。缺少宿主时仅标该宿主待验。审查原生脚本兼容性与初次失败保留。
- 完成后更新使用命令、环境依赖、场景状态与交接文件。总工写明验证 SHA、各宿主结果、未验证项、失败恢复证据和最短复跑命令。独立复审确认后本地提交。不得合并、推送、打标签、构建产品发布包或生成用户试用任务。
