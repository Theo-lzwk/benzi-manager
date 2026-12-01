# 更新日志

本文件采用 [Keep a Changelog](https://keepachangelog.com/) 格式。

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
