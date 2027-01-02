# 更新日志 / Changelog

## 0.1.14

- **应用委托** REST 和 MCP 返回完整的授权命中片段。取消单次 1,024 字符、每份委托 60 次操作和 8,192 字符、每应用每分钟 32,768 字符的限制。每应用每分钟请求上限默认不限，管理员可单独设置。委托有效期默认 10 分钟，可设为 1 至 720 分钟。
- **部门并发** 系统管理员可查看当前并发、历史峰值和拒绝原因，按部门设置同时处理的请求数。保存后立即生效，填 0 恢复默认值。网页事件流持续计入并发，达到上限后自动延迟重连。
- **连接与审计** 默认最多同时建立 1,024 条连接，保留显式配置。默认最多同时处理 1,020 个受控请求，其中单部门最多 1,018 个。缩小审计索引，保留记录和编号。
- **升级** 首次升级需停服，用旧程序备份并验包，随后用新程序执行 `./app.sh migrate` 升至控制库版本 9。早期版本 9 测试库也需执行迁移。

### English

- **Delegation** REST and MCP return the complete authorized search excerpt. We removed the 1,024-character read limit, the 60-operation and 8,192-character limits per grant, and the 32,768-character limit per application per minute. Administrators can set a request limit per application per minute. The default is unlimited. Grant lifetimes default to 10 minutes and can range from 1 to 720 minutes.
- **Department concurrency** System administrators can monitor current requests, peaks and rejections, and set a limit per department. Changes take effect immediately. Enter 0 to restore the default. Open event streams count until they close and retry with a delay after a rejection.
- **Connections and audit** The default is 1,024 simultaneous connections. Existing explicit settings still apply. By default the service admits up to 1,020 concurrent controlled requests, including up to 1,018 per department. Smaller audit indexes retain the records and their IDs.
- **Upgrade** Stop the service and create and verify a backup with the old program. Run `./app.sh migrate` with the new program to reach control schema 9. Early schema 9 test installations also require migration.

## 0.1.13

- **统一身份配置** 管理员可在网页发现身份服务地址、测试连接和登录。确认后立即生效，可停用或恢复上一版。更换签发者、客户端编号或信任端点后，员工需要重新绑定。
- **应用接入** 部门管理员可核对员工编号与成员的映射，检查 REST 和 MCP 权限。员工可从业务链接预览申请，自行决定是否授权。首次保存映射会撤销本部门该应用已有的申请和委托，请先完成业务后端适配。
- **帮助中心** 在企业管理中离线搜索八个中英文主题，查看不同角色的操作步骤、配置示例和问题排查方法。
- **升级** 停服并用旧程序备份、验包，再用新程序执行 `./app.sh migrate` 升至控制库版本 8。网页管理的身份设置可在运行中更新。

### English

- **Single sign-on** Administrators can discover endpoints and test connectivity and sign-in in the browser. Apply, disable or restore settings without a restart. Employees must link again after changes to the issuer, client ID or trusted endpoints.
- **Application access** Map employee IDs to department members and check REST and MCP permissions. Employees can follow a link to review and approve a request. Update the application backend before saving the first mapping, which revokes existing requests and grants for that app in the department.
- **Help center** Search eight bilingual topics offline in Enterprise management for role-specific instructions, configuration examples and troubleshooting.
- **Upgrade** Stop the service and create and verify a backup with the previous program. Run `./app.sh migrate` with the new version to reach control schema 8.

## 0.1.12

- **统一登录** 员工可绑定已有账号并使用企业 OIDC 登录。本地口令仍可用。
- **应用委托** 经员工确认后，登记的应用可通过 REST 或 MCP 检索获准的资料。跨部门资料还需要来源部门单独许可。撤销后停止交付新的依据。
- **权限管理** 只读目录隐藏上传和新建入口。修复 API Key 无法选择满 1,000 个目录的问题，限制超出浏览器范围的到期时间。
- **升级** 停服并使用原版本备份、验包后，用新程序执行 `./app.sh migrate` 升至控制库版本 7。现有网页共享不会自动授权给应用。

### English

- **Sign-in** Employees can link their existing accounts to enterprise OIDC. Local passwords remain available.
- **Delegation** Registered applications can use REST or MCP with employee consent. Cross-department access also requires an explicit grant from the source department. Revocation stops further evidence delivery.
- **Permissions** Read-only folders hide upload and creation actions. API keys now accept the full 1,000-folder scope and reject expiration dates outside the browser range.
- **Upgrade** Stop the service, create and verify a backup with the old program, then run `./app.sh migrate` with the new version to reach control schema 7. Web sharing grants no automatic application access.

## 0.1.11

- **单文件问答** 从文件进入对话，提问框显示文件名。可直接移除文件限制，或切换目录并清除旧引用。
- **企业权限** 单文件对话沿用目录授权。管理员配置评分字段，普通成员继续使用获准的模型。
- **决策模型** 自定义 Jev 接口可预览评分字段，重新测试通过后保存。切换接口或模型时清除失效映射。
- **表格统计** 区分多表、分组过多和参数冲突，提示助手缩小统计范围并复核文件版本。

### English

