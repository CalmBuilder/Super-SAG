## 0.1.6

- **添加文件与重新索引**。桌面端可将多个文件复制到资料文件夹，同名文件自动编号。桌面和个人网页可单独重建已索引的文件，原件保留。
- **文档解析**。桌面支持使用本机已安装的 MinerU。使用问答模型解析 PDF 时可设置并行页数。改进 Markdown、HTML 表格及 OCR 公式的显示。
- **检索与回答**。缓存文件名检索词，精确文本搜索可并行筛选文件，并保留分页顺序。改进流式推理显示、长对话压缩与 MCP 参数检查。
- **决策模型**。支持 Luna 兼容的决策接口。自定义接口遇到明确的旧版协议字段错误时，可在原时限内按 SystemOne 格式重试一次。
- **CLI 兼容性**。同时添加父目录与子目录时，子目录可继承父目录的索引状态。后台服务可以独立拒绝无法识别的请求，其他请求继续处理。

### English

- **Add files and rebuild indexes**. Desktop users can copy multiple files into a library folder. Duplicate names receive a numbered suffix. Desktop and personal web users can rebuild an individual file's index while keeping its original.
- **Document parsing**. The desktop app supports a locally installed MinerU. PDF parsing with an answer model supports configurable page concurrency. Formula rendering improves in Markdown, HTML tables, and OCR output.
- **Retrieval and answers**. Filename search terms are cached, and exact text search can screen files in parallel while preserving pagination order. Streaming reasoning, long-conversation compaction, and MCP argument validation are improved.
- **Decision models**. Luna-compatible decision endpoints are supported. A custom endpoint reporting a specific legacy schema error can be retried once in SystemOne format within the original deadline.
- **CLI compatibility**. When parent and child folders are added together, the child can inherit its parent's indexing status. The background service can reject an unknown request while serving the other requests.

### 下载 / Download

- Windows x64 已完成安装和原位升级验证。下载 `Super-SAG-0.1.6-Windows-x64-setup.exe` 手动安装，文件摘要见 `SHA256SUMS.txt`。
- macOS 安装包待平台构建与验收。本次 Windows 安装包未做 Authenticode 代码签名，发布页暂不提供自动更新清单。
- The Windows x64 installer has passed installation and in-place upgrade checks. Download `Super-SAG-0.1.6-Windows-x64-setup.exe` for manual installation. Verify the download with `SHA256SUMS.txt`.
- macOS downloads are pending platform builds and acceptance checks. The Windows installer is not Authenticode-signed. An automatic update manifest is not included.
