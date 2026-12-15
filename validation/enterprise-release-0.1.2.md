## 主要更新

- **单文件重新索引**。有目录写入权限的成员可从文件菜单重建单个文件。服务会检查文件版本和目录权限，并保留原件。个人桌面模式支持将多个文件复制到资料文件夹，同名文件自动编号。
- **文档解析**。使用问答模型解析 PDF 时可调整并行页数。个人桌面模式支持本机 MinerU，企业网页继续使用已配置的托管供应商。改进 Markdown、HTML 表格和 OCR 公式的显示。
- **检索和问答**。文件名检索使用词项缓存。精确文本搜索可并行筛选文件，保持结果和分页顺序。改进流式推理显示、长对话压缩及 MCP 参数检查。
- **决策模型与 CLI**。支持 Luna 兼容接口，并在明确的协议字段错误下于原时限内尝试一次 SystemOne。修复并行添加父子文件夹时子目录误报移除的问题。

## 下载与部署

本版本提供 Linux x86_64 企业部署包，内含 Docling 文档组件。请下载同一版本的全部分卷、校验文件和部署说明，然后按 `README.txt` 校验和解包。已有实例沿用自己的数据目录。

## English

- **Reindex one file**. Members with folder write access can rebuild the index for one file. The service verifies the file revision and folder permission and preserves the original. Personal desktop mode also supports copying several files into the library with numbered names for duplicates.
- **Document parsing**. PDF parsing through an answer model supports configurable page concurrency. Personal desktop mode supports local MinerU. Enterprise web mode continues to use its configured hosted provider. Formula rendering improves in Markdown, HTML tables, and OCR output.
- **Retrieval and answers**. Filename terms are cached. Exact text search can screen files in parallel while preserving result order and pagination. Streaming reasoning, long-conversation compaction, and MCP argument checks are improved.
- **Decision models and CLI**. Luna-compatible models are supported with one deadline-bounded SystemOne retry for explicit schema errors. Concurrently adding a parent and child folder no longer makes the child appear removed.

The Linux x86_64 enterprise bundle includes the Docling document component. Download all parts, checksums, and deployment instructions for this version. Existing installations retain their data directory.
