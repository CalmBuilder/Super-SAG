# 更新日志 / Changelog

## 0.1.1

- **表格与公式检索**：按完整行检索长表格并保留表头，支持定位表格引用；多行公式保持完整。升级后会重建 Markdown 和 HTML 索引，回退旧版前需恢复升级前的数据备份。
- **目录选择与搜索**：添加文件夹时可切换常用位置和磁盘、输入或粘贴路径；CLI 支持多次使用 `--path` 搜索多个目录并统一排序。
- **文档阅读与问答**：未保存打开方式时，已有 Markdown 以查看模式打开，可切换编辑；回答来源卡片可在设置中关闭，内置助手支持流式回答。
- **剪藏与文档组件**：改进网页剪藏的保存状态和错误提示，更新 Windows 文档组件依赖以处理中文用户目录。
- **其他改进**：导入的 Agent 聊天可从提问定位到同轮回答，思考强度控件支持更清晰的恢复默认操作。

### English

- **Table and formula search**: Long tables are indexed by complete rows with their headers, citations can locate table rows, and multiline formulas stay intact. Markdown and HTML indexes rebuild after upgrading; restore a pre-upgrade data backup before returning to an older version.
- **Folder selection and search**: Switch between common locations and drives, or enter and paste paths when adding folders. The CLI accepts repeated `--path` options to search multiple directories with shared ranking.
- **Reading and Q&A**: Existing Markdown opens in View mode when no opening mode is saved and can be edited in place. Answer source cards can be hidden in settings, and the built-in assistant streams answers.
- **Clipping and document components**: Improve web clip save status and error reporting, and update the Windows document component dependencies for user directories containing Chinese characters.
- **Other improvements**: Search in imported agent chats can open the answer from the same turn, and the reasoning effort control has a clearer reset action.

## 0.1.0

- **首次发布**：提供 Super-SAG 桌面、CLI 与网页访问，支持文档索引、搜索和模型问答。Windows x64 安装包未签名；macOS Apple Silicon / Intel 测试包仅使用临时签名，未经公证。分享码和文档组件在线下载暂不可用。

### English

- **Initial release**: Super-SAG provides desktop, CLI and browser access for document indexing, search and model-assisted answers. The Windows x64 installer is unsigned; the macOS Apple Silicon and Intel test builds are ad-hoc signed and not notarized. Share codes and online document-component downloads are not currently available.
