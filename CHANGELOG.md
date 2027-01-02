# 更新日志 / Changelog

## 0.1.14

- **Windows 原位升级** 桌面程序改用 `super-sag-desktop.exe`。安装前检查目录和程序归属。确认两个卸载入口共用当前 Super-SAG 目录后，升级完成会移除失效的 SAG Wiki 入口，保留知识库、设置和会话。

### English

- **Windows in-place upgrades** The desktop executable is now `super-sag-desktop.exe`. Setup checks the folder and installed app before copying files. When both uninstall entries point to the same verified Super-SAG installation, setup removes the stale SAG Wiki entry after the upgrade and preserves libraries, settings and chats.

## 0.1.13

- **单文件问答** 从文件进入对话，提问框显示文件名。可直接移除文件限制，或切换目录并清除旧引用。
- **个人版文件管理** 可勾选或全选当前视图的文件，查看文件夹总大小、文件数和子目录数。
- **决策模型** 自定义 Jev 接口可预览评分字段，重新测试通过后保存。切换接口或模型时清除失效映射。
- **表格统计** 区分多表、分组过多和参数冲突，提示助手缩小统计范围并复核文件版本。

### English

- **Single-file chat** See the selected file in the composer. Remove the restriction or switch to a folder to clear the previous reference.
- **Desktop files** Select multiple files in the current view and inspect recursive folder totals.
- **Decision models** Preview custom Jev score fields and retest before saving. Changing the endpoint or model clears stale mappings.
- **Tables** Distinguish multiple tables, excessive group counts and conflicting arguments. Check the source revision before returning guidance.

## 0.1.12

- **会话管理** 按日期浏览会话，搜索历史内容，批量删除选中的会话。打开历史会话时恢复上次的查询范围，已失效的目录需要重新选择。
- **文件检索** 快速搜索根据本地匹配特征调整排序，深入检索在候选片段中进一步筛选。可从回答的引用打开原文核对。
- **表格问答** 更新工具选择说明，保留按标识去重、统计口径分列、引用原表和冲突值单列的规则。遇到多张相似表格时仍需确认来源与统计单位。
- **桌面工作区** 从链接批量导入网页，保存为 Markdown。按模型管理技能，排队发送后续问题。定时任务可结合文件、网页和已配置的工具生成报告。
- **图片处理** 可在解析器和视觉模型之间选择，或由解析器先提取文字和表格，再由模型补充描述。回答插图可选内嵌或图库。

### English

- **History** Browse by date, search conversations and delete selected items together. Reopening a conversation restores the previous scope. Select a new scope if a folder is unavailable.
- **Search** Quick search uses local match features to rank results. Deep search filters candidate passages. Open citations to verify the source.
- **Spreadsheets** Updated tool selection guidance retains distinct counts, alternative definitions, source references and separate reporting of conflicting values. Check the source and unit when several tables look alike.
- **Desktop workspace** Import multiple pages as Markdown, manage skills per model and queue follow-ups. Scheduled reports can use files, web pages and configured tools.
- **Images** Choose a parser, a vision model or a combined workflow that extracts text and tables before generating descriptions. Display figures inline or in a gallery.

## 0.1.11

- **表格统计** 支持按条件筛选、分组和去重，核对合计、平均值、极值和并列记录。区分非空行、不同编号和缺失编号。对转换后丢失标签的数字汇总行增加交叉核对，减少重复计入。
- **问答与引用** 分开呈现不同口径和冲突来源，提醒助手避免将同一指标的冲突值相加。改进表格引用的显示、追问依据和版本校验。
- **范围限制** 统计以当前可读的转换正文为准。多层表头、缺少单位或无法区分明细和汇总时，仍需核对原表。

### English

- **Spreadsheet statistics** Filter, group and deduplicate rows. Check totals, averages, extremes and ties. Distinguish filled rows, distinct identifiers and missing values. Cross-check numeric totals that lost their labels during conversion.
- **Answers and citations** Separate conflicting reports and different definitions. Instruct the assistant to avoid adding conflicting figures for one measure. Improve table citations, follow-up evidence and revision checks.
- **Scope** Statistics use the readable indexed conversion. Check the original for ambiguous headers, units and totals.

## 0.1.10

- **阅读外观** 在 Markdown 预览中调整主题、字号和宽度。个人桌面端可导入 Typora CSS 主题，独立管理应用与正文外观。
- **文件名搜索** 通过 CLI 的 `find` 和 MCP 的 `find-files` 按名称或扩展名查找文件，用 `show-image` 读取获准查看的图片。
- **文档预览** 改进 MinerU 转换稿中 HTML 表格的显示，保留代码块，并隐藏作为图片说明的自动生成哈希名。
- **桌面操作** 可对单个外部工具服务选择始终允许，从侧栏查看索引状态及可用更新。

