# 企业版 0.1.4 发布记录

2026-12-21，[正式发布页](https://github.com/CalmBuilder/Super-SAG/releases/tag/enterprise-v0.1.4)提供 Linux x86_64 安装包、组件清单、校验文件和安装说明。沿用[本次验收范围](2026-12-21-enterprise-014-scope.md)，不改变 F1.1 完整验收标准。

## 交付身份

- `enterprise-v0.1.4` 指向 `ec991c0b2764123aea06327173718c4d58195d55`，源码树为 `3cb5bdf8eb2ca189f393e015b0e0da0a6fc1c7fb`。发布后更新下载入口的文档提交不移动这个标签。
- `super-sag-enterprise-v0.1.4-linux-x86_64.tar.gz.part-0000` 共 1,219,474,973 字节，SHA-256 为 `3f54c604b0f712a8435ae571bc3ce31ef7f5a9dfa5862ef435f640c082f48669`。本地解压后逐文件比对一致，GitHub 四个附件的大小和 SHA-256 与本地一致。
- 重新编译的发行程序 SHA-256 为 `93ef127829f0f7fa106b20a18bed1de78919c3c5fbc7a66d7f2498281789784a`。[前一候选](2026-12-21-enterprise-rc2.md)与本版的代码差异限于测试与验收记录，部署清单仅源码提交号变化。安装包摘要以本页为准。

## 本次核验

1. 从 0.1.3 正式包创建隔离租户，登录并上传后停服。核对离线快照、接管、备份和验包，连续两次执行迁移，控制库为版本 2 且保持停服。启动后核对原证书、账号、租户、搜索命中、文件编号、修订和下载原文，全部相符。
2. 用发行程序执行 `scripts/check-enterprise.py`。传输、诊断、接入保护、程序接口、折叠、响应头和运维七组检查均通过。
3. 用发行包重新核对此前 Chromium 和真实 `deepseek-v4.1-flash-1214` 的答复、引用、原文件、权限及历史记录。核对了全部 6 个用例，5 个会话可重开。撤权拒绝用例没有模型请求或新历史。此次复核复用同一程序的真实回执，未追加模型调用。
4. 在隔离部署包上对 `tests/enterprise-quick-conversion-e2e.py` 追加正文标记和文件编号核对。并发导入 8 对 TXT 和带文字层的 PDF，三路对已有资料的快搜分别命中 127、125、126 次。转换完成后，8 份 PDF 的独立正文标记均命中对应文件。原 A2.3 记录保留，不据此推断其他版式的表现。
5. 使用修正后的判定程序复查[本地回放](2026-12-21-enterprise-incident-replay.md)的 17,078 次请求及 600 秒恢复段，核对请求、会话、时延和来源。原异常退出、首字超时未复现，根因仍未确认。本轮没有追加 Windows 压测。

双机全矩阵、相对性能、各档在途撤权、完整控制库计时、资源名额归还和移动设备仍有未验证项，详见[交付复审](2026-12-21-enterprise-joint-review.md)。

## Enterprise 0.1.4 release checks

The Linux x86_64 release passed an isolated upgrade from 0.1.3 and seven local test groups. We rechecked six real-model browser cases against the identical executable and components, including citations, five reopened conversations and denied access. All eight synthetic text-layer PDFs matched their original file IDs after conversion. This sample leaves other layouts unverified.

The full two-host workload matrix remains open. The earlier diagnostic crash and first-token delay did not recur in the local replay. Their causes remain unresolved. See the [release scope](2026-12-21-enterprise-014-scope.md) for the remaining checks.
