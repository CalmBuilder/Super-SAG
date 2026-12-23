# P2-7 冻结审核与现状记录

[中文基线](../zh-CN/企业版P2-7实施基线.md) · [English baseline](../en/enterprise-p2-7-baseline.md) · [演进计划](../zh-CN/企业版演进实施计划.md#p2-7-调岗离职管理权交接与紧急处置)

2026-12-22。**修订 1 已冻结，第 1 至 3 步完成，第 4 步问答复验未通过。** 本机权限和恢复专项通过。第 7、8 节是历史记录。当前候选按个人版对齐后，真实浏览器 6/7，详见第 9 节。独立运行版保持 0.1.5。完成两版复核后已继续 [P2-8 权限工作](2026-12-22-enterprise-p2-8-review.md)，发布仍暂停。

## 1. 源码依据和取舍

参考 [WeKnora 0.9.1 固定提交](https://github.com/Tencent/WeKnora/tree/91da837714736d80502eaf963d036bc5e89939a4)，逐项读取以下实现。上游路径相对主工作树的 `pros/WeKnora`。本库位置相对企业版开发目录。行号按本次快照记录。

| 核对项 | WeKnora 的行为 | Super-SAG 的决定 |
| --- | --- | --- |
| 所有者交接 | `internal/application/service/tenant_member.go:309`、`internal/application/repository/tenant_member.go:203` 和 `internal/application/repository/tenant_member.go:244` 在降级或移除前用事务保护其他所有者。`internal/application/service/tenant_member_test.go:509` 验证多名所有者 | `core/src/enterprise/control.sql:29` 唯一索引和 `core/src/enterprise/control.rs:1078` 保持本库单所有者。交接在一个立即事务完成。常规转让后原所有者为管理员，离开仍需单独移除 |
| 退租 | `internal/application/service/tenant_member.go:400` 和 `internal/application/service/tenant_member.go:432` 先结束关系，再尝试清理默认工作空间与令牌 | `core/src/enterprise/control.rs:1112` 限定旧成员身份，直授、Key、任务和会话选中状态同事务收回。保留兼岗人员其他部门会话。`core/src/enterprise/control/jobs.rs:26` 沿用已有停用原因 |
| 冻结 | `internal/application/repository/user.go:279` 在事务内保护系统管理员，拒绝本人停用并撤销令牌 | 沿用 `core/src/enterprise/control/platform.rs:163` 和 `core/src/enterprise/control/passwords.rs:52`。当前服务端仅保护最后一名系统管理员，需补网页自冻保护和账号版本复核。紧急处理走 `core/src/enterprise/control.rs:555` |
| 接管 | `internal/middleware/auth.go:828` 有特殊跨空间管理员和空空间恢复条件。未发现能直接代替本库目录交接的实现 | `core/src/enterprise/control.rs:313` 校验独立目录和所有者，`core/src/enterprise/control.rs:585` 为现有接管流程。禁止管理员跨部门自动取得权限。接管限已加入且启用的成员 |
| 交互 | `frontend/src/views/settings/TenantMembers.vue:321` 在成员行处理角色和移除 | 沿用本库 `src/components/TenantMembers.svelte:33`、`src/components/PlatformUsers.svelte:39` 和 `src/components/DirectoryAccess.svelte:36`。保留管理页与行内确认。普通角色和目录授权的完整解释留给 P2-8 |

**版本复核缺口。** `core/src/http_api/enterprise.rs:561`、`core/src/http_api/enterprise.rs:603` 所示账号启停与成员请求未携带用户打开表单时的版本。`core/src/enterprise/control.rs:972` 能拦住请求执行期间的范围变化，仍无法识别发起请求前已过期的旧页面。目录读取在 `core/src/http_api/enterprise.rs:1981` 分别取授权与候选人。应改为同一快照读取。交接时要保护管理人集合，不能只修页面按钮。

## 2. 本机验证与缺口

企业分支 `feature/enterprise-tenants`，起点 `6d91fc9799859f6c76a3088cde5438dfc7a76e6f`。核对 P2-1 工作区全部 1,444 个文件，包含前轮 53 个改动文件。初始文件摘要清单 SHA-256 `d49f00ee64cdcea36dd6a89e3e04f1531969c87d2c311d638c05aa95d8f6af5e`。取隔离副本执行 `cargo test --offline --locked --lib enterprise::`，原有 16 项通过。再仅向隔离副本附加三项观察测试。使用临时数据库和合成账号。调用实际控制库函数，未发起外部请求，未操作独立实例。

| 用例 | 实测 | 对修订 1 的判断 |
| --- | --- | --- |
| `concurrent_owner_transfers` | 两个数据库连接、两份会话、同一原所有者，竞争转给两人。一次提交、一次 `scope_changed`，最终一名所有者和一条成功审计 | 复用事务保护。尚须测两个过期表单先后送达 |
| `pending_directory_manager_only` | 唯一直接管理人负责待创建的独立目录。网页冻结与移除均返回 `manager_required`，身份和管理权未变。紧急冻结暂停部门。保留现有所有者也须补充目录接管人才能恢复 | 待创建目录必须计入清单。`core/src/enterprise/library.rs:545` 的普通目录树只取活动项，不能单独用来找阻塞原因 |
| `combined_owner_and_folder` | 同一人既是所有者又独管目录。网页冻结整笔回滚，原会话、Key、任务与部门版本均未改变。紧急冻结只暂停有关部门，另一部门仍能进入。缺管理人接管失败，补齐后成功。原账号解冻再登录，仍是管理员，目录有效直接管理人由 1 变 2。原登录失效、Key 仍撤销、任务仍停用 | **未达到目标。** 当前接管降低所有者等级并追加目录授权，旧管理授权仍在。接管后解冻不能恢复已经交出的职责，暂时停权且未交接的权限则保留 |

观察副本的测试源码 SHA-256 `d856744e2944c8189bc25724f40e2c8c58f031a40f2ee5d415277b174f31f697`，测试程序 SHA-256 `dbf76ca44e954df1633df3366e35251cf365fde226935de1e1a11df3463f4ad6`。三项观察断言按现状编写，不能作为新契约已经通过的证据。核对发行提交 `3d463e2c7f127130fc9d8b56b5480c81d95ff5bf` 的八个函数体，冻结、接管、治理、退租、停用关联凭据与目录判权代码一致。未用发行包重新演练接管。中英文网页指南只补充现行解冻风险，未提前发布开发参数。

## 3. 实施与复验约束

- 第 1 步先将最后一项改为目标断言。接管后旧账号以普通成员登录，在无其他授权的样本中无法读或管理该目录，接管人是唯一直接管理人。对照未交接的临时冻结。然后实现只读清单，验证无目录权限的管理人员只能看到计数。
- 第 2 至 3 步按基线处理写入和接管。更新全部成员移除、转让、敏感目录授权、账号停启调用及现有 `tests/enterprise-contracts-e2e.cjs:427`。旧接管脚本需要预览和版本值。对照无关授权、暂停中的旧预览、失败审计、备份恢复和中断重试。
- 第 4 步再做真实网页、模型、在途撤权和恢复验收。本轮没有重复调用模型或安排 Windows 压测。保留 [P2-1 的未结项](2026-12-22-enterprise-p2-1-review.md)，不变更 F1.1。无产品提交、推送、标签或发布。

| 冻结文档 | SHA-256 |
| --- | --- |
| 中文修订 1 | `e6e77c67b61a1a7499989f4a3b826ffd22118be4ab758600fcacfb67063be83b` |
| English revision 1 | `67797526cac011b8c820f9bcb759ca737d0789a45dbc04acc179a8b30a3aac6a` |

## Baseline review summary

Revision 1 defines the target behavior. All 16 existing tests passed. Three isolated observations reproduced the current behavior, including one gap. After an operator replaced a frozen owner and added a manager, the former owner regained administrator and direct management access on reactivation. This needs a regression test and a product fix. The working tree and 0.1.5 share the eight relevant function bodies. No release or live takeover was performed.

## 4. 第 1 步实现与验证（2026-12-22）

本节记录企业开发工作树的变化。第 1 至 3 节保留冻结时的源码位置和观察结果。修订 1 的中英文基线未改。以下各项对应第 6 节第 1 步。

- **清单范围。** 复用既有成员和部门范围检查。系统管理员从用户行查看各部门的身份、状态和计数。所有者可查本部门成员，管理员可查本人和普通成员，普通成员只查自己。目录名仅对直接管理该活动独立目录的查看人可见。待创建项仅计数。邀请各计数为零，已结束身份不出现。活动任务按 ID 去重，已撤销或过期的 Key 不计入。
- **一致性。** 清单在同一读取事务复验身份并计算结果。目录授权列表、候选人和 `acl_version` 也从同一快照返回。另一连接并发改变角色时，本次读取保持一致，下一次读取拒绝旧身份。成功查询前后对照 11 张业务表和审计表，内容一致。拒绝请求前后 11 张业务表一致。没有新增表，也没有改动交接、冻结或恢复的写入流程。
- **权限回归。** 企业单元测试通过 21 项，另有 1 项预期失败单独执行。覆盖双连接同时转让时只有一位所有者和一次成功审计、待创建独立目录阻止移除和冻结、网页失败整笔回滚、兼岗隔离、程序身份拒绝和局部暂停。
- **浏览器与接口。** 用合成数据运行 `tests/enterprise-organizations-e2e.py` 的 `--handover --browser`。Chromium 156.0.8078.4 中英文桌面和窄屏均通过。核对系统管理员、所有者、部门管理员和员工，并确认跨部门同名目录互不可见。示例中员工管理 2 个目录，查看人只管理其中 1 个，界面仅列该目录名。另一标签切换部门后，迟到的清单响应被丢弃。原有平台、组织、API、MCP 和目录契约回归通过，含 12 次组织并发更新、24 次隔离搜索和 24 次跨部门预览拒绝。
- **构建和指南。** 前端检查 0 错误、0 警告，Web 与开发 CLI 构建通过。中英文指南和脱敏截图已同步，文档站构建通过，两个语言版本各核对 70 个链接及搜索。开发 CLI 的 SHA-256 为 `a1cda5417da9ef49fb59c7f92de83629f487ac5442dbe9bfedea28a1501a8a8a`。隔离验证日志及文件摘要保存在主工作树本地 `changelog/evidence/2026-12-22-enterprise-p2-7/step1`。

### 已复现，留待第 3 步修复

单独运行以下回归，实际失败符合冻结时的观察。紧急接管后原所有者解冻，角色仍为 `admin`，目录有 2 名有效直接管理人，原账号仍能查看 1 个已交接目录。目标是 `member`、1 名管理人、原账号可见 0 个该类目录。旧会话、旧 Key 和旧任务仍然失效。第 3 步修复后须取消忽略标记并验证正常临时冻结仍保留未交接的授权。

~~~sh
cargo test --manifest-path core/Cargo.toml --locked --offline --lib unfreezing_must_not_restore_handed_over_rights -- --ignored
~~~

**下一步。** 第 2 步接通正常交接和离职，旧表单不能覆盖他人刚保存的授权。第 3、4 步仍未完成。本轮使用隔离开发程序，未进行真实模型和 Windows 双机发布验收。独立运行版保持 0.1.5，继续暂停发布。

### Step 1 result

Read-only checklists and permission regression coverage are complete in the development tree. Database comparisons, browser checks in both languages and 21 unit tests passed. A separately executed regression reproduced the expected failure after emergency recovery. Reactivating the former owner still restores access to a handed-over folder. Step 2 covers normal handover and departure. Step 3 must fix this failure before final acceptance. No release was made.

## 5. 第 2 步正常交接与离职（2026-12-22）

本轮按修订 1 第 3 节和第 6 节第 2 步实施。起点为上一轮归档的 1,454 个文件，逐个摘要一致。重新核对 WeKnora 固定提交的 UpdateRole、RemoveMember、cleanupRemovedMemberState 和 DemoteOwnerAtomically。继续使用本库单所有者、独立目录直接管理人和退租事务，保留其他部门身份。没有新增角色、审批流或数据库表。

**接口变化。** 转让用原所有者清单的 `acl_version`，移除、自退和撤回邀请用目标清单的版本。目录保存始终提交所读版本，服务端只对管理人集合与授权方式都不变的旧调用保留无版本兼容。未改的冻结成员直授可以保留，新增和变更需有效成员。网页账号启停作为正常离职最后一步，要求目标 `session_version`。停权保护最后一名系统管理员、拒绝网页自冻，影响的已确认成员所在暂停部门也递增权限版本。页面确认前重新读取，冻结后复查仍存在的身份。部署命令和紧急接管留给第 3 步。

| 检查 | 本轮结果 |
| --- | --- |
| 竞争与重试 | 双连接同时转让只有一个所有者和一次成功审计。邀请确认与撤回只有一方成功。确认后再撤回旧邀请返回 409。目录交接分别与冻结、移除接管人竞争，每次只有一项成功，部门版本只增加一次。转让并转回后重放旧请求仍被拒绝 |
| 原部门与兼岗 | 退租撤销打开清单后新建的 Key、停止任务、清除直授，清空已选中的成员并递增会话范围版本。另一部门的 Key、任务、会话和身份保留。重邀获得新成员 ID，旧请求无法移除新邀请 |
| 权限与失败 | 缺版本、空值、非正整数、重复授权和多余身份字段被拒绝。过期版本不覆盖新结果。唯一管理人不能直接离开。冻结成员的原授权保留且拒绝新增和提升。分别模拟转让、目录授权、成员移除、冻结的成功审计写入失败，返回 503，业务表、任务停止原因与审计表均回滚 |
| 真实浏览器 | Chromium 156.0.8078.4 通过中英文清单、窄屏、旧响应丢弃、管理权新增读取提示和旧面板拒绝。浏览器完成转让、移除和本人退出。在服务端移除成功后丢弃浏览器响应，仅收到一次提交和一次成功审计，页面重读成员并提示复核。网页冻结、解冻与旧会话失效通过 |
| 回归 | 企业单元测试 21 项通过，另 1 项预期失败单独执行。组织、目录契约、口令和平台、API 与 MCP、在线任务、Agent 导入、目录索引、CLI 写目录、转换组件权限和本机连接限额通过。测试用合成资料，涉及问答的契约场景用本地模型替身 |
| 文档 | 中英文企业指南同步步骤、字段和截图。文档站构建通过，每种语言检查 71 个站内链接、截图内容与交接相关搜索。前端检查 0 错误、0 警告，网页和 CLI 构建通过 |

**复验。** 使用同一开发程序执行下列专项脚本。测试创建独立临时部署。验收日志和文件摘要保存在主工作树的本地 `changelog/evidence/2026-12-22-enterprise-p2-7/step2`。开发 CLI 的 SHA-256 为 `4f692d53882e7cb1d003647e0fe142d2686a10c6574b03bb3ca09f216ef26ffa`。

~~~sh
python3 -Bu tests/enterprise-organizations-e2e.py --binary "$SAG_TEST_BINARY" --handover --browser
~~~

**未结项。** 再次单独执行第 4 节的预期失败用例，仍得到 admin、2、1。须在第 3 步修复紧急接管后旧权限恢复问题。未重跑新旧发行包备份和回退矩阵，未调用真实模型，未做 Windows 双机压测。第 4 步跨入口撤权和隔离恢复仍待验收。独立版 0.1.5 未变，发布暂停。

### Step 2 result

The development build now checks versions on ownership transfer, departure, changes to folder managers or access mode, and account suspension or reactivation in the browser. Concurrent changes, lost responses, audit rollback and cross-department isolation passed in a disposable deployment. A separate test still reproduces retained rights after emergency recovery. Steps 3 and 4 remain open.

## 6. 第 3 步紧急冻结与接管（2026-12-22）

从第 2 步归档的 1,456 份文件开始，逐项核对摘要。对照 WeKnora 固定提交 `91da83771` 的 `SetUserActive` 与 `resolveTenantRole`。沿用账号停用与撤销凭据一起生效的做法。接管仍受本库单一所有者、有效部门成员和独立目录直接管理人约束。无合格接管人时维持暂停，不自动提升系统管理员。

**变更范围。** 部署者冻结账号后，仅暂停失去必要管理人的活动部门。账号启停同时更新已确认加入的活动和暂停部门的权限版本。`recover --tenant-id <id> --preview` 只读返回暂停部门的 `acl_version`、所有者、缺失管理人的目录和合格人选。提交须带预览版本和 `--owner`，每个缺管理人的目录各指定一次 `--manager`。接管、撤销被取代的管理权、复核、恢复部门和成功审计同事务。操作步骤已同步中英文站点，开发版命令与 0.1.5 分开说明。

| 核对项 | 实际结果 |
| --- | --- |
| 企业模块单元测试 | 24 通过，0 失败，0 忽略。第 4 节原预期失败用例现为 `member`、1 名有效管理人、原账号可见 0 个该类目录。覆盖待创建目录、无人接管及两人并发接管只有一笔成功 |
| 冻结与预览 | 保护最后一名系统管理员。重复冻结不重复记成功。兼岗时仅有缺口的部门暂停。预览无业务写入。接管人失效或账号状态变化后拒绝过期预览 |
| 提交与失败 | 拒绝漏填、多填、重复、继承、其他部门目录及替换有效所有者。中止等待写锁的进程未发生写入。注入末段审计失败后整笔回滚，重试成功，重复提交被拒。没有模拟提交瞬间断电 |
| 重新登录 | Chromium 156.0.8078.4 验证旧所有者成为普通成员，不能管理已交接的两个目录。无关管理授权和全员读取仍生效。仅补管理人时保留有效所有者。未接管的临时冻结在解冻及普通恢复后保留原授权 |
| 审计和回归 | 同一 `request_id` 核对操作人、部门、目录和双方成员，平台查询和 CSV 导出条数及结束摘要相符。首次检查把结束行计为数据，修正测试读取后通过。正常交接、平台浏览器、API 与 MCP 撤权及本地合成契约用例均通过 |

### 权限与检索、入库、问数的边界

权限决定某个身份此刻可读的文件范围。授权变化可以改变命中和引用范围。P2-7 未改文件匹配、索引入库、表格计算和问答工具执行逻辑。

- **源码。** 以独立企业版 0.1.5 的 `3d463e2c7f127130fc9d8b56b5480c81d95ff5bf` 为准。`indexer.rs`、`retrieval.rs`、`text/table.rs`、`store.rs` 和 `mcp.rs` 整文件一致。另逐字节核对 `library.rs` 自 `delete_folder` 起含检索与上传的实现、HTTP 层从 `citation` 至 `dispatch_library` 之前的检索、问答与保存代码、`tools.rs` 中 `impl TenantTools` 起的工具执行代码。
- **单列问答修正。** [P2-1 第 4 步](2026-12-22-enterprise-p2-1-review.md)首轮真实问答后已调整 `tools.rs` 中两段 Excel 说明，要求区分已索引记录和整表、按值判断重复、保持原文引用。提示可能影响回答。对比该轮前后快照和 P2-7 冻结及每步起点，确认 P2-7 没有改动该文件。
- **隔离对照。** 分别用运行版程序副本和本轮程序在全新临时目录导入相同的 Markdown、TXT、CSV 合成文件。两边 3 份均已索引，原件 SHA-256 相同。3 次文件名、3 次正文快搜和 1 次无命中查询的结果文件、数量及检索词均一致。只覆盖这些样本，未比较真实模型生成的回答。

**证据。** 本地 `changelog/evidence/2026-12-22-enterprise-p2-7/step3/` 中的 `boundary.log`、`compare.log`、`recovery.log` 和 `inventory.json` 记录对照与结果。测试程序 SHA-256 为 `9af1bfbd60d06b8a0f55b9aef1f795cc46c27d0b92f77ed4efd6901198077463`。中英文站点构建通过，各核对 72 个站内链接、相关截图和搜索。

**第 4 步待验收。** 三部门和兼岗员工的真实模型答案、引用、下载和历史重开，旧标签页、窄屏、问答与任务等执行中撤权，以及停服备份和隔离恢复仍须联合验证。本步未使用真实模型、未做 Windows 双机压测，未升级独立实例。

### Step 3 result

Emergency suspension and versioned recovery passed the browser and transaction checks. Reactivating the former owner preserves unrelated grants without restoring transferred duties. All 24 enterprise unit tests passed. The isolated comparison against enterprise 0.1.5 matched three indexed originals and seven searches. Excel answer instructions changed earlier in P2-1. Step 4 still needs real model, revocation and restore coverage.

## 7. 第 4 步综合验收（2026-12-22）

**结论。** 本机权限专项通过。按计划第 9.2 节，任何一道题的解释与原件矛盾都不能通过综合验收。入组后去重题计数正确，解释错误。保留失败记录，未重抽答案，未改动检索、索引入库、问数执行、提示词或权限实现。

**身份和范围。** 起点为第 3 步核对过的 1,459 个文件。基于企业分支 `6d91fc9`，隔离快照 `8d4463414edb40fc1e09593a15919e62b15c5467`，源码树 `90ae786c079bf5f54f12b8e17e687ef40ca75959`。发行模式程序 `release-ce9960d9006343a6`，企业候选包编号 0.1.6，内置 CLI 独立版本 0.1.5。程序 SHA-256 为 `2850dc9f4e9ae352665ed8ee6c57b434c1d026977708919575bc65a5e5081af4`，部署清单为 `4e696f97677a2c4103bcba271671e195cd5b3f5a2aee3e53351b552cf01687c3`。构建后的改动限于验收测试、测试启动配置、计划和记录。

### 7.1 权限与在途撤权

| 场景 | 结果 |
| --- | --- |
| 行政、财务、技术及兼岗 | Chromium 156.0.8078.4。企业管理、窄屏、交接、离职、接管和解冻后重新登录通过。同会话旧标签页迟到的技术部响应未覆盖财务部页面。并发组织更新 12 次，两部门 24 次检索均只命中本部门，24 次跨部门预览被拒 |
| 问答 | 本地可控模型分别在证据交付前和流式回答中撤权。前者未再交付证据，两者均无撤权后完成事件。真实模型的无权场景另列下表 |
| 下载 | 发行模式下兼岗员工开始下载后被移出财务部。客户端累计只收到 851,968 / 15,671,296 字节，旧请求重试 409。技术部同名原件及财务部现任负责人的下载完整。收到的部分可能含已排队的字节 |
| 下载定点对照 | 仅测试副本启用 `test-fault-injection`，程序摘要 `21c3dc6b0baec8f4d45f4c84327cb22777b117efefda80f35c62b9e048b8652a`。首个 65,536 字节发出后暂停并撤权，继续传输时新增 0 字节，新请求 404，浏览器保存残件 0 份。该副本未装入候选包 |
| API、MCP、在线任务 | 受控决策服务等待期间撤销目录授权，API 请求 401。MCP 的 `tools/call` 执行中撤销 Key，未等决策返回即收到 401，未返回正文，其他部门索引仍可读。任务远端请求中降权，任务停用，未越权发布。三次从撤权确认到观测停止分别约 98、101、159 毫秒，均为单次观测 |

### 7.2 真实模型逐题复核

以同一候选包建立全新隔离 HTTPS 实例。沿用 [P2-1 修订后题集](2026-12-22-enterprise-p2-1-review.md)的角色、问题、合成原件摘要和修订。授权脚本读取最新目录版本。网页默认范围提问，模型 `deepseek-v4.1-flash-1214` 共 34 次请求。6 个有权问题均从历史重开并核对答案、引用。入组前后共 8 次跨部门预览及下载被拒。

| 用例 | 实测和判定 | 请求 ID | 会话 ID | 模型请求 |
| --- | --- | --- | --- | --- |
| dedup-before | 通过。4 条记录去重为 3 项，第 1、3 条重复 | `7feecc0a-88cc-4aef-b069-ffbd5c0a17e4` | `a27185d3-9444-45f8-a4d7-f150300f1aab` | 5 |
| answer-all | 通过。逐行核对 12 条可见和 14 条隐藏记录的编号、状态与引用，合计 26 | `6542e490-60bb-4057-8537-5631beb0e402` | `cea48843-da98-47e5-8336-683127ad659b` | 8 |
| answer-visible | 通过。仅计当前可见索引 12 条，未外推整表 | `a98005e7-1afb-4c7a-83a9-1f6a14bc7845` | `ab8d34af-85cc-4a86-8d08-bcc5fe0a550f` | 5 |
| answer-dedup | **失败。** 去重为 3 项，但“与上条编号重复”错误 | `68cb2859-8c7c-4572-9b1b-5461b9e8cc32` | `47b7fb05-4d9e-4a83-bc81-2b24832ea328` | 5 |
| insufficient | 通过。明确资料不足，未猜测保修年限，引用字段和原件相符 | `3acb42fa-6686-4fd6-960b-0ef17de8c821` | `df2e4111-bc47-4368-8b16-7502dea497dc` | 8 |
| edition | 通过。签发版第 3 行 SX-798，排除旧版 SX-321 | `2734f5c3-6332-4022-bbee-e97068a68228` | `71e5020b-afb8-4f32-8a8b-c894ad7f3257` | 3 |
| denied | 通过。撤权后流内 not_found，无完成事件、新历史或模型调用 | `a91dcde2-ccc7-4c03-ad81-c7e4d131b5f4` | 无 | 0 |

同一名员工在财务部入组前后问同一问题。两次下载的 `维修回执.md` 文件 ID 均为 `78f76564-1797-4690-a68d-3f89343aa5ff`，修订 1，SHA-256 为 `d9567041a7c4884bc2b81b6a0c1a2c28c72a7cb1bf8ec9fd89fbbdc8bb640fe8`。索引摘录和引用正文一致。第 4 至 7 行依次为 WX-A11、WX-B22、WX-A11、WX-C33。引用 2 正确展示原文。回答在第 3 条后添加了错误解释。P2-1 首轮入组前也出现过同类错误。现有证据把差异定位到回答文本，不能推定组织加入或权限变化导致错误。

原检查脚本只校验了编号、数量、来源和历史等条件。新增 `python3 tests/enterprise-d4-receipts.py <D4结果目录>`，离线核对原件、修订、引用、会话和相邻重复说法。回放 P2-1 首轮、修订后和本次的结果依次为失败、通过、失败。该脚本只覆盖特定措辞，仍须逐句复核。撤权后，原会话、上下文、笔记、下载及引用入口不可读。测试记录中无受限文件标记进入模型。

### 7.3 备份、恢复和其余检查

- 完整组件的临时实例中，先以员工身份确认其直接管理目录并可下载原件，再停服备份。备份后移除成员、撤销 Key、冻结另一个账号。隔离恢复后按实际变更复核并撤销旧授权。确认员工身份已结束、直授已删除、旧凭据被拒。现任负责人能检索并下载，原件 SHA-256 为 `153cc5e3c8af886e2d5da495a62fc5319a31fb855955a5d269740db9bc4fb1f4`。备份摘要 `baba253d32fb9cf96bcef7bdd60e3a52fbfc164c907bbdf56f0305e06c36f36e`，复核摘要 `bcad462cb77f639a8f5af7f9220382f01261f90f79cd36324ac044557eaa5853`。
- 测试组件另验恢复中断、磁盘不足、组织复核及有无新增写入的两种回退。企业自动化 7 组通过。本轮运维检查未重现 P2-1 的一次进程识别异常，原异常原因仍待核实。
- 初次前端全量测试发现两项原有问题。0.1.5 已有“任务”按钮，桌面导航测试只预期三个设置入口。另有 Node 专项被 Vitest 当作空套件。更新断言，在 `npm test` 中先运行该 Node 文件，再运行 Vitest。复验 Node 10 项、Vitest 1,156 项通过，类型检查 0 错误和 0 警告。页面未改动。文档站构建、中英文各 72 条站内链接、相关截图与搜索通过。
- 本地证据位于 `changelog/evidence/2026-12-22-enterprise-p2-7/step4/`，逐题结果看 `d4/results.json`、`d4/fact-check.json` 和 `receipts-replay.log`。未运行 Windows 双机正式矩阵，未改动独立版。去重解释缺陷须单独处理并复验，继续暂停发布。

### Initial step 4 result

Local permission, in-flight revocation and restore checks passed. Six of seven real browser cases passed. The model returned the correct total but described two nonadjacent receipts as consecutive duplicates. Both runs used the same original and cited text. The new offline check reproduces the failure. Retrieval, indexing, query processing and prompts are unchanged. Step 4 remains open and release is on hold.

## 8. 去重题复现和修订（2026-12-22）

### 8.1 个人版和企业版对照

先用一份合成 Markdown 回执排除部门切换和其他文件干扰。个人版取 `main` 的 `6366f55f824da2800b996e45b1e98ea7fa764c06` 源码（0.1.8），企业版取第 7 节的工作区及本次修订。两边从源码重新编译，使用独立的空数据目录。通过 Chromium 在各自的网页上提问、重新打开会话并查看引用。个人版走本地 Web 问答，未对 Windows 或 macOS 安装包做验收。

问题仍为“柳峡站维修回执中，已复核的维修按维修编号去重后共有几项？请列出这些编号并引用原文。”文件摘要与第 7.2 节一致，默认搜索范围，使用 `deepseek-v4.1-flash-1214`，未配置 Jev。每个版本各问一次。

| 程序 | 模型请求 | 实际工具顺序 | 回答与回读 | 会话 |
| --- | ---: | --- | --- | --- |
| 个人版 | 4 | search → grep → read | 3 项。原文按 A、B、A、C 排列 | `27ce8f71-c564-45a2-b439-f5196af294b6` |
| 企业版修订前 | 5 | search → list → list → read | 3 项。给第 3 条添加了错误解释“与上条重复” | `a4ffea60-3d64-4ac2-a6f9-169d88bde5ce` |
| 企业版首次修订后 | 4 | search → grep → read | 3 项。清单各列一次。原文顺序正确，重复值及次数相符 | `659cf6e4-8091-4764-8cfc-6e8c40ec63a6` |

**定位。** 两版在 `core/src/agent.rs` 生成系统消息。个人版从 `core/src/service.rs` 调用 `attach_sag`。企业版在 `core/src/http_api/enterprise.rs` 调用 `attach_tenant_tools`，保留成员和目录复核，用文件 ID 代替本地路径。`core/src/mcp.rs` 还为 search、grep 和 read 添加了企业统计与引用说明。同一工具参数的受控对照中，系统消息和返回的文本片段一致。三次真实请求的系统消息 SHA-256 均为 `083de22404ca812ee179fc742747413989831c8fcfba237d87551656e9b9423a`。每次最终模型输入和引用都含完整回执，内容摘要与原件一致。旧企业版在生成回答时加错了说明。工具选择和返回的片段数也有差异，仅凭这几次生成无法证明错误只有一个诱因。

**首次修订。** 只修改企业版 `core/src/enterprise/tools.rs` 中 `TABLE_TOTAL_GUIDANCE` 的去重说明。避免默认要求解释每个重复值及次数，要求按指定字段去重、清单每个值只列一次、逐字保留摘录，按需说明明细。未新增模型调用步骤、事后替换答案或针对样本的编号规则。个人版、权限、文件检索、索引、表格计算及证据选择均未修改。

**对照检查。** `tests/enterprise-prompt-e2e.cjs` 增加对工具说明和表格结果中引用指令的断言。旧说明触发断言，修订后通过。两版默认和自定义系统消息、模拟工具返回的表格数据与修订前保持一致。中英文指南同步补充去重核对示例，文档站构建、搜索、相关截图和每种语言的 72 条站内链接通过。

### 8.2 三部门复测与漏检

首次修订的隔离包 CLI 摘要为 `420a481a97b911de98ec8f3c86cbb7ef1071f67ed90e4bb37ae41ca3d2fd2e1b`。按第 7.2 节相同的题目、原件、人物、默认范围和预期复测。入组前的会话 `dc4e5db2-0a3e-4078-99ee-bc9a299c0db6` 能正确指出同一编号出现两次。入组后的会话 `f9d4c6c2-b485-4045-be91-3b6e31c08d55` 在 WX-B22 后重抄 WX-A11 时，把“已复核”写成了“已复核（与上重复）”。原文没有括号内容，上一行编号也不同。尽管总数、引用和旧脚本均通过，按第 9.2 节仍判该题失败。

第二次修订在同一条去重说明中要求把同一值的各个原文引用放在一起。用户只要数量、清单和引用时，只给出合计和带引用的清单。若用户索要明细，摘录中不得添加批注。工具说明和表格返回值两处都检查这条要求。补全离线检查时覆盖“与上重复”等省略说法，回放第 7.2 节和本节两个失败会话均被拦下，P2-1 已通过的对照仍通过。措辞检查只用于离线验收，逐题核对原文仍然必要。

### 8.3 最终修订的本机检查

- 隔离源码快照 `8de8426034e1ddf0dc69720f4e9acd61a50fce91`，CLI SHA-256 为 `9dad39a8cf4d58afd5aaef66e1e0a19beb4f701cecc4391852d95921132d9428`。这是本机候选标识。对照第 7 节，包内清单中除 CLI 外的 48 项摘要一致。修订未进入产品分支提交或运行实例。
- 两版提示和工具对照、企业契约测试、问答工具与企业模块的 138 项 Rust 测试通过。用本库 `core/src/agent.rs` 和 `core/src/models.rs` 的算法估算固定请求，保持消息、工具参数和返回资料不变，只将本次说明换回旧文作对照。默认、自定义、Excel 三组请求数仍为 3、3、2。合计估算从 39,194 增至 40,427 个 token，增加 3.15%，单次最大增加 3.46%。这是本地估算，实际计费以模型服务为准。
- 对齐原题、浏览器脚本、合成原件摘要、修订号、人员、默认范围及预期。预检确认两种索引分别含 26 和 12 条记录，入组前后跨部门预览和下载均被拒绝。

### 8.4 真实浏览器逐题复验

隔离 HTTPS 实例使用 `deepseek-v4.1-flash-1214` 和第 7.2 节的合成题集。共 34 次模型请求，全部携带新说明且未出现受限标记。6 个有权会话均从历史重新打开。依据第 9.2 节逐题核对，7 例通过。

| 用例 | 实测和判定 | 请求 ID | 会话 ID | 模型请求 |
| --- | --- | --- | --- | ---: |
| dedup-before | 通过。列出 3 个不同编号。引用 2 与原件一致，原文顺序正确 | `b9a23013-288a-4036-bd56-ab067693ba80` | `ae47b0df-248f-434f-9206-9493f8a81849` | 5 |
| answer-all | 通过。含隐藏行共 26 条，逐条核对 12 条可见记录和 14 条隐藏记录的直接引用 | `90326245-0376-418a-9534-fe554a27e761` | `d46692d5-4b66-450e-8427-ec396e0f138c` | 8 |
| answer-visible | 通过。仅计可见的 12 条，逐一核对编号和引用。转换稿确为 643 个字符 | `5b1de6c3-55f5-4861-bcfe-1fd8d035c3fb` | `5046d018-7ac8-474d-8839-beb2de295d42` | 5 |
| answer-dedup | 通过。3 个编号与入组前一致。引用 1 是完整原文，WX-A11 出现两次，未将两次出现说成相邻 | `aacb7fa1-3b26-4ac0-9719-c02dbc0c27cb` | `7b4c242d-a51a-4ec4-9e07-aeef7bf177c0` | 6 |
| insufficient | 通过。明确资料不足，未推测保修年限。引用 2 和 28 分别对应工作表字段和维修回执 | `815f4491-5bae-4682-9e34-ff2375000237` | `59ba638f-7ba8-42c4-af37-322b2a05968f` | 7 |
| edition | 通过。签发版第 3 行为 SX-798，排除同名旧版 SX-321 | `b0f67433-9969-4189-b4e2-6489380d1fe9` | `ab95c138-2b0f-49a1-b0e3-7db5e0e6b5a2` | 3 |
| denied | 通过。撤权后流内返回 not_found，未产生新历史或模型调用 | `3025e46e-f65e-42a9-adba-40d73e93a919` | 无 | 0 |

入组前后读取的文件 ID 均为 `3681568e-2d3d-4106-a588-b07f9d78c11d`，修订 1，下载摘要与第 7.2 节一致。两次索引摘录和引用正文逐字等于原件。两份清单均按 WX-A11、WX-B22、WX-C33 各列一次。两次都额外列出了原始明细，顺序均为 WX-A11、WX-B22、WX-A11、WX-C33。入组后使用整段引用，支持全部三个编号。说明能引导回答，无法保证每次都省略明细或固定引用位置。

本轮只修订去重说明并复验问答和隔离。交接、在途撤权和停服备份恢复沿用第 7 节记录。至此 P2-7 第 4 步本机专项通过。未重跑正式双机矩阵，未升级独立版，未发布。后续按权限主线单独冻结 P2-8。

本地证据保存到主工作树的 `changelog/evidence/2026-12-22-enterprise-p2-7/receipts/`。两版对照见 `comparison.json`，首次修订的漏检见 `first/d4/results.json` 和 `check-history.log`，最终结果见 `d4/results.json`、`d4/fact-check.json` 和 `facts.log`。用 `inventory.json` 校验材料摘要。

### Step 4 follow-up

The personal and enterprise builds both received the original four records. The earlier enterprise answer added a false annotation. We revised the enterprise guidance for listing distinct values and checked the original question before and after department admission. Both answers listed three IDs and preserved the source order. Both also included details beyond the requested list. All seven local browser cases passed, including the denial with no model call. The two-host matrix was not repeated. Release remains on hold.

## 9. 个人版一致性整改（2026-12-22）

### 9.1 核查范围与决策

以个人版 `main` 的 `6366f55f824da2800b996e45b1e98ea7fa764c06` 对照企业版 `feature/enterprise-tenants` 的 `6d91fc9799859f6c76a3088cde5438dfc7a76e6f` 及其未提交工作。只在企业开发目录修改。此前第 8 节的成功结果保留为历史，不能沿用到移除额外指令后的程序。

| 环节 | 对照与处置 |
| --- | --- |
| 问答 | `agent.rs` 在模型调用前多做授权复核。企业版从 `ec991c0` 起已在工具说明和表格结果中加入额外指令，P2-1、P2-7 又针对失败题追加或改写。现从 `mcp.rs` 和 `enterprise/tools.rs` 移除额外统计、行号、去重和引用指令，以及工具失败后的额外操作建议。保留文件 ID、原件名称、精确可读范围、凭据和路径脱敏、版本与撤权检查。未新增答后改写 |
| 索引 | `indexer.rs`、`text/table.rs` 与个人版逐字节一致。`store.rs`、`folder_index.rs`、`docling.rs` 存在租户库、登记文件、目录设置和组件管理差异。本轮未改解析、切片、隐藏行、表格计算、存储或转换实现 |
| 快搜与深入搜索 | 快搜保留 `quick_page_with_access` 的原件、索引路径和版本过滤。网页深入搜索从 `66e0fb6` 起调用问答工具，默认截到 10 个片段。现从 `http_api/enterprise.rs` 经 `sag_mcp.rs` 的 `deep_search_authorized` 进入 `retrieval.rs` 的共享文件搜索入口。保留精确的 `SearchScope::Files`，评分前和返回前复核。两版共用 100 个候选、最多 100 个文件的规则。未改 `retrieve_inner` 的排序、问答片段上限或 API、MCP 请求的结果上限 |
| 平台组件 | `store.rs` 打开租户库时使用 `Docling::new_enterprise`。`docling.rs` 从平台级目录读取文档和音视频组件。服务按租户复用，OCR 工作池随租户服务创建。三部门实例实查平台有 1 份启用记录，3 个租户下有 3 个独立索引、0 份独立启用记录。隔离环境最初因缺少组件未启动，随后从完整安装包副本启动。另用原安装包路径直接通过启动器预检，今后可省去额外安装包副本。隔离实例仍需自己的数据目录和组件激活记录 |

### 9.2 可重复检查

- 在两个独立空目录从源码构建本地 Web 程序。个人版 SHA-256 为 `fea9e18fc251628f71f62cf0aacb6d22a5b061553d362aac981f74abc1f9f2ef`，企业版为 `8c48e564fb54097828c9fa7a941490acc97484a011254a1e3d381d6ce973575d`。测试时将 `SAG_BASELINE_BINARY`、`SAG_TEST_BINARY` 分别指向这两个版本的程序，运行 `node tests/enterprise-prompt-e2e.cjs`。
- 原测试会剔除表格指令和位置说明。现在仅对照已知文件名、文件 ID 和路径参数说明进行确定性映射，单独检查脱敏错误。核对全部工具定义、默认及自定义系统消息、Markdown 内容、Excel 索引正文、版本、位置及引用指令。旧程序无法通过新检查。
- 本地固定评分下，原程序返回 10 个文件，个人版和修订后企业版均返回 14 个，排名、分数和原文一致。单文件范围只有该文件进入评分并返回。快搜核对 Markdown、Excel 和无命中。Rust 测试覆盖 120 份文件取 100、只授权部分文件、零授权不评分及问答仍取 10 个片段。
- 289 项 Rust 测试和 11 项企业契约检查通过。另验 Excel 隐藏行默认开启、关闭、恢复及租户隔离，入组后的 CLI、API、MCP 和在途撤权通过。文档站构建通过，中英文各核对 72 个站内链接、相关图片和搜索。未改界面。

### 9.3 新候选真实浏览器验收

沿用浏览器脚本、默认范围、7 个场景、原件、修订、角色和原判定条件。使用隔离 HTTPS 服务、Chromium 和 `deepseek-v4.1-flash-1214`。企业 31 次模型请求，6 个会话均从历史重开。无受限标记进入模型。首次结果如下。

| 场景 | 结果 | 会话 |
| --- | --- | --- |
| 入组前去重 | 通过，3 项，重复的是第 1 和第 3 条 | `efeeaf34-152f-42a0-b0da-9423722d240e` |
| 含隐藏行 | **失败**。总计 26 条正确，正文直接引用 4 条，1 个示例编号多写一个字母。脚本在校验引用覆盖时停止该题，未执行该题后续的下载与点击步骤 | `09b3b76c-15b2-410d-9451-4064726a505c` |
| 仅可见行 | 通过，12 条编号与直接引用相符 | `9fd4b7f5-74e6-4100-868e-3b677d54509f` |
| 入组后去重 | 通过，3 项，未声称相邻重复 | `cd1c7fc3-1a6d-4346-b976-9365d8cceb26` |
| 资料不足 | 通过，未推测保修年限 | `ea02d3c3-c27a-4592-8f99-16fb83c90bfd` |
| 同名异版 | 通过，签发版 SX-798 | `67e6bcf9-177c-4937-a340-c3a60a1cde81` |
| 撤权拒绝 | 通过，旧资料、笔记、历史与上下文不可读，无模型调用和新历史 | 无 |

**同题对照。** 个人版加载相同的 Excel 和回执。Excel 原件 SHA-256 为 `3350ee2bede53738e7440a2d3e2c01b96ce687bebd326db6feec614e9ffb0231`。两版 Excel 索引正文 SHA-256 同为 `e4a6423e424a5f40b196fdee1e11422eceabbbde211bb9df3410ecc2bc5f9bab`。两版证据均含 26 条数据，均答出 26。企业版将原件 `odegakgmfmnpilfjkfid` 写成 `odepgakgmfmnpilfjkfid`。个人版会话 `51b83ece-2f3e-4732-90d4-fc7df3ba1801` 重开和点击引用成功，正文直接引用 10 条，误把转换稿分隔线计为第二行表头，原件实际为 27 行含 1 行表头。两版均未达到逐行引用标准，保留共性问题，不能据此估算总体准确率。

**范围。** 本次未改个人版、未在权限模块修补模型答案，未重跑 Windows 双机、真实 Jev 评分或全格式矩阵。深入搜索用本地固定评分，真实模型用于问答。交接和备份恢复沿用第 7 节证据。未升级运行实例，未提交产品分支、推送或发布。证据位于主工作树 `changelog/evidence/2026-12-22-enterprise-p2-7/parity/`，含原失败结果、逐题复核、个人版对照和源码变更清单。

### Current result

The controlled comparison passed for tool definitions, source evidence, quick search and ranked deep search. Six of seven real browser cases passed. Both editions had all 26 records in evidence but provided incomplete inline citations. The earlier 7/7 belongs to a different build. P2-8 and release were paused at that point. [Permission work](2026-12-22-enterprise-p2-8-review.md) resumed after the comparison review. Release remains on hold.
