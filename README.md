<p align="center"><img src="assets/branding/super-sag-icon.svg" alt="Super-SAG 标志" width="96" /></p>

<h1 align="center">Super-SAG</h1>

<p align="center"><strong>让企业知识，成为人和 AI 都能使用的能力。</strong></p>
<p align="center">以本地优先的方式，打造面向企业知识管理的知识库。</p>
<p align="center">简体中文 · <a href="README-EN.md">English</a></p>
<p align="center"><a href="#快速开始">快速开始</a> · <a href="docs-site/content/docs/index.mdx">产品文档</a> · <a href="https://github.com/CalmBuilder/Super-SAG/releases">版本发布</a> · <a href="https://github.com/CalmBuilder/Super-SAG/issues">问题反馈</a></p>

<p align="center"><img src="docs-site/public/images/product-chat-cn.png" alt="Super-SAG 根据资料回答问题并展示文档引用" width="960" /></p>
<p align="center"><sub>围绕资料提问，沿着引用回到原文核对。</sub></p>

## 让分散的资料，变成可用的知识

把文档、笔记、代码和在线来源接入同一知识库。人可以通过桌面或浏览器搜索、提问，手机也能直接访问网页端；应用和 Agent 可以通过 CLI、API 与 MCP 获取相关原文。

**接入资料 → 建立索引 → 查找证据 → 引用回答 → 接入 Agent**

## Super-SAG 的优势

**本地建库，无需向量化。** 添加文件夹即可建立本地全文索引，建库不调用大模型或 Embedding 模型；快速搜索无需模型密钥，文件变化后可增量更新索引。[了解索引与架构](docs-site/content/docs/architecture.mdx)

**跨文档寻找证据。** SAG2 从全文索引中召回候选，由配置的 Jev 决策服务判断证据相关性，并可根据已有片段中的词语继续扩展检索，帮助串联散落在不同文档里的信息。[了解 SAG2](docs-site/content/docs/sag2.mdx)

**回答可以回到原文。** 配置回答模型后，即可围绕知识库提问；回答引用可打开文档并定位相关片段，表格内容也可按支持的行引用进行核对。重要结论仍应结合原文判断。[了解问答](docs-site/content/docs/chat.mdx)

**多种资料汇聚在一起。** 支持索引文本、Markdown、代码、PDF、Office、表格、EPUB 和 CHM；可连接飞书、Notion、语雀、GitHub、GitLab 等来源，支持的连接可按计划同步。扫描件或复杂文档可能需要额外配置解析或 OCR。[了解数据源](docs-site/content/docs/data-sources.mdx)

**同一份知识，供人和 Agent 使用。** 桌面、CLI 和浏览器可以共享主机上的服务与索引；应用和 Agent 可通过 HTTP API 或 MCP 接入，并可按文件夹限制 API Key 的访问范围。CLI Skill 支持 Claude Code、Codex 和 OpenCode。[Agent 接入](docs-site/content/docs/agents.mdx) · [MCP 说明](docs-site/content/docs/mcp-guide.mdx)

## 快速开始

### 网页端与手机

在运行 Super-SAG 的主机上开启网页服务后，电脑、平板和手机均可使用浏览器访问，无需安装移动 App。已有桌面端时，在 **设置 → 远程服务** 开启 **网页服务**；无桌面的服务器可在[安装 CLI](docs-site/content/docs/development.mdx) 后运行：

```sh
super-sag api web access-code on
super-sag api web start --host 0.0.0.0 --port 24681
super-sag api status
super-sag api web code
```

在另一台设备上打开 `api status` 显示的**局域网地址**，按提示输入访问码。手机与主机需要网络互通；`127.0.0.1` 是当前设备自身，`0.0.0.0` 是监听地址，都不是手机要输入的服务器地址。局域网访问和开机自启等步骤见[网页服务指南](docs-site/content/docs/remote-access.mdx)。

