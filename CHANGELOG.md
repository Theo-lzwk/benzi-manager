# 更新日志

本文件采用 [Keep a Changelog](https://keepachangelog.com/) 格式。

## [0.1.0]

进入 P1。

### 新增

- 平台层（T-P1-001）：新 crate `benzi-platform`，提供 `volume_of`、`mounted_volumes`、`find_mount_by_serial`、`split_volume_path`，用来按卷序列号识别外置盘、在盘符变化后找回根目录。路径先解析为真实路径（处理 subst 盘符和目录联接），只返回真实盘符，单个盘符出错时跳过并记录。轮询一次约 0.2 ms。附带示例 `volinfo`。

### 规格

- S002 D1.3：roots 自增 id、删根取消排队任务、设置取值范围、缩略图库被锁时不重建。
- S002 D1.4：访问资料库一律用扩展路径（`\\?\`），避免名字末尾的 `.` 和空格被 Win32 去掉。

## [0.0.6]

### 新增

- IPC 契约（T-P0-007）：新 crate `benzi-ipc` 定义 S002 的全部 IPC 类型、22 个命令和 6 个事件，由 `ts-rs` 生成 `app/ui/src/ipc/bindings.ts`；绑定过期或命令漏注册时测试失败。界面只能经 `src/ipc` 调用后端（ESLint 限制）。除 `app_info` 外的命令先注册为「尚未实现」占位。

## [0.0.5]

- 修复：界面测试不再写死版本号，升版本号后 CI 不再失败（T-P0-HF1）。

## [0.0.4]

### 新增

- 性能验证 A（T-P0-003）：`app/spikes/transport` 对比本地 HTTP 图片服务与 Tauri 自定义协议的封面墙、翻页、预加载、大图、取消和缓存表现。

## [0.0.3]

### 新增

- 性能验证 B（T-P0-004）：`app/spikes/decode` 图片解码、缩放、WebP 编码、多线程吞吐、超大图缩放和缩略图存储（SQLite / 散文件）基准。

## [0.0.2]

### 新增

- 性能验证 C（T-P0-005）：`app/spikes/scan` 扫描遍历、增量检测、局部指纹、实时监控基准；`app/spikes/synthlib` 合成测试资料库生成器。

## [0.0.1]

### 新增

- 搭建 Rust 工作区、Tauri 2 桌面外壳、React 界面和 Windows CI。
- 首页显示版本、数据目录和资料库可读状态，支持深浅主题切换。

## [0.0.0] - 仓库初始化

### 新增

- 初始化仓库规范文件和开发环境检查脚本。
