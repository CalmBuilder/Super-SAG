# P1-2 企业版新装与组件更新

按[实施计划 P1-2](../zh-CN/企业版演进实施计划.md#p1-2-源码部署与企业版文档体验)执行。工作树 feature/enterprise-tenants 起点 d632186011761587b38e9a273b615d7da364885c，含未提交改动。2026-12-20，Linux x86_64。主工作区本地证据在 changelog/evidence/2026-12-20-enterprise-p12/。

## 改动边界

README.md、README-EN.md 与中英文企业指南分别说明个人版 main、企业源码与正式包。企业源码先 npm ci 和 ./app.sh build，再在目标架构构建完整组件或设置 SAG_ENTERPRISE_DOCLING_BUNDLE。新实例有组件后才 init。发布包固定使用随包目录，源码显式路径优先于本地目录。相对路径以调用目录为基准。已有实例先停服和校验备份，按需显式导入。

app.sh 和 scripts/enterprise-launcher.py 区分 CLI 缺失、组件缺失、初始化中断、已有实例和组件不匹配。缺少组件保留非零退出，重启时先检查组件是否存在。中断时按原参数续办，维护身份检查与原 CLI 组件清单、运行探测保持生效。未新增数据库结构、自动组件更新或在线下载源。

## 实测

- 从仓库的 enterprise-v0.1.3 发布页获取 Linux x86_64 的四个文件。SHA256SUMS 核对分卷及部署信息通过，分卷 SHA-256 为 `7cc452be06b6a27e7514365aa49a45a167fe1148415358956bd03ef82eb043a1`。解压后校验正式 CLI 和组件清单。正式包是 0.1.3，未修改其内容。
- 独立目录复制当前工作树源码，执行 npm ci 和 ./app.sh build，使用既有 Cargo 依赖缓存。开发 CLI development-f276a44ec45fc78e，SHA-256 为 `fa9305726dba027f0a4e74aab0073a7af1408cf9abce75da0384d40bee9abf92`。源码选择现成组件路径，使用已校验发布包的 Docling 2.140.0-documents.1。未重新联网构建识别模型。
- 正式包及源码各用中英文示例租户从空数据目录安装，四次均验证真实 Docling 激活、启动、状态、CA、HTTPS 管理员登录、正确租户及停服。脚本用标准输入设置随机口令，回环隔离。见 verify-release.log、build.log、real-install.log。
- tests/enterprise-deployment-paths.py 用合成组件验证两种布局、缺失时拒绝、路径优先级、中断续办保留租户 ID、重启前拒绝缺件、异版拒绝和显式更新。初次脚本在组件内留下额外文件，清单校验正确拒绝。把测试暂存文件移出组件后两种布局通过。四次新装之后另修正已有实例误用 init 且缺件时的提示，复测见 paths-final.log。
- update.py 在隔离源码副本模拟组件清单无效导致的初始化中断，原参数恢复后核对租户。以合成探测组件启动，停止服务，生成归档并 verify-backup。更换至正式包真实组件时拒绝自动替换，显式 import-docling 后重新启动成功，原租户 ID 不变。见 update.log。
- 用该开发 CLI 和合成组件做真实 DeepSeek Flash 1214 浏览器单题，核对答案、原件摘要、引用、停服备份和恢复后重开历史。见 real-qa.log、before.json、after.json。未复跑 D4 六项或联合并发。
- npm --prefix docs-site run build 成功。中文、英文各验证 54 个站内链接和 15 个搜索词。无界面或截图变更。未对生产实例执行任何命令，未提交、推送或发布。

最终补测 enterprise-launcher-e2e.py 通过 Chromium 登录、系统管理、CLI 登录、上传索引、64/96 连接上限、无效重启保护与旧进程身份检查。该套使用合成组件和模拟问答，真实组件和真实模型结果见上方独立测试。证据见 launcher.log。
