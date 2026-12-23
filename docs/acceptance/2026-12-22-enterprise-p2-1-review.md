# P2-1 冻结审核与实施记录

[中文基线](../zh-CN/企业版P2-1实施基线.md) · [English baseline](../en/enterprise-p2-1-baseline.md) · [完整源码索引](../zh-CN/企业版演进实施计划.md#1231-p2-源码索引)

2026-12-22。复核企业分支 `6d91fc9799859f6c76a3088cde5438dfc7a76e6f` 及其工作区的中英文 P2 规划修订。发行版 0.1.5 的产品提交为 `3d463e2c7f127130fc9d8b56b5480c81d95ff5bf`。先冻结 P2-1 修订 1 保护现有行为，界面评估后更新至修订 2。第 1 至 3 步已完成，第 4 步的本机专项验证已结束。完整并发验收和一次运维误报仍待核实，最新结果见文末。公司组织功能尚未上线。沿用[既有 F1.1 验收范围](2026-12-21-enterprise-014-scope.md)，不追加 Windows 压测。

## 实施前审核结论

| 视角 | 发现及处理 | 仍需验证 |
| --- | --- | --- |
| 产品与交互 | 组织邀请码和员工邀请的对象容易混淆。保留原成员管理，在组织入口预览公司、当前部门、审批与拟授角色 | 员工不能代部门入组。加入组织后没有新增员工或资料 |
| 架构与兼容 | 已有租户、成员、目录树可复用。只新增 WeKnora 的公司、部门入组关系和申请三表。组织层没有资料库 | 旧租户 ID、待确认邀请、原件、索引和独立目录保留 |
| 权限与隔离 | 部门角色、组织角色和目录级别各有作用域。禁止把 `editor` 映射成目录编辑，或把 `tenant_all` 扩成公司全员 | 兼岗、换部门、暂停、重邀、跨部门同名目录、历史与下载 |
| 并发与审计 | 上游创建失败有补偿删除，入组和申请终态分步落库。本库已有立即事务。将组织写入、角色复验、版本与审计一起提交 | 双人审批、审批与降权竞争、重复入组、过期码、事务故障回滚 |
| 运维与恢复 | `control/schema.rs` 当前版本 2，`scripts/enterprise_backup.py:251` 只接纳 1、2，`scripts/enterprise_review.py:174` 按版本 2 映射审计动作。单改建表会遗漏备份和授权复核 | 控制库版本 3 与迁移、备份、恢复同批交付。验证退出后恢复旧备份不会复活关系或邀请码 |
| 验收与范围 | P2-1 只管部门关系。现有成员、目录界面的旧表单并发保护尚属 P2-8。共享条件未满足，不能提前跨部门召回 | 真实网页、模型和来源回读等在有候选功能后执行 |

## WeKnora 核对

主工作树 `pros/WeKnora`，版本 0.9.1，提交 [91da837714736d80502eaf963d036bc5e89939a4](https://github.com/Tencent/WeKnora/tree/91da837714736d80502eaf963d036bc5e89939a4)，只读核对。中英文演进计划第 12.3.1 节的文件与行号引用一致，161 次引用对应 153 个不同位置，逐个检查文件与行号存在。下表为业务逻辑核对，未运行上游服务或复制其代码。

| 对照 | 阅读位置，相对 WeKnora 根目录 | 采用与取舍 |
| --- | --- | --- |
| 公司、角色及申请 | `internal/types/organization.go:61`、`:115`、`:154`，`internal/router/routes_agent.go:107–170` | 复用对象、角色和状态。员工仍使用本库的三种部门角色。首期不启用搜索入组、角色升级申请、直接加人和组织删除 |
| 牵头与退出 | `internal/application/service/organization.go:79–146`、`:396–465` | 固定 `owner_tenant_id`，创建部门为组织管理员，保护牵头部门。普通部门可自行退出。创建与首条关系在本库同事务，避免中间状态 |
| 邀请和审批 | `internal/handler/organization.go:666–706`、`:1002–1031`，`internal/application/service/organization.go:544–566`、`:640–755`，`frontend/src/views/organization/OrganizationList.vue:379–413` | 直接加入为 viewer，要求审批则只申请。审批先验组织和待审状态，角色按审核指定、申请、viewer 取值。双重管理权从路由和处理器收回到本库事务内复核 |
| 邀请码与并发 | `internal/types/organization.go:86`，`internal/application/service/organization.go:19–25`、`:486`、`:620`，`internal/application/repository/organization.go:134` | 沿用默认关闭审批、7 天、16 位十六进制码。正文预览、摘要存储、操作 ID、组织版本和恢复撤销是本库适配。首期不加入人数上限配置 |
| 员工邀请 | `internal/application/service/tenant_invitation.go:143–179`、`:210–250`，`frontend/src/components/MyInvitationsDialog.vue:159` | 采用本人确认。保留本库登录名、原成员 ID、重复邀请返回原 ID、移除重邀用新 ID。上游单独邀请表、默认空间、邮件和过期机制不移植 |
| 共享与原件 | `internal/application/service/kbshare.go:79–136`、`:481–514`，`internal/router/routes_knowledge.go:150–151`，`internal/handler/knowledge.go:2125`、`:2168` | 参考来源归属和权限取低。预览、下载分开判权仍可能交付原件。P2-9 需验证实际字节，P2-10 再做按目录共享与撤销。当前保持本部门授权 |

**落地位置。** 相对 `core/src/enterprise/`，`control.sql:10–91` 定义成员、身份、目录授权及复合外键，`control.rs:312` 保护所有者和管理人，`:971` 复核范围与 ACL，`:1063–1124` 处理邀请及移除，`library.rs:545–601` 查最近独立目录，`:1187` 约束改权。复用 `core/src/http_api/enterprise.rs:801–844` 的会话边界和 `src/components/TenantMembers.svelte` 的员工流程。配置管理仍受 `library.rs:824` 限制，不能用组织角色绕过。

## 后续项

- P2-7 复用调岗和离职时的旧身份失效，单所有者交接与紧急恢复按本库治理补齐。P2-8 再处理既有表单与权限解释。P2-9 验证受限预览。P2-10 等上述保护及跨部门模型使用、撤权和恢复演练达标。
- P2-6 个人空间先确认客户需求，复用独立租户，保留默认先建账号再入部门。本部门独管工作目录先解决配置权限和交接。P2-3 仅在有统一身份需求时接入。P2-2 外部连接器、P2-4 反馈和 P2-5 调度各自按需求或实测触发。WeKnora 存储配额逻辑不能替代本库在途任务或并发测试。

## 第 1 步兼容性验证

- [部门权限回归](../../core/src/enterprise/tests/department_access.rs)加入现有测试模块。一个用例通过线程屏障让确认和移除争用同一邀请，按实际提交顺序核对失败类型、刷新和重邀。另一个用例以同一员工、两部门、同名目录验证管理员身份不穿透独立目录、部门全员与个人权限取高、拒绝外部门成员 ID、移除重邀后只剩全员读取。一次竞争只观察到一种执行顺序。
- 先执行 `enterprise::tests::`，7 项通过。扩大至 `enterprise::` 共 16 项通过、0 失败，包含前述 7 项及新增 2 项，另外 919 项未选择。首次带完整调试符号的编译因磁盘占用主动停止，隔离重建后通过。已有编译警告保留。复现用以下命令。

```sh
CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3 \
  cargo test --offline --locked --manifest-path core/Cargo.toml --lib enterprise::
```

- `npm --prefix docs-site run build` 通过。中英文安装和部署页仍链接正式版 0.1.5，各语言验证 56 个站内链接和 19 个搜索词。无用户界面变化，无需更换截图。
- 第 1 步只验证已有实现。版本 3 的验证见下方第 2 步。

## 第 2 步控制库、备份与恢复

2026-12-22，开发工作树基于 `6d91fc9`，使用 Linux 隔离目录、合成资料、回环地址和测试文档组件。仅从已有部署读取 CLI，未使用运行实例的数据。测试部署配套的是本轮启动及维护脚本。下载的 0.1.3 分卷及 CLI 已与 P0-0 记录核对。

| 程序 | SHA-256 |
| --- | --- |
| 0.1.3，版本 1 | `00083d04f1403f22aa8adabe770dd43dd6bf702503b2b439f4e709a4902c0acc` |
| 0.1.4，版本 2，缺目录改名表 | `93ef127829f0f7fa106b20a18bed1de78919c3c5fbc7a66d7f2498281789784a` |
| 0.1.5，版本 2 | `2f234a0af01f8ae617c50003dc74d5b697174cb00841303a376c686485a0bb0e` |
| 版本 3 普通开发构建 | `6f679d09a498161e599eb5cb75ac89dd59199cadda9e2ace113b181f604173b1` |
| 仅模拟迁移提交前退出的测试构建 | `da0a83fe1aa656aaff522b1c60ae36ef6b9ad6111c78b94a852ebe5c2ab29ae1` |

- `tests/enterprise-migration-e2e.py` 用 `--stable` 指向 0.1.3，`--previous` 指向 0.1.5。通过新建、接管、旧列缺失、旧审计表修复与序号保留、退出码 86 后重试、重复迁移、恢复证据核对。拒绝假版本、未知组织表、未完成改名和缺少待审唯一索引的版本 3。旧审计表是模拟样本。
- `tests/enterprise-rollback-e2e.py` 用 `--stable` 分别指向 0.1.4 和 0.1.5，加 `--fault`。两版均实测升级后无新增写入和新增、替换文件并冻结账号的回退。对比租户、成员及待确认邀请、目录与授权、任务表、审计和租户文件树摘要，核验空组织表、快搜及原件下载。旧程序拒绝启动新库，保留失败实例后用匹配的旧程序恢复升级前备份并核对变更。没有降版写库。
- `tests/enterprise-backup-failures.py` 含停服备份、离线核验、恢复复核、放行及重启。覆盖 9 类未完成操作、待审索引损坏和复核中断。使用 SQL 写入合成组织关系，核验牵头保护、已退出关系撤销、管理员降为只读、废码、待审转拒绝、版本只增加一次和审计。该次存储验证时尚未实现组织接口。
- 普通构建与故障构建分开。最终代码重新运行企业模块单元测试，16 项通过、0 失败，另有 919 项不在本次筛选范围。
- 中英文部署页区分已发布 0.1.5 和开发版版本 3。`npm --prefix docs-site run build` 通过，每种语言各核对 56 个站内链接、20 个搜索词和已发布版本的下载入口。
- 上述第 2 步仅覆盖存储与恢复，后续组织服务、网页与模型证据见文末。

## 现有设置界面评估

0.1.5，Chromium 156.0.8078.4，20 个合成账号。从用户管理顶部统计完整可见账号数。原布局在选租户前后结果一致。对照方案仅在浏览器内临时修改布局，保留原导航和底栏。窄屏为模拟视口。

| 视口 | 现有布局 | 只放大窗口 | 只收起开户表单 | 两项同时调整 |
| --- | --- | --- | --- | --- |
| 1366 × 768 | 3 | 4 | 6 | 7 |
| 1440 × 900 | 3 | 5 | 6 | 9 |
| 390 × 844 | 5 | 5 | 8 | 8 |

结果只说明首屏空间利用情况。未测管理任务耗时、独立页面导航或移动真机。负责人确认后按修订 2 改为独立管理页，保留现有设置弹窗供个人配置使用。

## 冻结身份

修订 1，UTF-8 文件 SHA-256。变更契约须保留历史摘要并登记新修订。

| 文件 | SHA-256 |
| --- | --- |
| 中文 | `f55fc26274a53c5966c02e50fa3e336b1305dc9379406e1af3652b54461761a9` |
| English | `069ed99eda3466d864e33c47ebcd2480ff66764a72cf8c78a7e5a5b39dd8f966` |

## Review summary

The frozen scope extends department admission only. WeKnora supplies the organization, tenant membership and request model. Super-SAG keeps existing employee invitations, department-scoped membership IDs and local folder inheritance. Organization roles grant no document access. The new transaction, version and recovery safeguards adapt that model to this control database. The frozen scope remains unchanged after storage verification.

The 16 selected enterprise unit tests passed, including two new compatibility cases. These compatibility tests alone do not certify organization services, migration or the full F1.1 matrix. The documentation build passed, with 56 internal links and 19 search queries checked for each language.


Step 2 passed isolated upgrade and recovery checks using published 0.1.3, 0.1.4 and 0.1.5 executables with the current maintenance scripts. Version 3 restore review used synthetic organization rows. The updated documentation build passed with 56 internal links and 20 search terms per language. Browser layout comparisons on 0.1.5 only measured fully visible account rows. Step 2 did not cover organization endpoints, browser workflows or real-model answers. See the later results below. No running deployment was upgraded.

## 修订 2 记录

2026-12-22，依据负责人确认和上方布局实测更新中英文方案。对修订 1 的变更限于管理页入口、操作与界面回归，保留历史摘要。存储和权限验证仍适用。第 3 步先复用管理面板，再实现组织服务与网页。第 4 步补测选租户前后、角色边界、范围变化、返回与草稿、开户、窄屏和个人设置。

- 中文 SHA-256 `62a88e569ae49ae6f9c2f8b1736dcc0a9585a396e7a18d3611ecbb472f3c9855`
- English SHA-256 `d06bd377b0550d3b9d2fb09c05d6730b838e1a0d470da7bd5c88778b4ec1e26d`

## 修订 2 开发版阶段结果（2026-12-22）

**第 3 步已完成，第 4 步部分验证。** 在企业分支 `6d91fc9799859f6c76a3088cde5438dfc7a76e6f` 的工作区构建隔离开发程序。内嵌本轮前端的程序 SHA-256 为 `c9f24647019483695f8c8db6e3b086155c898a533d9f0874e7e918556f0081ee`。本轮使用合成资料和测试账号。未升级独立运行版，未建立发布标签。

| 基线项目 | 实现和已核对的结果 |
| --- | --- |
| 操作入口 | `EnterpriseManagement.svelte` 复用用户、租户、网络、成员及目录授权组件。选知识库前保留系统管理，选定后打开企业管理页。开户表单按需展开。保留成员快捷入口、目录快捷授权、个人设置和原有短确认 |
| 组织服务 | `control/organizations.rs`、`http_api/enterprise/organizations.rs` 和 `TenantOrganizations.svelte` 接通创建、预览、直接加入、申请、审核、角色调整、移除和退出。按上表 WeKnora 契约复用部门、角色和申请语义，沿用本库部门身份和目录权限 |
| 接口验证 | `tests/enterprise-organizations-e2e.py` 使用真实服务和独立会话，验证重复创建不重显邀请码、只存摘要、7 天期限、换码与到期、错误组织、重复申请、牵头保护、申请人调岗、暂停后拒绝批准、退出重入换 ID。强制成功审计写入失败返回 503，组织三表、员工和目录授权快照不变 |
| 并发 | 两人修改审批开关、两人对同一申请分别批准和拒绝，各得到一次 200 和一次 409。后一项最终为拒绝，版本只增一次，无新关系，仅一条成功决定。审批与部门管理员降权同时提交时，两者都成功，按审计序号确认审批在先。降权后另取仍待审的申请，返回 403，状态、版本和关系不变。未声称同时提交时观测到两种先后顺序 |
| 浏览器 | `tests/enterprise-organizations-browser.cjs` 与现有平台、偏好、网络和 HTTPS 脚本覆盖 Chromium 156.0.8078.4，含部门角色、普通成员限制、旧版本冲突后刷新、目录授权保存、切换部门、通过返回按钮和浏览器后退保留草稿、语言设置回读。同一会话在另一标签页从技术部切到财务部时，原页关闭企业管理并中止旧请求。重新选定财务部后放行被延迟的真实响应，旧组织未重新出现。桌面 1366 × 768，窄屏模拟 390 × 844，未做手机真机验收。API 数据源使用模拟服务 |
| 构建和回归 | Vite 构建及 `npm run check` 通过，0 错误、0 警告。前端选测 67 项和 Rust 企业模块 16 项通过。补齐新增文案和原目录改名缺失的翻译。HTTPS 首次在 96 个客户端断开后立即访问遇到连接重置，验收脚本改为最多等待 3 秒并核对服务端占用归零。64 和 96 两档及其后续首页访问均通过。没有改生产连接限制或监听逻辑 |
| 文档站 | `npm --prefix docs-site run build` 通过。中英文各检查企业和 API 数据源页面共 69 个站内链接及 23 个搜索词，核对发布下载仍为 0.1.5。两种语言的页面截图均从本轮浏览器取得，页面实际引用的图片字节与源图一致 |

### 真实问答与剩余范围

行政部创建组织，财务部、技术部加入。兼岗员工在加入前后分别核对当前部门检索和跨部门原文拒绝。两个部门各有同名的《云峰交接记录.md》。加入后通过 HTTPS 浏览器在财务部发出 1 个问题，`deepseek-v4.1-flash-1214` 共完成 3 次模型请求。回答为 `YF-57129`，未出现技术部的 `JS-86427`。点击唯一引用，核对原文、修订号 1、索引和下载。重载后从历史重新打开，回答与引用一致。

- 合成原件 ID `e6319ef0-461c-4d12-a12c-417c78713f04`，SHA-256 `280b5012b68efb45c3deaaed73df38c37f056eb2b38b0400883081af6c2bf311`。
- 会话 `32fa6f0a-7bc6-4f63-bcdf-ee632af800b3`，问题请求 `8ea78eb7-7c61-4674-af6b-74e7daed2339`。本机留存脱敏结果及源码摘要，测试服务和数据目录不随产品发布。
- 开发版阶段未核验 API Key、MCP 和后台任务的资料范围及适用的在途撤权。候选包仍需按计划第 9、10 节完成组织变更前后的正式业务验收。本轮真实模型只测了加入后的一问，没有重跑 A2 或 F1.1 全量并发矩阵。

### Revision 2 results

Step 3 is complete on the isolated development build identified above. Step 4 is partially verified. The enterprise management page reuses existing panels and keeps the settings dialog for personal preferences. One of two conflicting reviews committed. A review committed before a concurrent demotion, and a subsequent attempt on a pending request was denied. An in-flight request from Engineering was cancelled when a second tab switched the session to Finance. Search and cross-department access checks passed before and after joining. One real-model question after admission returned the Finance identifier with one verified source and matching reopened history. The English and Chinese guides distinguish development behavior from release 0.1.5. The following candidate tests cover API keys, MCP, background jobs and revocation. The narrow screen was simulated. No full load matrix was rerun.

## 第 4 步候选包验收（2026-12-22）

**发布暂停。** 项目负责人要求先完成用户权限改造。以下快照只用于本机隔离验收，均未提交到产品分支。企业包号 0.1.6 为候选编号，内置 CLI 版本沿用其独立清单的 0.1.5，具体身份以构建 ID 和摘要为准。独立运行版未升级。

### 首轮候选与纠偏

- 在企业分支 `6d91fc9` 工作区核对上一阶段留存的 49 份文件摘要，复制 1,443 个源码文件。隔离快照 `25ce4338e89f8eb66e518c087b47301cb9900385`，源码树 `97bea91ad15d39144d1d0deb4824ddeb08656eb6`。部署清单 SHA-256 `adc257d108e8c8e4fe2b501ae4773daf399e1d590461b9df67da34b127509a16`，发行模式 CLI SHA-256 `b6045f79acdef77c6f1be450eecf61c6eb29b67e1f9d5bb90466fefb26f18763`。使用随包 Docling `2.140.0-documents.1`。
- Chromium 156.0.8078.4 访问回环 HTTPS，校验本轮服务证书公钥。行政部建组织，财务部和技术部在页面预览、确认加入。兼岗员工在各自部门检索同名工作簿，入组前后只能命中本部门文件。两次检查共 8 次越部门预览或下载均被拒绝。普通问答使用空范围和空引用，从页面提交。全部使用合成资料。
- 首轮 7 个 D4 用例中，含隐藏行 26、有权但资料不足、签发版 SX-798、加入后去重 3 项、无权拒绝的关键证据符合预期。另 2 题的数字、引用和历史通过了脚本检查，逐句复核判为失败。入组前去重题会话 `2503d2ab-28a2-444b-8483-d4ee570d1535` 把第 6 行的 WX-A11 写成与上一条重复，实际第 5 行为 WX-B22。仅可见行题将 12 条可见记录写成整份文件的总行数，原件含 26 条。两项均保留失败记录。经核对，前后问答读取的原件 ID、修订和摘要一致，两个部门的索引分别命中预定的 26 和 12 条。
- 诊断后修改 `core/src/enterprise/tools.rs` 提供给企业问答的说明。要求区分当前索引与工作簿全量，按字段值和出现次数描述重复，不将解释插入引用原文。未改目录判权、检索路径、模型、测试题或原件。提示无法保证所有后续答案均准确，复验仍逐题检查实际输出。

### 迁移、故障与撤权

1. 在空测试数据目录用 0.1.5 初始化、登录和建立已索引文件，停服，核对离线副本并以匹配旧版备份、验包。归档 SHA-256 `9611b47eec44a13e4df6d350b747d15027bcd7c06173707f1b0717f3213edcb2`。首轮候选将控制库从版本 2 迁到 3，第二次执行保持停服且结果不变。启动后核对原证书、登录、租户、检索、原件 ID、修订和下载字节。另用 `tests/enterprise-rollback-e2e.py` 核验升级后无新写入和有新写入两种回退。
2. `tests/enterprise-backup-e2e.py --bundle` 在首轮候选的完整组件上核对双部门、停服备份、隔离恢复和第二实例。两处中断后重试，只产生一条成功放行审计。旧会话、旧身份和旧 Key 均不能恢复读取。这里的放行是恢复后允许手动启动测试实例。
3. 首轮系统盘仅余 4,449,828,864 字节，未达到诊断要求的 10% 余量。首次运维测试报告磁盘告警。为避免空间耗尽，主动中止两次临时演练的启动，转到内存盘依次完成升级、恢复和运维诊断。没有调整阈值。内存盘不提供正式 SSD 性能结论。
4. 用首轮源码单独编译 `test-fault-injection` 诊断副本，程序 SHA-256 `7581bb77f1e8de67f83e6cc2157c5164bfa4d977ebf87dd2cb6a0ad32778f8c2`。运行 `SAG_TEST_DOWNLOAD_REVOCATION=1` 的接口契约测试。请求 `355a9a10-388c-4b17-b625-cc3df4c49f38` 在 196,608 字节中的首 65,536 字节后暂停，撤权确认后放行，新增 0 字节，13 ms 后检测到流终止。重试返回 404，其他授权目录和部门仍可下载。该证据只属于带暂停点的副本。

### 与计划和基线逐项对照

| 对照项 | 证据及判断 |
| --- | --- |
| WeKnora 来源 | 复核固定提交 `91da837714736d80502eaf963d036bc5e89939a4` 的组织、部门关系、申请、牵头保护和角色决定逻辑。保留原始快照索引，同时更新计划第 12.3.1 节 23 个已移动的本库位置。补充新路由、三表、事务与页面。中英文各 172 处引用，164 个不同位置，逐项比对一致 |
| P2-1 第 1、2 节 | 按部门加入公司，成员身份独立。组织角色未加入 `Tree::level` 目录判权。组织查询走 `read_scoped`，组织变更走 `write_scoped`，操作人和部门来自会话，版本、资格及审计同事务检查。组织未开通跨部门资料读取 |
| 修订 2 界面 | 同一工作区的独立管理页复用设置分组及控件，用户开户按需展开。个人设置和目录快捷操作保留。浏览器验证双标签页切换部门时旧请求取消，旧组织未回到新页面 |
| 并发和失权 | 首轮候选审批与降权同时提交，审批返回 409，降权成功。开发版观察到审批先成功，降权后重试被拒。另用诊断副本观察到审批 403。不同执行次序分开记录。并发设置变更 12 次，两部门检索 24 次仅见本部门，跨部门预览 24 次均为 404。没有以此推断生产容量 |
| 第 9、10 节 | 本轮核对候选程序、证书、真实模型与原文、历史、撤权、备份及多入口权限。F1.1 的独立负载机、两种部署路径的多档三轮同环境性能对照和各档在途撤权没有完成。沿用不追加 Windows 压测的范围，未沿用 0.1.4 的一次性发布例外 |

### 修订后候选与真实问答

本地隔离快照 `a845e3317283691b04babc20458a3536b5368a3d`，源码树 `e2bf1de0f018df616cdf5ce2a1fd958d93530c90`。发行模式 CLI SHA-256 `3b1927ec69531a55f8ffa8a23a4c22fce30c7db11a3084cd0754f39f637f9b6a`，部署清单 SHA-256 `52411b66893b5a7b2be000972683d540bda1140ba3919787e78af06a369e2a98`。逐项比对 1,444 个文件，验收后仅计划、验收记录及中英文指南有变动。与首轮相比，产品代码仅调整企业问答说明，补充入组及并发回归脚本。其余安装文件和文档组件摘要一致。

沿用首轮 Chromium、企业网页、模型 `deepseek-v4.1-flash-1214`、脚本、题目和合成原件。全新实例重新入组和提问，未复用首轮会话。7 个用例通过逐题复核。6 个有权问题合计调用模型 29 次，历史重新打开后答案和引用一致。下表最后一行列出撤权后提问的请求号。

| 用例 | 实际核对结果 | 请求 ID | 会话 ID | 模型请求次数 |
| --- | --- | --- | --- | --- |
| dedup-before | 加入前，4 条回执去重为 3 项。WX-A11 出现两次 | `8a8a556d-47c1-49e9-a7cb-ad5da9bece36` | `7f102a11-cb53-4e48-9dca-95d1fdd71375` | 5 |
| answer-all | 含隐藏行，26 个已办结编号，逐项匹配 12 条可见记录和 14 条隐藏记录 | `b0d4d9e9-3e06-41c4-8b13-59b929b7619b` | `ba00efa2-d86c-4736-9670-5fd55eb30d88` | 4 |
| answer-visible | 仅当前索引的可见行，12 个已办结编号，未推断全表总数 | `562a4663-41be-48c4-aeab-079d4cd01795` | `5c68701d-0b95-4eb1-ac78-72c4168f7752` | 5 |
| answer-dedup | 加入后仍为 3 项，重复编号和原件不变 | `7a2b6e88-e4e7-4a4e-af20-4f1615717248` | `e8574f5d-a476-4d0d-9a61-f06eb564208d` | 4 |
| insufficient | 资料不足，现有来源没有保修年限，未推测年数 | `183dfc1f-0d41-4fee-bfe2-92c1b4261aec` | `ef594af9-84e7-48ed-9902-787e906392ec` | 7 |
| edition | 签发版第 3 行 SX-798，排除同名旧版 SX-321 | `b9055403-8b24-4763-82e3-1ce6c10e87b8` | `bd94719b-6b19-46b8-a23b-f8ad401d320f` | 4 |
| denied | 撤权后拒绝读取，无答案、新会话或模型请求 | `6efc345c-600b-4430-b22d-4ce32817937f` | 无 | 0 |

按每题实际引用检查索引与原文。下面四份原件均打开引用并核对下载字节。资料不足题对照已核实的巡检表与回执，逐条复核该题所引用的字段和行。两部门的同名工作簿字节相同，文件 ID 和可检索范围不同。

| 原件与首次对应的用例 | 文件 ID | 修订 | SHA-256 |
| --- | --- | --- | --- |
| 维修回执.md · dedup-before | `30462ecc-ecc4-4115-886f-3b0cf0200e4f` | 1 | `d9567041a7c4884bc2b81b6a0c1a2c28c72a7cb1bf8ec9fd89fbbdc8bb640fe8` |
| 巡检登记.xlsx · answer-all | `67aa38ec-ff71-4173-bcd6-741a09d7ebb7` | 1 | `3350ee2bede53738e7440a2d3e2c01b96ce687bebd326db6feec614e9ffb0231` |
| 巡检登记.xlsx · answer-visible | `526ad888-6edc-436f-ab4c-a4e6556360d5` | 1 | `3350ee2bede53738e7440a2d3e2c01b96ce687bebd326db6feec614e9ffb0231` |
| 交接单.md · edition | `ff143cb1-3627-448f-b738-030e5af152eb` | 1 | `3d3301007b3e5f512279d64ca4a3ac473971d0da1e976c7994e3f330d099d89b` |

回执第 4 至 7 行依次为 WX-A11、WX-B22、WX-A11、WX-C33。巡检表全量为第 2 至 27 行，仅可见范围为第 2 至 13 行。入组前后 8 次越部门预览和下载均返回 404。撤权后旧会话、上下文和笔记不可读。指定资料问答的流式连接虽返回 HTTP 200，流内返回 `not_found`，没有完成事件，未触发模型，历史列表为空。

### 修订后候选的权限、并发和恢复

- `tests/enterprise-organizations-e2e.py` 和浏览器模式通过。两名管理员竞争时只提交一条决定和一条审计。审批与降权竞争分别返回 409、200，后续越权重试失败。12 次组织设置变更期间，两部门共 24 次检索只命中本部门，24 次跨部门预览全部被拒。兼岗切换时迟到响应被丢弃。另通过 `tests/enterprise-platform-browser.cjs` 和 `tests/enterprise-contracts-e2e.cjs`。证据返回前与流式输出中撤权，均未在撤权后完成问答。
- `tests/enterprise-program-e2e.py` 和 `tests/enterprise-online-e2e.py` 使用 `--with-organization`。加入前后目录列表相同，原 Key 不能代办组织操作。自撤权成功响应到观察到被阻塞的 API 请求返回 401，间隔约 98 毫秒。撤销 Key 后约 3 毫秒观察到 HTTP 与 MCP 拒绝。创建人降权后约 208 毫秒观察到任务停用。这些是单次观测值。受控请求使用本地测试服务，真实模型仅用于上述网页问答。
- `tests/enterprise-backup-failures.py` 和 `tests/enterprise-rollback-e2e.py` 覆盖版本 3 组织复核、中断及有无新增写入的两种回退，使用测试组件。完整组件停服备份与恢复的证据属于首轮。企业模块单元测试 16 项通过。`scripts/check-enterprise.py` 的传输、诊断、准入、程序访问、折叠、请求头和运维 7 组通过。
- 单独在系统盘运行 `tests/enterprise-operations-e2e.py` 时有一次异常。健康检查通过后，诊断返回 `running=false`、`ready=false`、`instance_lock=false`，当时磁盘检查通过。清理未能停服。按测试路径与程序摘要核对后停止残留实例，确认端口已释放。原进程状态文件已随临时目录清理，无法还原当时哪项身份检查失败。相同程序在系统盘加记启动时间、设备、文件号及命令行，连续 5 次识别正确，日志轮转、容量、目录权限、组件恢复及停服检查通过，未残留该实例。未修改启动器。保留此异常待查，后续如再现应先保存脱敏进程状态和停服返回值。

### 审核结论和发布安排

本轮实测未发现组织角色扩大目录访问、员工越权代办、并发审批重复生效或切换部门后继续显示旧数据。实现与 P2-1 修订 2 的组织、目录及界面边界一致。中英文指南已同步，文档站构建、受影响页面链接和搜索通过。第 4 步已完成本机专项验证，F1.1 正式双机矩阵仍未完成，运维误报仍待排查。保留完整验收标准。按负责人要求，用户权限改造完成且通过发布验收后再发布。后续按计划逐项冻结 P2-7 至 P2-10，当前没有开放跨部门共享。

### Candidate review and release status

All seven browser cases passed on the revised build. Six conversations reopened with matching answers and citations. A denied request made no model calls. Joining the organization preserved folder access for employees, API keys, MCP and scheduled jobs. The implementation matches P2-1 revision 2 in these checks. The full F1.1 two-host tests remain outstanding. One additional operations run failed to recognize a live service. Five subsequent checks identified the process correctly, but the original cause remains open. Keep 0.1.5 in place and defer publication until the user access changes and release checks are complete.
