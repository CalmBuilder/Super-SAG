<p align="center"><img src="assets/branding/super-sag-icon.svg" alt="Super-SAG" width="72" /></p>

<h1 align="center">Super-SAG</h1>

<p align="center"><strong>在自己的文件里搜索、提问，点开引用核对原文。</strong></p>
<p align="center">简体中文 · <a href="README-EN.md">English</a></p>
<p align="center"><a href="https://github.com/CalmBuilder/Super-SAG/releases?q=enterprise">企业版下载</a> · <a href="https://github.com/CalmBuilder/Super-SAG/releases/latest">个人版下载</a> · <a href="#操作演示">操作演示</a> · <a href="#快速开始">快速开始</a> · <a href="https://github.com/CalmBuilder/Super-SAG/issues">反馈</a></p>

Super-SAG 是一款供个人和团队使用的 AI 知识库。添加项目文件夹，就能搜索 PDF、Office 文档、表格、Markdown 和代码。**建索引和快速搜索无需模型密钥**。配置回答模型后，还可以跨文件提问，沿着引用回到具体段落。

| 使用场景 | 选择版本 | 安装入口 |
| --- | --- | --- |
| 团队共用资料，按部门和目录授权，交接项目资料 | **企业版** · Linux x86_64 部署，成员用浏览器访问 | [企业版发布列表](https://github.com/CalmBuilder/Super-SAG/releases?q=enterprise) |
| 在自己的电脑上整理和检索文件，保留原目录结构 | **个人版** · Windows x64、macOS Apple Silicon / Intel | [最新个人版](https://github.com/CalmBuilder/Super-SAG/releases/latest) |

## 操作演示

**发布会当天，媒体几点签到？从哪个门进？** 在企业版工作台搜索“媒体签到”，两份资料都有命中。切换周会纪要和执行手册，再对照手册里的日程表，就能确认时间和地点。

[![操作演示：搜索媒体签到，对照两份文件，定位到执行手册日程表中的 09:30 和 A 馆东门](docs-site/public/images/super-sag-search-preview.webp)](docs-site/public/videos/super-sag-search.mp4?raw=true)

[下载完整演示视频](docs-site/public/videos/super-sag-search.mp4?raw=true) · 约 25 秒 · 中英字幕 · 无声 · 使用虚构项目资料

## 快速开始

### 个人版

1. [下载安装包](https://github.com/CalmBuilder/Super-SAG/releases/latest)，打开应用并添加一个文件夹。已有原件留在原位置，后续修改可增量索引。
2. 进入**搜索**，输入文档里出现过的词，点击结果查看高亮原文。
3. 要用自然语言提问，在[模型设置](docs-site/content/docs/models.mdx)中配置回答模型。试着问“这次发布有哪些待办？请列出负责人并引用出处”。需要深入检索时可另配 Jev。

Windows 安装包未签名，macOS 测试包未公证。若 SAG Wiki 与 Super-SAG 的卸载入口指向同一个程序，请先看 [Windows 原位升级说明](docs-site/content/docs/installation.mdx)，避免误卸载。

需要跨设备访问时，可在**设置 → 远程服务**开启[个人网页](docs-site/content/docs/remote-access.mdx)。个人网页使用共享访问码，内置 HTTP 不加密。请在可信网络中使用，或配置 HTTPS 反向代理。

### 企业版

从[企业版发布列表](https://github.com/CalmBuilder/Super-SAG/releases?q=enterprise)选择一个正式版本。下载该版本 Linux x86_64 的所有 `*.tar.gz.part-*` 分卷和配套的 `*.bundle-info.json`、`*.SHA256SUMS`、`*.README.txt`。把这些文件放进同一个空目录，按随包说明校验并解压。GitHub 的 Source code 仅包含源码。

**首次部署**需要 OpenSSL 和可写的数据目录。进入解压目录，把示例 IP 换成服务器的局域网地址。

```sh
export SAG_ENTERPRISE_DATA_DIR=/srv/super-sag-enterprise
export SAG_ENTERPRISE_LAN_IP=192.168.1.20
./app.sh init --login admin --tenant 组织知识库
./app.sh start
./app.sh status
./app.sh certificate
```

按提示设置首位管理员口令，让访问设备信任内网证书，然后打开 `status` 显示的 HTTPS 地址。管理员可创建部门、添加成员并指定目录权限。

**升级已有实例**请先停服，用旧程序备份并校验，再按目标版本的说明迁移。不要对已有数据目录重复执行 `init`。[企业版部署与迁移指南](https://github.com/CalmBuilder/Super-SAG/blob/feature/enterprise-tenants/docs-site/content/docs/enterprise-web.mdx)

## 从原文到回答

![个人版工作台显示带引用的回答和对应原文](docs-site/public/images/product-chat-cn.png)

- **接入资料**　[文件与索引](docs-site/content/docs/files.mdx)介绍支持的格式和索引状态。个人版还可连接[飞书、Notion、语雀等数据源](docs-site/content/docs/data-sources.mdx)。
- **核对答案**　[快速搜索](docs-site/content/docs/search.mdx)直接查找文件内容。[问答](docs-site/content/docs/chat.mdx)可限定文件或目录，便于核实引用、日期和统计口径。
- **接入应用与 Agent**　可通过 [CLI](docs-site/content/docs/cli.mdx)、[API](docs-site/content/docs/api-guide.mdx) 或 [MCP](docs-site/content/docs/mcp-guide.mdx) 查询知识库。企业版按租户和授权范围控制资料访问。

企业网页上传的原件保存在企业服务器，个人网页上传的文件保存在主机。深入检索、问答和可选云端解析会把所需内容发送给配置的服务。接入前请查看[数据与隐私](docs-site/content/docs/privacy.mdx)。

## 文档与开发

[文档首页](docs-site/content/docs/index.mdx) · [快速入门](docs-site/content/docs/quick-start.mdx) · [Agent 接入](docs-site/content/docs/agents.mdx) · [开发指南](docs-site/content/docs/development.mdx) · [架构](docs-site/content/docs/architecture.mdx) · [贡献指南](CONTRIBUTING.md)

默认分支 `main` 提供个人版源码。[企业版源码](https://github.com/CalmBuilder/Super-SAG/tree/feature/enterprise-tenants)独立维护，正式版使用 `enterprise-v*` 标签。个人版开发环境准备好 Node.js 和 Rust 后，运行 `npm ci` 与 `npm run check`。

本项目采用 [MIT 许可证](LICENSE)。第三方许可证见 `src-tauri/licenses/` 及对应依赖目录。
