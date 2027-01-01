<p align="center"><img src="assets/branding/super-sag-icon.svg" alt="Super-SAG 标志" width="88" /></p>

<h1 align="center">Super-SAG</h1>

<p align="center"><strong>企业级 AI 知识库，兼顾团队协作与个人使用</strong></p>
<p align="center">汇集资料 · 查找证据 · 引用问答 · 连接 Agent</p>
<p align="center">简体中文 · <a href="README-EN.md">English</a></p>
<p align="center"><a href="#选择版本">版本</a> · <a href="#核心能力">能力</a> · <a href="#快速开始">快速开始</a> · <a href="docs-site/content/docs/index.mdx">文档</a> · <a href="https://github.com/CalmBuilder/Super-SAG/issues">反馈</a></p>

## 选择版本

**企业版 · 团队协作**<br />
通过浏览器管理成员和目录权限，办理岗位交接，审批跨部门只读共享。<br />
[下载企业版 0.1.12 · Linux x86_64](https://github.com/CalmBuilder/Super-SAG/releases/tag/enterprise-v0.1.12)

**个人版 · 自主使用**<br />
整理个人资料，使用桌面应用或个人网页；桌面应用无需登录企业服务。<br />
[下载最新个人版 · Windows / macOS](https://github.com/CalmBuilder/Super-SAG/releases/latest)

企业版和个人版采用同一工作台与底层能力，分别部署和使用。仓库默认 `main` 分支是个人版源码；企业版源码位于 `feature/enterprise-tenants` 分支，正式版使用独立的 `enterprise-v*` 标签。

<p align="center"><img src="docs-site/public/images/product-chat-cn.png" alt="Super-SAG 工作台根据资料回答问题，并展示原文引用" width="960" /></p>
<p align="center"><sub>个人版工作台示例；企业网页沿用同一工作台。</sub></p>

## 核心能力

**为团队管理知识。** 企业版提供系统管理员、租户与成员管理，支持目录权限及租户资料隔离。企业服务器统一提供 Docling 文档解析组件，不需要为每个租户部署一份。[企业版说明](docs-site/content/docs/enterprise-web.mdx)

**多格式资料，一次建库。** 索引文本、Markdown、代码、PDF、Office、表格、EPUB 和 CHM 等资料。建库无需调用大模型或 Embedding 模型；文件变化后可增量更新。企业版默认索引 Excel 隐藏行，可在设置中调整。[文件与索引](docs-site/content/docs/files.mdx)

**从检索走到可核对的回答。** 快速搜索无需模型密钥。配置 Jev 后可使用 SAG2 深入检索；配置回答模型后可围绕资料提问，并通过引用回到原文核对。Jev 是可选能力。[搜索](docs-site/content/docs/search.mdx) · [问答](docs-site/content/docs/chat.mdx)

**让人和 Agent 使用同一份知识。** 桌面、网页和 CLI 提供不同入口；应用与 Agent 可通过 API 或 MCP 访问获授权的资料。企业 API/MCP 的访问范围受成员与目录权限约束。[Agent 接入](docs-site/content/docs/agents.mdx) · [MCP 说明](docs-site/content/docs/mcp-guide.mdx)

**按需连接在线来源。** 个人版可配置飞书、Notion、语雀、GitHub、GitLab 等数据源。企业版在线数据源仍在逐项联调，飞书和 Lark 暂不开放；内网 API 访问默认关闭，由系统管理员统一控制。[数据源](docs-site/content/docs/data-sources.mdx) · [企业版数据源](docs-site/content/docs/enterprise-web.mdx)

## 快速开始

### 企业版：在 Linux 服务器部署

**升级现有实例**　0.1.12 使用控制库版本 7。先停服，用旧程序备份并验包，再按[迁移说明](docs-site/content/docs/enterprise-web.mdx)用新程序执行 `./app.sh migrate`。

**首次安装**

1. 打开[企业版 0.1.12 发布页](https://github.com/CalmBuilder/Super-SAG/releases/tag/enterprise-v0.1.12)，下载 Linux x86_64 的安装包、`bundle-info.json`、`SHA256SUMS` 和 `README.txt` 到同一空目录。
2. 本版的 `.tar.gz.part-0000` **就是完整安装包，只有这一个分卷**；GitHub 列出的 Source code 是源码快照。按发布页的 README 校验、解压后进入目录。
3. 确保服务器安装了 OpenSSL，数据目录对运行服务的账号可写，并将示例 IP 换成服务器实际的局域网 IPv4：

```sh
export SAG_ENTERPRISE_DATA_DIR=/srv/super-sag-enterprise
export SAG_ENTERPRISE_LAN_IP=192.168.1.20
./app.sh init --login admin --tenant 组织知识库
./app.sh start
./app.sh status
./app.sh certificate
```

初始化时设置首个系统管理员的口令。使用 `status` 显示的 HTTPS 地址访问；电脑或手机需要能连接服务器，并信任 `certificate` 显示的内网 CA。服务器首次启动会安装随包提供的共享 Docling 组件。

[企业版部署、管理与备份](docs-site/content/docs/enterprise-web.mdx) · [发布说明](https://github.com/CalmBuilder/Super-SAG/releases/tag/enterprise-v0.1.12)

### 从企业版源码部署

请在干净的 `feature/enterprise-tenants` 工作树操作。`main` 是个人版。准备 Node.js、Rust、Python 3、OpenSSL 和 uv，在目标架构的 Linux 上从仓库根目录执行以下命令。

```sh
npm ci
./app.sh build
python3 scripts/build-docling-linux.py --output enterprise-components/docling
```

已有同架构的完整离线组件时，把最后一条命令换成 `export SAG_ENTERPRISE_DOCLING_BUNDLE=/绝对路径/组件目录`，目录内须有 `manifest.json`。新实例接着按上方示例设置环境变量、初始化并启动。初始化中断时使用原数据目录、账号、口令和租户参数续办。已有实例不重复初始化，需要[更新组件](docs-site/content/docs/enterprise-web.mdx)时先停服、备份并校验。

### 个人版：桌面与网页

1. 从[最新个人版发布页](https://github.com/CalmBuilder/Super-SAG/releases/latest)下载 Windows 或 macOS 安装包。Windows x64 安装包未签名；macOS Apple Silicon / Intel 包为未公证的测试包，使用前请查看[安装说明](docs-site/content/docs/installation.mdx)。
2. 打开应用，添加文件夹并等待索引；快速搜索无需模型密钥。需要问答时，在设置中配置回答模型。
3. 需要从电脑或手机访问个人网页时，在 **设置 → 远程服务** 开启网页服务，并在浏览器输入主机实际地址与访问码。手机和主机需要网络互通。

无桌面的主机也可从源码构建 CLI，再按个人网页服务指南启动。个人网页使用共享访问码，内置 HTTP 不提供 TLS；跨设备访问应放在可信网络或受控 HTTPS 反向代理后。[个人网页服务指南](docs-site/content/docs/remote-access.mdx) · [模型配置](docs-site/content/docs/models.mdx)

## 数据与权限

- **企业版：** 网页创建的项目和上传原件保存在服务器 `<企业数据目录>/tenants/<租户 ID>/web-library/` 下；租户数据和索引按租户分开。成员能访问的资料由当前租户和目录授权共同决定。
- **个人版：** 个人网页创建的文件夹和上传原件保存在主机的 `<应用数据目录>/web-library/` 下；添加的已有文件夹保留在原位置。个人网页的访问码由使用者共享，API Key 的目录范围不等于网页用户权限。
- **模型与隐私：** 快速搜索无需网络模型；深入检索、问答及可选云端解析会向你配置的服务发送所需数据。重要结论，尤其是统计结果，应结合原文核对。[数据与隐私](docs-site/content/docs/privacy.mdx)

## 文档与开发

[快速入门](docs-site/content/docs/quick-start.mdx) · [企业版](docs-site/content/docs/enterprise-web.mdx) · [CLI](docs-site/content/docs/cli.mdx) · [API](docs-site/content/docs/api-guide.mdx) · [架构](docs-site/content/docs/architecture.mdx) · [开发指南](docs-site/content/docs/development.mdx)

准备 Node.js 和 Rust 后，可运行 `npm ci` 与 `npm run check`。独立 npm 包和项目的签名更新通道尚未发布。欢迎阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 参与贡献。

项目采用 [MIT 许可证](LICENSE)，第三方许可证保留在 `src-tauri/licenses/` 及相应依赖目录。
