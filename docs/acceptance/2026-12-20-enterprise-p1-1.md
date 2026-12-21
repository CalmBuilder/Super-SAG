# P1-1 企业版会话与安全响应头

2026-12-20，按[实施计划 P1-1](../zh-CN/企业版演进实施计划.md#p1-1-安全响应头与会话管理按缺口收窄)及[冻结基线 D1](../zh-CN/企业版P0-P1实施基线.md)执行。feature/enterprise-tenants 起点 d632186011761587b38e9a273b615d7da364885c，含未提交修改。开发 CLI SHA-256 为 `02943e8be3ca825da4740c10e86bbe3f006f6ce07ec25216f7928fb51b47f7fd`。证据在主工作区 changelog/evidence/2026-12-20-enterprise-p11/，含 sources.sha256、构建日志和各项报告。

## 参考与实现

- 查阅主工作区 pros/WeKnora 的 91da83771，internal/application/service/user.go 第 829–895 行。沿用改密和重置后撤销全部登录的行为。本人列表与注销其他登录沿用本库已实现的 D1 接口，不另建令牌服务或设备表。
- 参照 Helmet 的 [HSTS](https://github.com/helmetjs/helmet/blob/main/middlewares/strict-transport-security/index.ts) 与 [nosniff](https://github.com/helmetjs/helmet/blob/main/middlewares/x-content-type-options/index.ts) 响应头处理。执行本库的范围规定，HSTS 仅 max-age=31536000，不加子域或 preload。直连 TLS 或与已配置 HTTPS 外部地址相符的代理 Host 才设置，保留 Host 和 Origin 检查。普通回环 HTTP 不采信转发头。
- 企业服务启动时读取 SAG_ENTERPRISE_SESSION_TTL_SECONDS。默认 43200，允许 900–43200 的十进制整数。启动器在重启前预检，直接 CLI 也校验。新会话写入和 Cookie 共用配置，重启不改存量到期时间。退出及改密清除 Cookie。个人版未改动。
- 企业静态资源补 Permissions-Policy，禁用相机、麦克风及定位权限，保留原 CSP、no-referrer 与 no-cache。统一企业响应 nosniff，未指定缓存策略的响应补 no-store。

## 已验证

| 测试与证据 | 结果 |
| --- | --- |
| enterprise-password-e2e.py，reissue.log | 默认、上下界和七种非法值通过。拒绝非法重启后旧登录仍可用。900 秒切回 43200 秒后原到期值不变。退出清 Cookie，撤销后返回 401 sign_in_required。改密、重置、重复注销、竞争重置与审计回滚通过 |
| enterprise-p1-headers.py，headers.json | 直连和反代各六类，HTML、脚本、JSON 成功及 401、下载、事件流逐项核对通过 |
| enterprise-proxy-limit-e2e.py，proxy.log | 直接 CLI 拒绝非法值，普通回环带 X-Forwarded-Proto 仍无 HSTS，连接饱和与恢复检查通过 |
| enterprise-p1-browser.cjs，ui4.log | Chromium 156.0.8078.4 在临时域名 sag.test 收到 HSTS。登录、上传、Markdown、Mermaid SVG、HTML、图片解码、字体加载和快搜通过，未观察到 CSP 违规。初次脚本抢在索引前打开文件，随后误等 HTML 编辑器返回按钮，最终按 Markdown 索引就绪和 HTML 预览退出分别处理 |
| enterprise-contracts-e2e.cjs，contract.log | 租户、目录、成员、撤权及在途问答检查通过 |
| real.py、before.json、after.json、real.log | 合成资料，真实 deepseek-v4.1-flash-1214 在浏览器答对 HT-348-92。原件摘要、引用、恢复后改密及重开同一会话通过，未记录 CSP 违规。只执行这一道功能题 |
| 证书与文档 | 测试实例模拟原 IP 变更，重新签发服务器证书，原 CA 和登录仍有效。中英文企业指南构建通过，每种语言 52 个链接及 13 个搜索词通过。无界面变化 |

## 未验收

本机域名用临时证书公钥固定，仅验证响应头，未验证受信任域名的浏览器 HSTS 记忆和自动升级。回环 CA 验证不覆盖真实局域网电脑、手机直连、系统 CA 信任和证书更新。上述设备验收待补。未将 3ae8145a 的 D4 六项或并发成绩转记给当前候选，未发布。

## Windows 与 iPad 补测

2026-12-20，沿用 02943e8b 隔离实例，记录在相邻证据目录 2026-12-20-enterprise-p12/。Windows 临时 SSH 与默认端口超时，经宿主机发起专用浏览器工作端。Windows 浏览器 159.0.8154.108 通过 VMware 网段直连 HTTPS。Node 以测试 CA 校验地址和证书链，浏览器仅对该次已验证的公钥放行，检查 HSTS 响应头、登录与会话。旧证书登录成功，换证后首次立即访问报 certificate is not yet valid。新证书从 13:24:15 UTC 生效，Windows 13:25:10 UTC 保持校验重试成功。两次证书指纹不同，均与服务端记录相符，见 windows.json。未测量两机时钟偏差，未改动 Windows 系统根证书，未确认系统证书库的默认信任。

USB iPad 重新连接后配对成功，已通过 Safari 远程自动化建立独立测试会话。访问 VMware NAT 地址时 HTTPS 和普通测试页均超时，普通测试页未收到请求。USB 控制通道与局域网访问分别记录，不能以配对成功判定 iPad 登录通过。