首次使用可在网页上创建文件夹、上传资料，并等待索引。服务器上已有目录也可用 `super-sag add /实际目录` 接入。主机上的后台负责知识库并需保持运行，桌面窗口可以关闭。

<details>
<summary>从源码启动 Web 开发服务</summary>

安装 Node.js 和 Rust 后，在仓库根目录运行：

```sh
npm ci
./app.sh personal
./app.sh personal status
./app.sh personal code
```

开发服务默认监听 `0.0.0.0:8167`，请打开 `status` 显示的实际地址，不要将 `0.0.0.0` 作为浏览器地址。数据默认与桌面端隔离。[查看开发服务说明](docs-site/content/docs/remote-access.mdx)

</details>

### 桌面端

1. 前往[版本发布页](https://github.com/CalmBuilder/Super-SAG/releases)，选择可用的安装包。Windows x64 安装包未签名；macOS Apple Silicon / Intel 测试包使用临时签名且未经公证，具体说明见[下载安装](docs-site/content/docs/installation.mdx)。
2. 打开 Super-SAG，添加文件夹并等待索引，在「搜索」中查找资料并查看原文。
3. 需要深入检索时，配置 Jev 决策服务；需要问答时，再配置回答模型。提问后点击引用，核对相关原文。

[详细入门指南](docs-site/content/docs/quick-start.mdx) · [模型配置](docs-site/content/docs/models.mdx)

### 网页文件保存在哪里？

个人网页新建的文件夹和上传的文件保存在**服务端主机**的 `<应用数据目录>/web-library/` 下。例如，在网页创建“产品资料”并上传文件后，路径为 `<应用数据目录>/web-library/产品资料/工作规范.pdf`。可在 **设置 → 数据与隐私** 查看应用数据目录；使用默认 `./app.sh personal` 开发服务时，它位于仓库的 `.local/super-sag-web/`。企业模式按租户保存，详见[企业网页](docs-site/content/docs/enterprise-web.mdx)。

网页上传只写入网页创建的文件夹。同名文件不会直接覆盖；使用 `super-sag add` 接入的主机已有目录保留在原位置。[了解网页文件管理](docs-site/content/docs/remote-access.mdx)

## 部署与数据边界

- **当前交付范围**　发布版的网页服务使用个人模式和共享访问码。开发分支在同一个 Super-SAG 网页工作台中加入[企业模式](docs-site/content/docs/enterprise-web.mdx)，通过包含 Docling 的 Linux 企业部署包启动多租户网页。
- **控制访问范围：** 企业网页默认使用局域网 HTTPS，首次访问须信任内网 CA；个人网页的内置 HTTP 不加密，应在可信网络或受控的 HTTPS 反向代理后使用，并开启网页访问码。详见[企业网页](docs-site/content/docs/enterprise-web.mdx)和[个人网页服务](docs-site/content/docs/remote-access.mdx)。
- **了解数据流向：** 添加的本地文件保留在原位置，在线导入和网页上传会生成本地副本。快速搜索在本地处理；深入检索、问答及可选的云端解析会向所配置的服务发送所需数据。详见[数据与隐私](docs-site/content/docs/privacy.mdx)。

## 文档与开发

[下载安装](docs-site/content/docs/installation.mdx) · [搜索](docs-site/content/docs/search.mdx) · [CLI](docs-site/content/docs/cli.mdx) · [API](docs-site/content/docs/api-guide.mdx) · [架构](docs-site/content/docs/architecture.mdx) · [开发指南](docs-site/content/docs/development.mdx)

准备 Node.js 和 Rust 后，运行 `npm ci` 与 `npm run check`。独立 npm 包和本项目的签名更新通道尚未发布。欢迎阅读 [CONTRIBUTING.md](CONTRIBUTING.md) 参与贡献。

项目采用 [MIT 许可证](LICENSE)，第三方许可证保留在 `src-tauri/licenses/` 及相应依赖目录。