### English

- **Reading** Change the theme, text size and width of Markdown previews. The desktop app can import Typora CSS themes.
- **Filename search** Find files by name or extension with CLI `find` and MCP `find-files`. Use `show-image` to view authorized images.
- **Previews** Render HTML tables from MinerU, preserve code blocks and hide automatically generated hash captions.
- **Desktop controls** Remember tool approval per server and check indexing progress and updates in the sidebar.

## 0.1.9

- **文件整理** 切换网格和列表，按名称查找，多选后拖动或复制、剪切和粘贴。移除索引时可以选择同时把原件移入回收站。
- **阅读和问答** 用导图定位 Markdown 章节，在长文档中查找，选中文字发起提问。改进表格统计和任务报告的引用显示。
- **备份与恢复** 导出本地备份时可选择附带原件和转换缓存。包含模型密钥的备份需要设置密码。

### English

- **File management** Switch between grid and list views, filter by name, select multiple items and move or copy them. Removing an index entry can optionally move the original to the system trash.
- **Reading and chat** Navigate Markdown using a document map, search long documents and ask about selected text. Check citations in spreadsheet answers and scheduled reports.
- **Backup and restore** Include originals and conversion caches in a local backup. A password is required when including model keys.

## 0.1.8

- **桌面文件夹重命名**。在侧栏或「文件」页右键点击已加入知识库的文件夹或子文件夹，选择「重命名」。磁盘上的文件夹会同时改名，索引、会话引用和定时写作路径会随之更新。遇到同名文件夹或相关任务正在运行时，可以根据提示改用其他名称或等待任务结束。
- **附图问答与原文引用**。修复附带照片提问时的知识库检索。使用支持图片输入的模型，可根据照片提供的线索继续搜索选定的知识库，并打开回答里的原文引用。

### English

- **Rename desktop folders**. Right-click a library folder or subfolder in the sidebar or on the Files page and choose Rename. The folder is renamed on disk, and the app updates its index, conversation references, and scheduled writing paths. If the name already exists or a task is running, choose a different name or wait for the task to finish.
- **Search and cite sources when asking about photos**. Image-capable models can continue searching the selected library when a question includes a photo. Open citations in the answer to check the original passages.

## 0.1.7

- **定时写作**。在个人桌面工作区选择资料和输出文件夹，按模板试写或定时生成 Markdown。任务支持用量预估和运行历史。
- **深度检索**。显示检索阶段和后台运行状态，改进选中段落内的扩展和排序。
- **按行读取**。CLI 和 MCP 可按行读取已索引文本，并沿用已有访问权限。
- **模型推理**。改进 DeepSeek 工具调用中的推理回传，并中止部分模型重复输出的推理。

### English

- **Scheduled writing**. Choose sources and an output folder in the personal desktop workspace. Preview a template or schedule Markdown generation, with usage estimates and run history.
- **Deep search**. Show search stages and background activity, and improve passage expansion and ranking within the selection.
- **Read text by line**. The CLI and MCP can read indexed text by line under existing access permissions.
- **Model reasoning**. Improve reasoning replay during DeepSeek tool calls and stop repeated reasoning from certain models.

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

## 0.1.5

- **回答引用插图**：回答和来源面板可展示相关插图，支持查看和放大；已保存回答保留图片快照。并非所有文档或既有转换结果都包含可用图片。
- **文档转换**：改进 Docling 和 MinerU 图片提取及 PDF 分段转换，修复文档组件输出目录处理。
- **Excel 隐藏行**：未设置过的用户默认索引筛选和手动隐藏的行；已有手动关闭的选择保持不变，切换设置后会重建相关索引。

### English

- **Figures in cited answers**: Answers and source panels can show relevant figures, with viewing and enlargement. Saved answers retain figure snapshots. Not every document or existing conversion contains usable figures.
- **Document conversion**: Improve figure extraction with Docling and MinerU and segmented PDF conversion, including document-component output directory handling.
- **Hidden Excel rows**: Filtered and manually hidden rows are indexed by default when no choice has been saved. Existing opt-out choices are preserved, and changing the setting rebuilds affected indexes.

## 0.1.4

