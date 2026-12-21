# 企业版 0.1.4 异常时段定点回放

2026-12-21。接续[计时与验收范围提案](2026-12-21-enterprise-timing-and-scope.md)，按[基线 A2.6、A3](../zh-CN/企业版P0-P1实施基线.md)和[实施计划第 9、10 节](../zh-CN/企业版演进实施计划.md)做本地定位。**发行程序在两个短片段中运行正常。原 SIGTRAP 和 1022 ms 首字超标均未关闭。** 没有追加 Windows 测试或调用外部模型。冻结口径不变。

## 先复核旧报告

[原双机首字报告](2026-12-21-enterprise-admission.md)的模拟模型在获取证据后延迟约 200 ms 给出首字。分别用同一台负载机的时间戳拆分每租户 60 次问答。工具起止取客户端收到的工具帧，包含传输开销。以下单位为毫秒。

| 样本 | 计划发起至工具开始 | 工具开始至结束 | 工具结束至首字 | 计划发起至首字 |
| --- | ---: | ---: | ---: | ---: |
| 甲各列中位数 | 62 | 190.5 | 204 | 464 |
| 甲第 550 秒，138 | 176 | 526 | 203 | 905 |
| 乙各列中位数 | 58 | 195.5 | 205 | 457 |
| 乙第 550 秒，139 | 141 | 670 | 211 | 1022 |

第 550 秒两边都是本租户最慢的首字。乙在工具开始前及工具执行阶段均为整轮最慢。用第 10 至 590 秒每次问答前 2 秒的 20 次快搜做比较，共 59 组。第 550 秒前一组端到端中位数 209.5 ms，代理从收到请求至关闭响应的中位数 193 ms，均排第一，对应 59 组中位数为 132 和 121.5 ms。逐请求用端到端耗时减代理耗时，差值的组内中位数 9.5 ms，平时 10.5 ms。

同批 API 搜索用时 215 ms，代理内 197 ms，服务端计时 187.637 ms。代理与服务在同一台 Linux 上。以代理到达时间核对前后 1.5 秒的服务采样，已建立连接 35 至 37 条，回环上限 96。没有直接将 Windows 和 Linux 的墙钟时间相减。优先排查检索竞争和服务端调度。缺少原时刻线程、CPU 排队及 I/O 明细，不能区分代理、检索实现和虚拟机调度的具体贡献。

另核对恢复开始时客户端尚未完成的上一档请求。原超时轮有 1 个，66 ms 后成功结束。[异常退出轮](2026-12-21-enterprise-crash.md)也有 1 个，68 ms 后成功结束。旧驱动实际恢复起点分别比上档计划结束晚 2 和 15 ms，所以相对上档末为 68 和 83 ms。这两次较晚出现的问题均未发现上一档客户端请求一直未完成的证据。服务端任务名额和连接是否归还仍须独立验证。

## 隔离回放

使用[第二候选](2026-12-21-enterprise-rc2.md)的发行 CLI 副本，SHA-256 为 `93ef127829f0f7fa106b20a18bed1de78919c3c5fbc7a66d7f2498281789784a`。Linux Chromium 156.0.8078.4，回环 HTTPS 代理，连接上限 96，服务 CPU 0–3，浏览器 CPU 4–15，共用 8 GiB 限额。每租户 100 个账号、10 个目录、1000 份索引文本和 15 页。新建测试账号、会话和 Key。两份原始报告与本次的每租户文件名、检索标记、修订和 1000 份文件摘要均匹配。

取原恢复段第 150 至 180 秒及第 540 至 570 秒，包含起点、不含终点。按原速连续播放两个片段。与两份旧计划逐条核对租户、操作、序号和原始时刻，1394 项都匹配。报告单独标为 `incident-replay`。未重放之前的积累、压升过程和中间 360 秒，未模拟断网，未重新运行 600 秒恢复。该模式没有调用 200 ms 切档逻辑。

