# 企业回环 HTTP 连接上限复核

按 P1-4 和[上次 30 页代理结果](2026-12-20-enterprise-quick-search.md)，本次只改变企业回环服务的连接名额。原值 64，拟测 96，与已用的代理单进程后端连接池上限对齐。保留默认 64，回退时取消回环配置并重启。直连 TLS 与个人版保持原行为。

上次 4 核、8 GiB 服务端，文件描述符上限 1,048,576，进程峰值 98 个描述符，常驻内存峰值 797,852 KiB。增加 32 条连接至少预留 32 个套接字描述符，另给文件传输留余量。保留 8 GiB 上限与 7 GiB 停压线，按实测复核。30 条常驻事件流之外还要容纳轮询、问答、检索、下载、上传和审计。代理开启多个进程时需合计所有后端连接池。

旧候选 ce460b6ebbae428d684cab0c5f36b4ab8e4158d9ce30e788ee5faee8f6aee894。tests/enterprise-proxy-limit-e2e.py --legacy 在隔离实例保持 64 条 HTTP 连接，第 65 条通过相同 HTTPS 代理访问会话接口，代理记录上游 ECONNRESET 并返回 502。关闭一条连接后正常返回未登录 401。该实验复现了满额重置机制，上轮没有逐条快搜和目录传输跟踪，无法倒推七次失败的全部原因。

## 实施与边界

- core/src/http_api/enterprise.rs 新增 SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT，企业 HTTP 仅监听回环地址。与直连 HTTPS 复用相同的正整数校验，配置互不影响。core/src/http_api.rs 将现有 HTTP 名额改由调用方传入，个人 API 仍固定为 64。保留满额快速拒绝，不重试上传和写请求。代理应按总连接预算限制上游并发与等待时间。
- 新候选 development-5109cc47342bd176，SHA-256 为 ca0d5653dab4e0802b94913fdb477be7eb3decba2b75e374beb2b4c322ca2d6a。主工作区 changelog/evidence/2026-12-19-enterprise-transport/fix/proxy 保存本轮日志。旧版对照见 before.log，新版见 limit.log。默认 64、显式 1、96 均验证满额与释放恢复，96 档在已有 64 条连接时仍能正常返回会话响应。7 种非法值均拒绝启动。
- real.log 和 before.json、after.json 记录合成资料与 deepseek-v4.1-flash-1214 真实浏览器问答、原件引用和改密后历史重开。直连环境故意配置无效的回环上限，直连运行不受影响。headers.json 对照直连和代理六类响应头与上次候选相同。中英文企业说明已同步，站点构建通过，两种语言分别验证 52 个站内链接、12 个搜索词。
- tests/enterprise-p0-mixed.cjs 扩充快搜和目录请求的代理连接跟踪，tests/enterprise-p0-matrix.py --proxy-only 只执行 30 页双租户乙写 A2.4。每轮 120 秒预热、600 秒稳态、60 秒排空，压测用模型替身。新跟踪增加记录开销，仅核对绝对指标。已向项目负责人请求重新接入 Windows。

## 12 月 20 日本机复测

本机 Chromium 156.0.8078.4，服务及代理 CPU 0–3，浏览器 CPU 4–11，共用 8 GiB 内存限制。热身前从同一停服副本还原，数据摘要 f39465f6c13a16d6e0516d4a09d2ac73967221721f4469f5604b7cdbd9d12b09。实际 HTTP 名额 96，后端连接峰值 68，代理前端 92，服务峰值 100 个描述符、808,500 KiB 常驻内存。见 local-summary、local/rounds.jsonl、local/A2.4-30-AB-B-proxy-1 逐请求报告与代理跟踪。

| 租户 | 持续在线 | 快搜成功 | 快搜 P95 / P99 毫秒 | 问答首字 P95 / 最大毫秒 | 问答完成最大毫秒 |
| --- | --- | --- | --- | --- | --- |
| 甲 | 15/15 | 3,000/3,000 | 184 / 367 | 1,215 / 1,353 | 3,314 |
| 乙 | 15/15 | 3,000/3,000 | 228 / 491 | 1,380 / 1,441 | 3,393 |

- 共同请求 13,940/13,940，零 502、重置及硬超时。代理逐条关联 6,000 次目录、6,000 次快搜、120 次问答、600 次 API 和 20 次下载，均有上游 200。其余 1,200 次切换从浏览器请求核对。40/40 份文件完整校验，10/10 批导出最长 899 ms。隔离及排空通过。
- 13/120 次问答首字超过 1 秒，其中 11 次与每 30 秒上传同一计划时刻。仅为时间相关性。每租户只有 60 次，按 A3 逐次判定，整轮未达标。与上一轮双机不能直接算相对性能。独立 Windows 工作端尚未重新接入。本轮未更改正式服务配置。
- 复现命令使用测试目录的脚本，变量 binary、browser、out 分别指向候选、Chromium 和新报告目录，NODE_PATH 指向含 playwright-core 的依赖目录。

```bash
python3 -Bu tests/enterprise-proxy-limit-e2e.py --binary "$binary"
SAG_ENTERPRISE_HTTP_CONNECTION_LIMIT=96 systemd-run --user --scope -p MemoryMax=8G -p MemorySwapMax=0 taskset -c 0-3 python3 -Bu tests/enterprise-p0-matrix.py --proxy-only --binary "$binary" --output "$out" --local-browser "$browser" --listen-ip 127.0.0.1
```