- **按名称搜索**：在搜索模式中选择「按名称」，可以查找已添加目录中的文件名和文件夹名，包括未索引正文的文件、压缩包和空文件夹。结果支持分页，以及文档和图片预览。
- **快速与快捷搜索**：同时匹配名称和已索引正文，按原文件去重并优先显示正文命中。桌面快捷搜索也支持名称匹配和预览。
- **索引分批写入**：文件夹扫描每批最多写入 32 个文件，已提交的结果可立即搜索，待更新文件继续沿用已有索引。
- **长文档索引**：默认准备后正文上限提高到 128 MiB。行和句子按字节预算处理，准备空间不足时在共享预算内增加预留并重试一次。
- **照片兼容性**：根据文件内容识别图片格式，支持扩展名与真实格式不同的照片；超过 8000 万像素时可先通过系统图像工具缩小，再进行识别。

### English

- **Search by name**: Choose **By name** to find files and folders within added directories, including unindexed files, archives and empty folders. Results support pagination and document or image previews.
- **Quick search and the desktop shortcut**: Match names and indexed content, deduplicate original files and show content matches first. The desktop search shortcut also previews name matches.
- **Batched indexing**: Folder scans save up to 32 files per batch. Committed results become searchable immediately, and files awaiting updates retain their existing index entries.
- **Long documents**: The default prepared-text limit increases to 128 MiB. Line and sentence offsets use a byte budget, and preparation can retry once with a larger allocation within the shared budget.
- **Photo compatibility**: Detect image formats from their contents, including photos with mismatched extensions. Photos above 80 megapixels can be resized by a system image converter before recognition.

## 0.1.3

- **Excel 筛选数据索引**：在「设置 → 文件设置 → 索引文件类型」中开启「筛选数据是否索引」，即可检索 `.xlsx`、`.xlsm`、`.xls` 和 `.xlsb` 中被筛选或手动隐藏的行。默认关闭，隐藏列和隐藏工作表仍会跳过。
- **自动更新已有索引**：切换选项并保存后，已有 Excel 会重新处理。重建期间先撤下旧结果，避免搜索或问答继续引用不符合新设置的行。
- **Excel 问答引用**：问答的精确查找可以读取已索引的 Excel，并引用包含所用数值的表格行。

### English

- **Excel filtered rows**: Turn on **Index filtered Excel rows** under **Settings → File settings → File types to index** to search filtered and manually hidden rows in `.xlsx`, `.xlsm`, `.xls`, and `.xlsb` files. The option defaults to off. Hidden columns and worksheets are still skipped.
- **Automatic reindexing**: Saving a change reprocesses existing Excel files. Previous results are withdrawn during reindexing so search and Q&A use the new setting.
- **Excel citations in Q&A**: Exact lookups can find indexed Excel content and cite the table rows that contain the relevant values.

## 0.1.2

- **文件移除与恢复**：桌面、网页和 CLI 可从知识库移除单个文件并保留原文件；可在文件设置中恢复，或用 `super-sag add` 恢复原路径。
- **CHM 文档**：内置解析 CHM 帮助文件，保留目录层级与文本内容，无需下载转换组件。
- **照片解析与问答**：可使用支持图片的模型解析照片；桌面和网页问答支持粘贴、拖入或选择照片，每轮最多四张。移除未发送的照片会清理草稿副本，网页上传时检查图片尺寸。
- **PDF OCR**：Windows 可在适用条件下使用系统 OCR 处理少量扫描页；混合 PDF 可仅增强需要识别的页面。
- **搜索与索引**：支持快速本地检索、部分索引目录搜索、更多文本和代码扩展名，以及更快的固定文本和正则匹配。
- **MCP 与代码检索**：增加本地 stdio 服务、文本匹配工具和目录分页；代码按符号切分并支持标识符子词检索。
- **升级兼容**：索引升级后旧版不能直接读取；如需回退，请恢复升级前的数据备份。

### English

- **Remove and restore files**: Desktop, web and CLI can remove individual files from the knowledge base while keeping originals; restore them in file settings or with `super-sag add` on the original path.
- **CHM documents**: Built-in parsing indexes CHM help files with their hierarchy and text, without downloading a conversion component.
- **Photo parsing and questions**: Use a vision-capable model to parse photos; desktop and web questions support pasted, dropped or selected photos, up to four per turn. Discarded drafts are cleaned up and web uploads check image dimensions.
- **PDF OCR**: Windows can use system OCR for a limited number of scanned pages when applicable; mixed PDFs can enhance only pages that need recognition.
- **Search and indexing**: Adds fast local search, search over partially indexed folders, more text and code extensions, and faster fixed-string and regular-expression matching.
- **MCP and code search**: Adds a local stdio server, text matching and folder pagination; code is indexed with symbol boundaries and identifier subtokens.
- **Upgrade compatibility**: Older versions cannot directly read the upgraded index; restore a pre-upgrade data backup before rolling back.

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