| 原时刻 | 对应操作 | 甲首字 | 乙首字 | 两条问答和甲快搜在代理同时未关闭 |
| --- | --- | ---: | ---: | ---: |
| 第 170 秒 | 问答 62、63 和快搜 3050 | 321 ms | 307 ms | 54 ms |
| 第 550 秒 | 问答 138、139 和快搜 6850 | 290 ms | 289 ms | 51 ms |

- 1394/1394 请求在代理有成功关闭记录，最大发起偏差 29 ms。30 个前台页面持续在线，两边隔离抽查均通过。12 次独立合成问答的答案、文件 ID、修订和原文摘要通过，最慢首字 365 ms。每边 30 条 API 搜索审计。未使用真实模型，本次不新增 D4 结论。
- 239 次采样，服务已建立连接峰值 37，末次 12。代理前端峰值 72，末次 40。仅观察 10 秒，不能判定 A3 的 60 秒资源归还。服务采样为子进程本身，GDB 仍会改变调度。旧故障使用开发通道计时程序，本次使用发行程序，构建、环境和运行时长均不同，不能将耗时差直接归功于某个修复。

## 复查方法和限制

[驱动](../../tests/enterprise-p0-idle-e2e.py)仅对本地测试实例提供可选的 [GDB 记录](../../tests/enterprise_p0_debug.py)。只启动新的回环测试程序，不附加现有进程。调试器不下载符号，异常时保留信号、故障线程、各线程最多 32 层地址与可用符号、可执行区间及文件名。记录不包含参数、环境、局部变量或内存副本。发行 CLI 已去除调试符号，部分帧可能只有地址。现场启动前应保留相同摘要程序与构建标识。

小程序核验发现 GDB 可能将 SIGTRAP 报为普通停止事件。现按系统信号号取证，正常退出无栈文件，受控 SIGTRAP 保存栈并返回 -5。此处只对一次性小程序触发信号。4 项无效组合均在创建实例前拒绝。Node 测试 9/9，初次测试误把原第 150 秒 API 起始租户视作甲，按旧计划已消耗的 285 个 API 请求核正为乙，未修改回放调度。文档站构建及中英文企业版页面各 56 个链接、19 个搜索词通过。

下列命令在开发目录使用系统 Python、GDB、C 编译器和本地 Chromium。SAG_COPY 为上述同摘要的临时 CLI 副本，REPORT_DIR 为新建的报告路径。回放仅用于诊断，保留记录后清理本次临时副本。

```bash
node --test tests/enterprise-p0-transport.test.cjs
/usr/bin/python3 -B tests/enterprise-p0-debug-e2e.py
export SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT=96 SAG_ENTERPRISE_TLS_CONNECTION_LIMIT=96
unset SAG_TEST_A3_TIMING SAG_ENTERPRISE_DOCLING_BUNDLE SAG_ENTERPRISE_REQUIRE_DOCLING
systemd-run --user --scope -p MemoryMax=8G -p MemorySwapMax=0 \
  /usr/bin/python3 -Bu tests/enterprise-p0-idle-e2e.py --binary "$SAG_COPY" \
  --browser "$CHROMIUM_PATH" --debug-service --incident-replay --mixed --proxy --split \
  --accounts-per-tenant 100 --documents-per-folder 100 --service-cpus 0-3 --browser-cpus 4-15 \
  --tiers 30 --rounds 1 --offline 0 --warmup 10 --steady 60 --drain 10 --output "$REPORT_DIR"
```

证据在主工作树 changelog/evidence/2026-12-21-enterprise-rc/rc2/close/followup 下。见 cli.sha256、replay.sha256、run.sh、replay/、compare.py、compare.log、backlog.log、debug.log、invalid.log、transport-initial.log、transport.log、docs.log 和 site.log。验收进度见[进度表](2026-12-18-enterprise-f1.1-progress.md)。

下一步优先补齐同一实例上的队列等待、检索阶段、磁盘及 CPU 采样、控制库各路径计时和名额归还记录，再决定需定点复测的范围。维持独立试用，未变更产品、正式口径或发布状态。
