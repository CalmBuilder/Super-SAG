# 并发转换与快搜修复

范围为企业版冻结基线 A2.3、A2.4 上传后的内容核对。按项目负责人 12 月 20 日指示，停止原 78 轮长测，修复后改用并发专项和两轮双机复测。既有失败和未测项见[五步修正记录](2026-12-19-enterprise-corrections.md)。本次不修改冻结基线，也不发布。

## 原因与修改

旧批次 25 次 scope_changed 均在 TXT 上传和索引完成之后，快搜未返回结果，未继续下载。隔离探针在 548 次并发搜索中复现一次，定位到 search_citation 核对转换稿索引摘要的分支。快搜按多个词匹配，查 TXT 时也可能命中并行转换的 PDF。取可读资料清单后才发布的新索引，按旧逻辑只需原件路径相同就能参与排名，返回引用时才发现其摘要与清单不同，导致整页 409。探针仅用于诊断，已移出产品代码。

- core/src/http_api/enterprise.rs 从本次已授权清单取原件路径、索引文件路径及索引摘要。core/src/store.rs 在快搜排序和分页前同时核对三项。发生换版的内容留到下一次搜索重新核权。本次其余命中正常返回。
- 保留原件校验、引用核验、撤权检查和原有错误响应。未用自动重试或忽略 409 改善数字。未改个人版检索条件、分词和排名。历史 PDF 缺口单独跟踪。
- 新增换版和空授权回归，覆盖旧版本不能读到新文、另一份稳定资料正常命中、新授权可读新版。新增 tests/enterprise-quick-conversion-e2e.py，并发读者各自核对同一份 TXT 文件标识和原文，同时发布 8 对 TXT 和 PDF。

## 证据

主工作区 changelog/evidence/2026-12-19-enterprise-transport/fix 下的 race.log 为诊断记录，race-fixed.log 为首次修复 521 次搜索。最终候选为 quickfix/final，SHA-256 为 ce460b6ebbae428d684cab0c5f36b4ab8e4158d9ce30e788ee5faee8f6aee894，构建标识 development-e831536caa667b27。quickfix/conversion.log 最终候选三名读者各 177、173、174 次全部通过。quick.log 3 项快搜测试通过，quickfix/rust.log 24 项企业及检索检查通过，存在交叉覆盖，不累加。

quickfix/before.json、after.json 核对真实浏览器、deepseek-v4.1-flash-1214、合成资料、引用与恢复改密后的会话重开。quickfix/headers.json 两入口六类响应头与修复前一致。中文和英文企业版说明同步，文档站构建通过，两种语言各检查 51 个站内链接和 11 个搜索词。

## 两轮复测

使用 tests/enterprise-p0-matrix.py --focused。保持四核、8 GiB、TLS 上限 96、两租户各 100 账号和 1,000 份已索引文本。每轮从同一停服副本恢复，先预热 120 秒，再稳态 600 秒，收尾 60 秒。Windows Chrome 独立发压，使用本地模型替身。10 页直连甲写、30 页代理乙写各一次。原始证据在 focused/。本次只验受影响的并发路径，不能据此承诺支持容量或宣布 P0/P1 联合验收通过。

数据副本 SHA-256 为 aafd377292d17d2a9bd5e81bed0189191e0820138e9ce0d3a486be6dea1f3879。复现命令在企业工作树执行，变量分别指向本次 CLI、已校验的独立浏览器工作端、隔离服务器地址和一个未创建的报告目录。临时工作端已关闭，重跑需重新接入。分租户、操作及阶段的样本与延迟见 focused/operations.csv，原始请求见各轮 mixed 报告和 interference 报告。

```bash
python3 -Bu tests/enterprise-quick-conversion-e2e.py --binary "$binary"
SAG_ENTERPRISE_TLS_CONNECTION_LIMIT=96 systemd-run --user --scope -p MemoryMax=8G -p MemorySwapMax=0 taskset -c 0-3 python3 -Bu tests/enterprise-p0-matrix.py --focused --binary "$binary" --browser-worker "$worker" --listen-ip "$ip" --output "$out"
```

| 场景 | 页面维持 | 共同请求 | 上传至原件核验 | 五千条导出 | 结论 |
| --- | --- | --- | --- | --- | --- |
| 直连，甲写 | 10/10 | 13,940/13,940 | 40/40 | 10/10 | 脚本通过 |
| 代理，乙写 | 30/30 | 13,933/13,940 | 40/40 | 10/10 | 上传专项通过，整轮未达标 |

两轮租户隔离、问答正确性、原件核验与队列恢复均通过，最长导出 757 ms。80 份文件均通过上传、索引、快搜和原件摘要核验，未再出现 409。30 页代理共同负载另有 6 次快搜、1 次目录读取失败，含 5 次 HTTP 502、1 次超时和 1 次连接重置。甲乙问答首字最大 1,397 和 1,582 ms，单租户只有 60 次，按 A3 必须逐次不超过 1 秒。不能将本轮记为整体通过。

校正 Windows 时钟偏移约 -2.1 秒后，异常附近服务回环连接数由 42 升至 64，三次采样触及 core/src/http_api.rs 的 64 个名额。直接 TLS 的 96 不适用于此处。代理逐请求跟踪仅覆盖问答、API、下载，缺少上述失败请求的后端连接记录。连接上限是下一步排查线索，具体原因未证实。没有修改连接上限、生产部署或正式发布版本。
