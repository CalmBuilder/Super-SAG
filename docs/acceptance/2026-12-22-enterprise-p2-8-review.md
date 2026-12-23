# P2-8 权限改造审核与实施记录

[中文基线](../zh-CN/企业版P2-8实施基线.md) · [English baseline](../en/enterprise-p2-8-baseline.md) · [演进计划](../zh-CN/企业版演进实施计划.md#p2-8-有效权限解释与变更预览)

2026-12-22。企业开发分支 `feature/enterprise-tenants`，起点为 `6d91fc9799859f6c76a3088cde5438dfc7a76e6f` 上已有的工作区。开始前比对 1,460 个文件，与上次个人版一致性整改后的快照相符。复核 P2-7 基线、4 个步骤和一致性整改的 6 份清单，280 份材料的摘要均相符。摘要校验用于确认材料身份，不能替代重跑。

## 四个角度的审核

| 角度 | 结论与依据 |
| --- | --- |
| 产品和计划 | P2-1 本机专项、P2-7 第 1 至 3 步及第 4 步的权限专项已有记录。第 4 步问答仍为 6/7。两版核对结束后，按负责人继续权限主线的要求推进 P2-8，保留发布暂停。 |
| 权限和数据 | P2-7 已保护所有权交接、移除、敏感目录改权和账号启停。普通成员升降和普通目录授权原先可省略版本，属于 P2-8 明列的工作。角色和目录授权分别判定。 |
| 架构和代码 | 核对 WeKnora 的 UpdateRole、TenantMembers.vue、CheckTenantKBPermission 与权限提示。角色管理引用其流程思想，版本校验复用本库事务。计划中两种语言各 184 处源码引用一致。比对个人版 `6366f55f824da2800b996e45b1e98ea7fa764c06` 的索引、表格文本、检索核心和工具定义。此前企业专用问答指令已移除。本步产品代码只涉及 control.rs、TenantMembers.svelte 和 enterprise-connection.ts。 |
| 测试与发布 | [上次真实问答记录](2026-12-22-enterprise-p2-7-review.md#9-个人版一致性整改2026-12-22)中两版均取到了含隐藏行的 26 条记录，逐行引用均不完整。沿用原判定，不按 7/7 记账。本步没有调用真实模型、重复 Windows 压测或改动运行版。F1.1 正式矩阵、P2-1 运维误报待核，发布继续暂停。 |

## 第 1 步 成员角色（本机通过）

1. **复现。** 两个独立登录会话同时打开同一部门。甲将普通成员设为管理员再降回普通成员，乙仍看到最初的角色。改动前的本机开发构建 `0f71e025691e2f5affea1b5179a378c100c2624dbb415b29b9a41de7658b6ce5` 接受乙的旧请求，返回 200，成员重获管理员身份。
2. **修订。** 成员列表保持数组结构。在同一事务读取成员及部门权限版本。修改角色时回传页面上的版本，沿用写事务内的身份和版本复核。转让与移除仍读取交接清单。部门权限的其他变化也可能引起冲突，需要用户核对。旧脚本省略版本会收到 400，须同步更新。
3. **实测。** 新开发构建 `b42554ebddc9991ea7d64697e895cf5f5072bd8c2f66333aaec2cf0a162e7fcf` 同一场景返回 409，保留普通成员。Chromium 156 的双会话测试中，旧窗口收到预期提示，刷新后由用户重新操作成功，成功审计只记录两次升权、两次降权。身份越权、缺失与错误类型、旧版本、审计失败回滚、交接与离职通过。
4. **范围。** 工作台单独执行企业角色与切换租户的检查，验证只读、可写和未授目录权限的管理员。组织、后台任务、接口契约均在隔离实例通过。企业模块 Rust 测试 24 项通过，类型检查 0 错误和警告，前端传输 10 项、Vitest 1,156 项通过。文档站构建通过，中英文页面各检查 72 个内部链接、截图内容和站内搜索。复用已有按钮、提示和插图。未重跑全套个人版工作台视觉对照。

本地验证材料保存在个人版仓库忽略的 `changelog/evidence/2026-12-22-enterprise-p2-8/step1/`。隔离测试使用合成账号和资料，未接入在用的企业数据目录。

## 第 2 步 普通目录授权（2026-12-23 本机通过）

开始前 1,463 个文件与第 1 步快照一致，35 份验收材料摘要相符。按修订 1 的第 2 步实施。产品变更限于授权版本检查。未提前实现第 3 步。

| 审核角度 | 核对结果 |
| --- | --- |
| 计划和范围 | 沿用原页面和部门权限版本。网页原有保存前检查不变。本步补足服务器对普通授权的检查，同步测试调用方。 |
| 权限和数据 | 两名目录管理人读取相同授权。甲撤权后，旧程序拒绝过期版本，但乙省略版本时请求返回 200，被撤权成员又能列出文件。修改后，过期返回 409，省略返回 400，被撤权成员读取返回 404。直接只读、全员编辑和继承子目录均核对。拒绝前后业务记录和成功审计数不变。 |
| 代码边界 | 在 Library::permissions 写事务内确认管理权后核对版本，保留冻结成员和最后管理人的约束。移除 check_version 的可选开关，成员角色、账号启停和紧急接管原先均传 true，行为保持不变。未改变目录权限计算、检索、建索引、问答、Docling 或并发调度。 |
| 验收证据 | Chromium 两名不同管理人真实登录。暂缓乙已通过页面复核的保存请求，甲在网页撤权后放行乙的请求。乙收到 409，保存按钮禁用，未自动重试，重新打开不再有该读者。交接、角色变更、撤权和回滚回归通过。 |

- `tests/enterprise-organizations-e2e.py --handover --browser` 配合隔离程序运行。企业模块 Rust 测试 24 项通过。命令行、文件夹索引、转换、后台任务、审计导出及相关浏览器脚本均经本机验证。图表脚本首次等待会话标题超时，单独观察后原脚本复测通过，首次超时原因尚未确定。保留两次结果。
- 压测脚本仅验证 10 个空目录的授权准备。不重跑负载测试或真实模型。Excel 引用仍为此前 6/7 中的失败项，发布继续暂停。中英文文档站构建、页面及搜索通过，每种语言检查 72 个站内链接。
- 本轮开发程序摘要 `fee67de74ed408143d6601f036f2d95c31d559b85fcef7403e9741738520a58f`。结果保存在个人版仓库忽略的 `changelog/evidence/2026-12-23-enterprise-p2-8/step2/`。

## 第 3 步 查看权限来源（2026-12-23 本机专项通过）

第 2 步的 1,463 个文件与 38 份材料均已核对。个人版基准保持 `6366f55f824da2800b996e45b1e98ea7fa764c06`，WeKnora 保持 `91da837714736d80502eaf963d036bc5e89939a4`。

- **参照与适配。** 核对 WeKnora 的 OrganizationSettingsModal.vue 中的 my_permission 与权限计算提示，以及 kbshare.go 的 CheckTenantKBPermission。复用展示生效权限和解释来源的思路，部门内继续按本库 Tree::level 判定。最近独立目录的查找提取为 Tree::permission_source，取较高权限的规则不变。未引入组织共享规则。
- **页面与范围。** 在企业管理的目录授权页行内展开。本人查看可见目录，管理人可另选本部门有效成员。只读接口 `GET /enterprise/folder/access` 要求 `folder_id`，不传 `member_id` 时查看本人。查别人时先检查对指定目录的管理权，再校验目标身份。一个读事务内取得权限级别、来源目录名、继承状态、直接与全员授权以及版本。管理人从原授权接口读取可选人员，版本不符时提示重新核对。
- **实际操作。** 对比三个部门，同一员工在财务部有编辑权、在技术部同名目录只有只读权。验证直接权限较高、全员权限较高、独立目录切断继承、跨部门身份、无权父目录、部门管理员无额外目录管理权。允许编辑时上传成功，只读账号可列出该文件，上传被拒。撤权后不能列出目录，已展开的说明在会话刷新后消失。查看说明未改变角色、授权、目录或部门版本。
- **验证。** `tests/enterprise-organizations-e2e.py --access --browser` 在 Chromium 156 通过，含中英文与 390 像素宽度。组织与交接浏览器回归、企业接口契约和包含组织关系的 API 与 MCP 隔离测试通过。企业模块 Rust 测试首次编译进程退出（143），未得出测试结果。隔离重跑后 24 项通过。前端类型检查 0 错误和警告，传输测试 10 项、Vitest 1,156 项通过。中英文文档站构建通过，每种语言核对 73 个站内链接、权限来源搜索与截图。界面词条同步六种语言，浏览器验证限中文和英文。
- **边界。** 本步没有改动检索、索引、问答、Docling 安装或并发调度。使用隔离数据，没有调用真实模型或重跑双机压测。此前的 Excel 引用失败继续保留，独立运行版维持 0.1.5，发布仍暂停。
- **记录。** 本轮开发构建摘要 `698d4788f82af2499b8bcd59029ea6d94a9d5b88a347a8c2f508e3b486db16cb`。本机材料在个人版仓库忽略的 `changelog/evidence/2026-12-23-enterprise-p2-8/step3/`。

## 第 4 步 联合复核（2026-12-23 本机权限验收通过）

起点与第 3 步的 1,469 个文件一致，前 3 步共 104 份验收材料摘要相符。使用临时数据目录、合成账号和文件，在 Chromium 156 中通过中文所有者和英文员工页面完成同一轮操作。可用 `python3 tests/enterprise-organizations-e2e.py --binary "$SAG_TEST_BINARY" --joint` 复验。

| 操作 | 结果 |
| --- | --- |
| 未获目录授权的员工升为部门管理员 | 可以进入成员管理，仍然看不到部门资料 |
| 目录授予员工编辑权、全员只读权 | 员工页面显示编辑，能通过文件页面上传 `joint.txt` |
| 降回普通成员并退出重登 | 成员管理入口恢复为本人清单，直接编辑权仍然有效 |
| 移除个人授权 | 页面显示全员只读，上传入口消失。按现行规则仍能下载原件，文件与上传内容逐字节一致 |
| 打开原件后撤销全员授权 | 文件视图关闭。当前会话、重新登录财务部以及登录技术部时，权限说明、文件清单、预览和下载请求均返回 404 |
| 核对控制库和磁盘 | 权限版本递增 5 次，审计按顺序记录 2 次角色和 3 次目录授权操作，操作人及目标一致。最后仅保留原目录管理人。财务部原件内容不变，技术部同名目录权限未变且无该原件 |

**发现与修订。** 首次运行时英文页面显示“没有可管理的文件夹”。列表已覆盖所有可访问目录，改为“当前部门暂无可访问的目录。”并补齐六种语言。同步组织与平台页面的旧断言以及中英文帮助。保留首次失败结果，修订后联合流程通过。

**回归与证据。** 本机开发构建 SHA-256 为 `060b990303cc3015de5e6c2d26678995e52b2bac1f7d87100e453899783557f7`。平台、组织、权限来源和交接浏览器回归通过，包括旧版本拒绝、同名目录跨部门隔离与双管理人撤权。类型检查 0 错误和警告，前端传输 10 项和 Vitest 1,156 项通过。文档站中英文构建、空列表说明、原截图、站内搜索及每种语言 73 个链接通过。上步截图中的目录列表有内容，画面保持不变。本地记录在 `changelog/evidence/2026-12-23-enterprise-p2-8/step4/`。

**独立判定。** 索引器、表格文本、工具定义和检索核心与个人版 `6366f55f824da2800b996e45b1e98ea7fa764c06` 对照一致。上述权限验收不涉及新的真实模型调用。P2-7 问答最近一次为 6/7，含隐藏行的 Excel 引用不足仍保留失败。没有重跑双机压测，发布仍暂停。独立运行版维持 0.1.5。

## 剩余顺序

P2-8 权限主线的 4 步本机验证已完成。下一步先对照 WeKnora 和现有网页、CLI、API、MCP 入口，评估 P2-9 阅读与下载分离，保留旧部署默认行为。随后按计划推进 P2-10 指定目录共享。共享安装、分租户数据边界和并发调度保持原样。

## English summary

The alignment review is complete. The Excel citation case remains open at 6/7, and release remains on hold. A stale role edit used to restore a revoked administrator. The new build rejected it with 409 and preserved membership. Two independent browser sessions verified the warning and explicit confirmation after refresh. On 2026-12-23 ordinary grants passed the two-manager test, including a revocation after the browser preflight. The figure test timed out once opening history and passed unchanged on retry. Effective access explanations passed targeted local checks for self and managed folders across three departments, including actual upload and revocation. P2-8 passed local joint verification in Chromium with a Chinese owner and an English employee. The first run exposed an untranslated empty state, corrected in all six locales. Five audited role and grant changes matched actual file access before and after sign-out. P2-9 assessment is next. The separate answer and release checks remain open.
