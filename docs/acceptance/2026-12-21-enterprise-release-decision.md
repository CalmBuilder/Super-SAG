# 企业版 0.1.4 试用后发布复核

2026-12-21，按[实施计划](../zh-CN/企业版演进实施计划.md)第 8、9、10、11、12 节及[实施基线 F1.1](../zh-CN/企业版P0-P1实施基线.md)复核。**保持独立试用，暂缓本批产品提交、推送及 Release。** 本次复查现有证据，未新增压测或模型调用。

## 方案与代码

- 抽查未见偏离 P0/P1 主线。按 §8.1 授权转段允许保留 P0-0 不达标记录，联合验收仍需通过适用必过档。口令、审计、停服维护和租户隔离已有专项。登录保护沿用冻结的账号级策略，未引入临时口令。按账号计数和认证并发名额见 core/src/enterprise/control/attempts.rs，撤销会话及凭证见 passwords.rs。租户计量、附件和程序接口见 core/src/http_api/enterprise/admission.rs、program.rs。限流生效前的连接饱和仍需单独评估。
- WeKnora 参考位置由 P0-1 至 P0-3 记录追溯至 91da837714736d80502eaf963d036bc5e89939a4。P0-4 对照 restic v0.17.3，P1-3 对照 systemd 255。发现[原 P1-1 记录](2026-12-20-enterprise-p1-1.md)仅链接 Helmet 的 main 分支。本次独立检出 Helmet v8.1.0（57e1b394ea47612457afdf330c3dae6e22577d4f），核对 [HSTS 指令生成](https://github.com/helmetjs/helmet/blob/57e1b394ea47612457afdf330c3dae6e22577d4f/middlewares/strict-transport-security/index.ts#L37-L60)及 [nosniff](https://github.com/helmetjs/helmet/blob/57e1b394ea47612457afdf330c3dae6e22577d4f/middlewares/x-content-type-options/index.ts#L9)。本库 enterprise.rs 第 330–334 行按 HTTPS 条件设置一年有效期，不启用子域及预加载。该版本用于今日复核，原查阅版本未知。

## 验收证据

- [第二候选](2026-12-21-enterprise-rc2.md)七组自动化、升级、D4 六题复核通过。真实模型五题可重开，拒绝题无模型调用。保留 D4 检查器原始误报及修正依据。[独立试用](2026-12-21-enterprise-trial.md)补充 Windows 登录页、隔离域名 HSTS 和本地专项。100 账号同秒登录仅 2 个成功，98 个返回 429，按 A2.5 单列探测。
- A2.6 阻断。发行程序基准段 1394/1394，缺控制库计时。独立计时程序恢复段收到 SIGTRAP，仅 3953/13940。第 550 秒无有效首字，不能关闭原 1022 ms 问题。[本机短时诊断](2026-12-21-enterprise-crash.md)8017/8017，恢复仅 210 秒，1.25 倍档末有在途请求，提前降载，all_met=false。诊断程序异常不能直接归因到发行程序。
- 取证缺口。tests/enterprise-p0-idle-e2e.py 预检要求计时构建，补丁仅存在本地证据 close/timing.patch。tests/enterprise-p0-mixed.cjs 第 375–392、410 行规定遇在途请求提前降载后不能确认极限。应先让隔离构建和计时验证可复现，核对为何在途请求阻断逐级加压，保留原失败和恢复判定。仍缺适用双路径、三轮、相对性能及分档撤权证据。不得用一轮试用替代 F1.1。

## Git 与产物

审核开始时本地与远端 feature/enterprise-tenants 同为 d632186011761587b38e9a273b615d7da364885c，60 项修改、88 个未跟踪文件，暂存区为空。远端最新企业正式版 enterprise-v0.1.3。未发现 enterprise-v0.1.4 标签或已发布版本。

独立检出并核对 rc2/source.bundle 的提交、树及父提交。候选 ae6f04b66faf0e6864d8ea569143e724cfae58a5 共 1415 条路径，审核前工作树 1418 条，四项修改和三项新增均属测试及验收记录，产品文件及模式一致。复算分卷及清单 SHA-256 通过，运行程序与候选摘要相同。新增审核记录和路径脱敏另计。

scripts/package-enterprise-release.py 第 65 行要求产物清单与干净源码提交相同。后续若重建提交产生不同 SHA，必须重新绑定并核验产物。验收通过后再逐项核对包括未跟踪文件在内的提交范围，按中文提交、推送、核对标签及附件、正式发布的顺序执行。
