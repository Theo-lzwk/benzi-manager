# r2 后续工程工具核验 · 2026-12-26

本次是总工脚本与文档修订，应用基线 274feea，原报告 38a790a。未改 app 或 android 代码。未执行产品全量或重新发版。本记录是工具实测，未做独立模型复审。

- 首轮 Windows PowerShell 5.1 排错发现版本命令提前关闭管道、模拟器身份返回多余 CR。后者导致首次实例未自动回收。经独立读取完整临时 AVD 名称核对后，已关闭该实例，手动删除残留目录被环境策略拒绝。最终脚本兼容 CR CR LF、UTF-8 无 BOM 配置和独立 stderr，保留身份不符拒绝退出保护。
- 最终用 [验证手册](../VALIDATION.md) 的 test-android-check.ps1 -Both -TrialApk 命令执行。PowerShell 5.1.26100.9444 与 7.7.0 各验证不存在 SDK、环境发现、缺失 APK、真实试用壳隔离启动。共 8/8 预期符合。两个完整场景耗时 106850 ms 和 114312 ms，含清理。两次均核实安装、前台 ServerListActivity、临时实例清理及 JSON 的 webView=NOT_RUN。
- PowerShell 7 额外设置 -TimeoutSeconds 1，预期启动超时，实测非零退出，stage=boot、errorCode=android.boot、cleanup=ok。5.1 未另跑强制超时。
- 脚本结果仅限原生层。r2 交互历史证据见 [原交付](T-P3-033-r2-返修-交付.md)，新公共 WebView 工具待 [T-P3-034](../tasks/T-P3-034-WebView验证固化.md) 完成。独立复审时请同时验证原生拒绝路径和新 WebView 场景。