- **Single-file chat** See the selected file in the composer. Remove the restriction or switch to a folder to clear the previous reference.
- **Tenant access** File-scoped chat follows directory permissions. Administrators manage score mappings for permitted models.
- **Decision models** Preview custom Jev score fields and retest before saving. Changing the endpoint or model clears stale mappings.
- **Tables** Distinguish multiple tables, excessive group counts and conflicting arguments. Check the source revision before returning guidance.

## 0.1.10

- **会话管理** 按日期浏览会话，搜索历史内容，批量删除选中的会话。打开历史会话时恢复上次的查询范围，已失效的目录需要重新选择。
- **文件检索** 快速搜索根据本地匹配特征调整排序，深入检索在候选片段中进一步筛选。可从回答的引用打开原文核对。
- **表格问答** 更新工具选择说明，保留按标识去重、统计口径分列、引用原表和冲突值单列的规则。遇到多张相似表格时仍需确认来源与统计单位。
- **共享资料** 在租户和目录授权范围内检索。共享撤销后收起已打开的引用，并从接收方的会话列表移除相关记录。

### English

- **History** Browse by date, search conversations and delete selected items together. Reopening a conversation restores the previous scope. Select a new scope if a folder is unavailable.
- **Search** Quick search uses local match features to rank results. Deep search filters candidate passages. Open citations to verify the source.
- **Spreadsheets** Updated tool selection guidance retains distinct counts, alternative definitions, source references and separate reporting of conflicting values. Check the source and unit when several tables look alike.
- **Shared materials** Search within tenant and folder permissions. Revoking a share closes open citations and removes the affected history from the recipient’s view.

## 0.1.9

- **表格统计** 支持按条件筛选、分组和去重，核对合计、平均值、极值和并列记录。区分非空行、不同编号和缺失编号。对转换后丢失标签的数字汇总行增加交叉核对，减少重复计入。
- **问答与引用** 分开呈现不同口径和冲突来源，提醒助手避免将同一指标的冲突值相加。改进表格引用的显示、追问依据和版本校验。
- **范围限制** 统计以当前可读的转换正文为准。多层表头、缺少单位或无法区分明细和汇总时，仍需核对原表。

### English

- **Spreadsheet statistics** Filter, group and deduplicate rows. Check totals, averages, extremes and ties. Distinguish filled rows, distinct identifiers and missing values. Cross-check numeric totals that lost their labels during conversion.
- **Answers and citations** Separate conflicting reports and different definitions. Instruct the assistant to avoid adding conflicting figures for one measure. Improve table citations, follow-up evidence and revision checks.
- **Scope** Statistics use the readable indexed conversion. Check the original for ambiguous headers, units and totals.

## 0.1.8

- **阅读外观** 在 Markdown 预览中调整主题、字号和宽度。按账户和目录权限继续访问企业资料。
- **文档预览** 改进 MinerU 转换稿中 HTML 表格的显示，保留代码块，并隐藏作为图片说明的自动生成哈希名。

### English

- **Reading** Change the theme, text size and width of Markdown previews. Existing tenant and folder grants still apply.
- **Previews** Render HTML tables from MinerU, preserve code blocks and hide automatically generated hash captions.

## 0.1.7

- **文件浏览** 在网格和列表间切换，按名称查找文件，在预览窗口阅读文档。长篇 Markdown 可以分段加载和定位。
- **按权限下载** 修复预览窗口错误调用桌面操作的问题。允许下载的成员可直接取得原件，撤权后文档关闭。
- **目录和引用** 在网页改名后仍可按索引查找原件。可重新打开问答记录，对照不同文件的引用核查统计结果。

### English

- **Browsing** Switch between grid and list views, filter by name and read files in a preview. Long Markdown documents load progressively.
- **Downloads** Authorized readers can download originals from the preview. Revoking access closes the document.
- **Folders and citations** Indexed files remain searchable after a folder rename. Reopen a conversation to check totals against citations from different files.

## 0.1.6

- **组织与交接** 在侧栏打开「企业管理」，办理成员调岗、离职交接和紧急接管。可查看目录权限来自哪里，并单独限制原件下载。
- **跨部门只读共享** 目录管理人申请共享，部门所有者确认范围、接收方和模型使用条件。撤回后接收方无法再打开相关共享资料和历史。
- **表格引用** 汇总时提示模型逐条引用参与统计的记录，避免将转换文本的位置当成原表行号。
- **升级** 从 0.1.5 升级前先停服，用旧程序备份并验包。切换程序后执行 `./app.sh migrate` 迁移至控制库版本 6，再启动服务。保留升级前的备份和配套程序。

### English

- **Organizations and handover** Open Enterprise management in the sidebar to transfer responsibilities, handle departures and recover from urgent suspensions. Inspect folder grants and restrict original downloads separately.
- **Read-only sharing** Folder managers can request cross-department sharing. Department owners review the scope, recipients and model use. Withdrawing a share removes recipient access to its content and related history.
- **Spreadsheet citations** The model receives guidance to cite the records used in a total and avoid reporting intermediate text positions as worksheet rows.
- **Upgrading** Stop 0.1.5, back up and verify the archive with the old program. Switch to the new program, run `./app.sh migrate` to upgrade the control database to version 6 and start the service. Keep the backup and its matching program.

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
