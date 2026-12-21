# 企业版 0.1.4 发布验收范围

2026-12-21。项目负责人本轮授权在剩余项目再复核一次、没有新增明确阻断故障时交付企业版 0.1.4。对本轮无法验证的项目保留记录，不作为本版本发布的前置条件。此决定只适用于本次发版，不修改 [F1.1 基线](../zh-CN/企业版P0-P1实施基线.md)或[实施计划](../zh-CN/企业版演进实施计划.md)的通用要求，不宣布 P0/P1 联合验收完成。

- [原异常与时延复审](2026-12-21-enterprise-joint-review.md)保留诊断程序的 SIGTRAP 和旧构建首字 1022 ms 记录。原程序、同一请求时序在本机完整回放，未复现，尚不能断定根因。合成模型的负载结果不代表真实模型的响应时间。
- 本轮不再追加 Windows 压测。未完成的独立负载机直连与代理多档三轮、同条件相对性能、各档在途撤权、全部控制库读写与持锁、资源名额归还、部分转换后快搜和移动设备验收均保留原状态。不承诺生产并发容量或完整覆盖所有 PDF。
- 对待发包复核来源、安装和升级证据、浏览器真实模型回答与原文、历史重开、权限与隔离、接入保护、程序接口和运维检查。测试资料与密钥不进入发布包。候选源码和产物绑定以正式发布清单为准。新的明确失败须先排查处置。

## Enterprise 0.1.4 release scope

The project owner authorized a final targeted review and a release-specific exception for checks that remain unavailable, provided no new blocking failure is confirmed. This decision leaves [F1.1](../en/enterprise-p0-p1-baseline.md) unchanged. It does not certify full P0/P1 acceptance or production capacity.

The historical diagnostic crash and first-token delay did not recur in a local replay. Their causes remain open. The full multi-host matrix, relative performance, revocation at every tier, complete control database timing, resource recovery, some converted PDF searches and mobile testing remain outside the verified scope of this release.
