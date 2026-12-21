# 企业版 P0 实施复核

2026-12-19，复核 feature/enterprise-tenants 工作树及开发候选 392a5f31a7c057b6fc82834104eafbe4543435407b43ab2082a560b319f005b6。对照[实施计划](../zh-CN/企业版演进实施计划.md)第 8.1 节及[冻结基线](../zh-CN/企业版P0-P1实施基线.md) A1、B2、D1–D3。本次更正进度结论，保留此前各专项记录和原始证据，不改变基线。

## 方案与任务权限

[P0-1 专项](2026-12-19-enterprise-p0-1.md)已说明任务单独恢复及完整多原因复核尚未实现。口令专项结果仍有效，P0-1 的 B2 部分未完成。

- passwords.rs 的 secure 记录 security，enterprise_review.py 记录归档恢复的 restore。online.rs 的 commit_source 与 artifact.rs 的 save_job 已拦截重存停用任务。
- core/src/enterprise/control.rs 的 edit_member 在降级和退租时只更新活动任务，未写 role、ended。隔离实例中用真实邀请、接受、提权和目录创建请求准备成员，给该成员预置一条合成活动任务，再通过 HTTPS 依次降级和退租。降级后状态为 disabled，版本 2，无原因。退租后版本仍为 2，原因仍为空。此例检验控制库状态转换，未运行外部同步。
- 目录授权更新处 library.rs:1186、暂停租户处 control.rs:567 未见对受影响任务按 acl、tenant 落库的处理。运行时权限复核仍有作用，不能据此断言发生了越权访问。
- 未找到 POST /enterprise/jobs/resume 及 job_resumed。先补齐停用原因集合、任务版本和原 auto_sync 保留，再按 B2 复核原创建人、原成员、当前权限与凭据。覆盖原因叠加、退租重邀、旧版本、重存、调度及在途撤权。

## 审计与并发

[P0-3 专项](2026-12-19-enterprise-p0-3.md)中十万行比对、下载、撤权和断连等已测结果保留。新增复核发现 D2 偏差，D3 仍有待验证路径。

- 隔离实例先取合法平台快照，再用独立 SQLite 连接持有 BEGIN IMMEDIATE。相同 CSV 请求在写锁下耗时 5.04 秒返回 500 internal_error，释放锁后返回 200。D2 要求开始审计失败返回 503 audit_unavailable。control.rs 的事务开启早于 events::commit，原有插入故障测试未覆盖此分支。
- 普通账号访问平台审计得到 403，按请求编号查到 audit_query / authorization / denied。enterprise.rs:222 增加的 audit_query 不在 D2 固定新动作清单中。应恢复既有 access 分类，保留规定的 audit_export。
- 代码审查发现 Export::drop 同步调用 Control::write，中断记录不经过 events.rs 的有界等待。events::rejection 在检查 export_started 前先申请名额。需要补写锁下断连、拒绝队列满载与丢失计数测试。另需验证客户端保持连接却停止读取时 120 秒截止是否能生效，现有取消和模拟时钟用例未覆盖传输阻塞。这些为代码风险，未计为实测失败。

## 验收与运维

主仓库 changelog/evidence/2026-12-19-enterprise-transport/p03/verified.sha256 的 44 项摘要均通过，delivery/checks 八组退出码为 0。本轮复现程序及输出另存 review/review.py 和 review/results.log。未重发模型请求。运行复现时在企业工作树设置 PYTHONPATH=tests，使用上述程序的 --binary 指向 p03/delivery/final，--old 指向 p02/delivery/final。

A2.4 只有本机短测。tests/enterprise-p0-idle-e2e.py 的 prepare_tenant 当前只装入合成 TXT，缺第 9 节固定语料，多轮沿用同一实例会留下之前的上传及审计。正式测试前要准备可重复还原的同一初始副本，验证轮前摘要。旧 Windows 工作端无活动转发监听，其旧脚本缺 A2.4 导出逻辑，应重新打包并校验工作端版本。补齐 B2、D2 并验证 D3 后，再用一致候选复跑共同负载和 A2.4，暂不进入 P1。
