# P0-3 审计查询与导出

2026-12-19，企业工作树 feature/enterprise-tenants，以 d6321860 为起点。按[计划第 8.1 节](../zh-CN/企业版演进实施计划.md#81-近期交付顺序)及[实施基线 D2、D3](../zh-CN/企业版P0-P1实施基线.md#d2-审计写入与故障)核对。以下均在隔离实例执行，未改生产数据。

## 范围与来源

- 只读核对主工作树 pros/WeKnora 的 91da837714736d80502eaf963d036bc5e89939a4。internal/handler/audit_log.go 第 54、216 行和 internal/application/repository/audit_log.go 第 43 行提供主体、动作、结果筛选、入口隔离与 ID 倒序的参考。其平台范围仅平台事件。本项目按 D1 允许系统管理员跨租户查脱敏事件，平台事件的 tenant_id 为空。租户入口只读当前 owner/admin 所在租户，省略来源。
- core/src/enterprise/control/audit.rs 实现服务端快照、短事务、逐批核权、清理与导出阶段。core/src/http_api/enterprise/audit.rs 接入 HTTP 和 UTC 零点调度。浏览器 AuditLog.svelte 使用同一快照翻页并下载全部结果，audit-csv.ts 核验原始字节摘要与逻辑行数，去掉完成标记。普通拒绝保留 access 分类，查询拒绝标为 audit_query，导出拒绝和中断按 audit_export 记录。
- 已有 v2 早期表约束缺 aborted。停服、备份并验包后显式 migrate。只识别匹配的旧表和索引，事务内保留历史行及 sqlite_sequence 高水位。普通打开不执行迁移。测试以旧候选 9b46a3d9 创建旧库。两次迁移后旧数据一致，保留编号上界 555，新行 556，重启补记未完成导出。
- 同轮发现清空数据撞上索引时原先返回 500。现在返回 409 indexing_busy。测试用临时实例排队状态确认原件登记仍有效，无遗留清理意图或假成功，索引结束后可清理。

## 专项证据

主仓库 changelog/evidence/2026-12-19-enterprise-transport/p03/ 下 delivery/final 为最终开发候选，SHA-256 为 392a5f31a7c057b6fc82834104eafbe4543435407b43ab2082a560b319f005b6，构建标识 development-ac225f25aaaee93b。测试部署包和 Docling 组件使用隔离夹具。初版 final 为 ebd08401，保留其失败记录。

- tests/enterprise-audit-export-e2e.py 配合 enterprise-audit-browser.cjs 验证真实 HTTPS 和 Chromium。实际产生登录失败、冷却、成员邀请、目录授权、原件删除、恢复、配置模型、导入 Docling 组件、清空数据九类事件，检查字段及敏感内容。20 租户 100,000 条合成历史，快照后插入新行，JSON 与 CSV 分别逐 ID 对照数据库倒序清单。平台 100,000 条，单租户 5,000 条。浏览器另验下载总数、前两页编号、来源隔离及标记移除。覆盖空结果、公式前缀、引号及换行、筛选边界、游标、超行、撤权与开始或结束审计失败。
- rust-final.log 记录最终服务端代码的 14 项企业测试通过。快照 1,024 名额及过期回收，导出 50,000 行后分场景降权、清理、取消、模拟超时和注入完成审计失败。没有完成标记，阶段为 started 后接单条 aborted。清理函数按 1,000 加 1 分批，代数增加两次。未等到自然零点，未实等十分钟过期和 120 秒超时。完成写入故障时允许已授权数据行传输，浏览器丢弃未完成文件。
- index.log 对比 SQLite 内存库三次批量插入十万条，中位耗时无二级索引 89.7 ms、已有四索引 215.7 ms。EXPLAIN QUERY PLAN 命中 audit_tenant_page、audit_actor_page、audit_action_page、audit_cleanup。查主体均值 4.206 降至 0.093 ms，清理选取 2.226 降至 0.015 ms。保留原四项，不再加索引。这是微基准，未测生产落盘吞吐。
- 初版口令恢复 PTY 断言失败，拆分退出状态和回显检查后复现回显。合成输入 400 次有 2 次回显。检查 rpassword 7.5.4 的 prompt_password_with_config，先打印再进入无回显读取。企业 CLI 在 Unix 先关闭回显，跨两次输入保留设置，退出后恢复。delivery/echo.log 中 400 次均无回显且恢复，interrupt.log 中 Ctrl-C 恢复 10/10。最终候选 password、audit、cooldown、export、real 均退出 0。100 账号突发为 2 成功、98 次 429，仍记失败。
- 首版用榆树仓库、交付候选用松林仓库各做一次真实模型浏览器问答。最终候选通过 deepseek-v4.1-flash-1214 返回 SL-829-47 [1]。停服备份、隔离恢复、撤权、放行、改密后重开会话 74154183-cec1-4179-882a-9f7db83c5442，引用原文和下载摘要 54badbdca5b337206b2bef2359113a5f7437776e13192e72be1ce5166806f10b 一致，重开无新提问。证据为 delivery/before.json 和 after.json。
- 前端检查 0 错误 0 警告，语言与 CSV 测试 26/26，Vite 和中英文文档站构建通过。enterprise-web 两种语言各核对 51 个内部链接及锚点，11 个搜索词。现有移动阅读截图与本次对话框无关。

## 并发与后续

tests/enterprise-p0-idle-e2e.py 在原 A2.3 参数上增加 --audit-export。只在隔离服务启动前写入前一 UTC 日固定时间窗的合成历史。每 60 秒重新取快照，核对 5,000 条编号摘要、完成标记、租户及耗时。旧工作端缺失 A2.4 报告不得判通过。历史行不计为业务写入。

- delivery/disconnect.log 验证真实 HTTPS 读完 50,000 条立即断开，按请求 ID 只查到 started/ok 和 aborted/failed。另验其他会话不能复用快照，超过 64 MiB 在预检阶段被拒绝。
- 本机 Chromium 两页，每租户两个账号、10 个目录、每目录一份历史资料。模型替身。预热 3 秒，排空 10 秒。直连甲重载稳态 25 秒，业务 582/582，上传 2/2，5,000 条导出 404 ms。代理乙重载稳态 65 秒，业务 1,512/1,512，上传 6/6，第 0 和 60 秒导出分别 269、266 ms。三次导出编号摘要一致。报告位于 delivery/overlay 和 delivery/proxy。
- **P0-3 功能专项通过，A2.4 正式验收未完成**。前次 Windows 负载工作端的本机转发进程与套接字均已离线。重新接入时更新负载脚本，按 A1 与第 8.1 节复跑共同负载，分别做 A2.3 和 A2.4 双租户双向、直连和代理、每档三轮。每轮稳态 600 秒须验证 10 次导出，单次不超过 30 秒。保留历史 PDF 快搜缺口和 P0-0 旧结果。新候选未做全矩阵、完整 D4 或发布验收。
- 企业工作树开发 CLI 及 build-identity.json 已核对更新，旧版留在 p03/previous-dev。未修改生产实例、提交、推送或发布。
