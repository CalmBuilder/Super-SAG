<p align="center"><img src="assets/branding/super-sag-icon.svg" alt="Super-SAG logo" width="88" /></p>

<h1 align="center">Super-SAG</h1>

<p align="center"><strong>An enterprise AI knowledge base for teams and individuals</strong></p>
<p align="center">Bring sources together · Find evidence · Ask with citations · Connect agents</p>
<p align="center"><a href="README.md">简体中文</a> · English</p>
<p align="center"><a href="#choose-an-edition">Editions</a> · <a href="#capabilities">Capabilities</a> · <a href="#get-started">Get started</a> · <a href="docs-site/content/docs/index.en.mdx">Docs</a> · <a href="https://github.com/CalmBuilder/Super-SAG/issues">Feedback</a></p>

## Choose an edition

**Enterprise · Team knowledge**<br />
Manage members and folder permissions, transfer responsibilities and share read-only knowledge across departments from a browser.<br />
[Download Enterprise 0.1.10 · Linux x86_64](https://github.com/CalmBuilder/Super-SAG/releases/tag/enterprise-v0.1.10)

**Personal · Independent use**<br />
Organize files in the desktop or personal web app; desktop use does not require an enterprise login.<br />
[Download the latest personal edition · Windows / macOS](https://github.com/CalmBuilder/Super-SAG/releases/latest)

Both editions use the same workspace and underlying capabilities, with separate deployments. The repository's default `main` branch contains the personal source; enterprise source lives on `feature/enterprise-tenants`, with independent `enterprise-v*` release tags.

<p align="center"><img src="docs-site/public/images/product-chat-en.png" alt="The Super-SAG workspace answering a question with source citations" width="960" /></p>
<p align="center"><sub>Personal workspace example; the enterprise web app uses the same workspace.</sub></p>

## Capabilities

**Manage knowledge across teams.** The enterprise edition provides system administrators, tenants, members, folder permissions and tenant data isolation. One shared Docling document component runs on the server for all tenants. [Enterprise guide](docs-site/content/docs/enterprise-web.en.mdx)

**Index different kinds of files.** Bring together text, Markdown, code, PDF, Office files, spreadsheets, EPUB and CHM. Indexing requires neither an LLM nor an embedding model, and file changes can be indexed incrementally. The enterprise edition indexes hidden Excel rows by default; this can be changed in settings. [Files and indexing](docs-site/content/docs/files.en.mdx)

**Move from search to checkable answers.** Quick search needs no model key. Configure Jev for SAG2 deep search; configure an answer model for questions with citations back to source documents. Jev is optional. [Search](docs-site/content/docs/search.en.mdx) · [Q&A](docs-site/content/docs/chat.en.mdx)

**Let people and agents use the same knowledge.** Use the desktop, web or CLI; applications and agents can access authorized material through the API or MCP. Enterprise API/MCP access is limited by member and folder permissions. [Agent integration](docs-site/content/docs/agents.en.mdx) · [MCP guide](docs-site/content/docs/mcp-guide.en.mdx)

**Connect online sources as needed.** The personal edition can configure sources such as Feishu, Notion, Yuque, GitHub and GitLab. Enterprise online sources are still being integrated individually; Feishu and Lark are not yet available, and internal API access is disabled by default under system administrator control. [Data sources](docs-site/content/docs/data-sources.en.mdx) · [Enterprise data sources](docs-site/content/docs/enterprise-web.en.mdx)

## Get started

### Enterprise: deploy on a Linux server

**Upgrading from 0.1.5?** Stop the service, back up with the old version and verify the archive. Point the new version at the same data directory, run `./app.sh migrate` and then `./app.sh start`. Keep the old program and backup together for rollback. The old program cannot open control schema version 6.

**New installation**

1. Open the [Enterprise 0.1.10 release](https://github.com/CalmBuilder/Super-SAG/releases/tag/enterprise-v0.1.10). Download the Linux x86_64 archive, `bundle-info.json`, `SHA256SUMS` and `README.txt` into the same empty directory.
2. This release has **one archive file**: `.tar.gz.part-0000` is the complete package. The GitHub Source code assets are source snapshots. Follow the release README to verify and extract the archive.
3. Ensure OpenSSL is installed, the data directory is writable by the service account, and the example IP is replaced with the server's LAN IPv4 address:

```sh
export SAG_ENTERPRISE_DATA_DIR=/srv/super-sag-enterprise
export SAG_ENTERPRISE_LAN_IP=192.168.1.20
./app.sh init --login admin --tenant Workspace
./app.sh start
./app.sh status
./app.sh certificate
```

Set the first system administrator's password during initialization. Open the HTTPS address shown by `status`; a computer or phone must be able to reach the server and trust the local CA shown by `certificate`. The server installs the bundled shared Docling component on first start.

[Enterprise deployment, administration and backup](docs-site/content/docs/enterprise-web.en.mdx) · [Release notes](https://github.com/CalmBuilder/Super-SAG/releases/tag/enterprise-v0.1.10)

### Deploy from enterprise source

Use a clean checkout of `feature/enterprise-tenants`. The default `main` branch builds the personal edition. On the target Linux architecture, install Node.js, Rust, Python 3, OpenSSL and uv. Run these commands in the repository root.

```sh
npm ci
./app.sh build
python3 scripts/build-docling-linux.py --output enterprise-components/docling
```

If you have a complete matching offline component, replace the last command with `export SAG_ENTERPRISE_DOCLING_BUNDLE=/absolute/path/to/component`. The directory must contain `manifest.json`. For a new instance, continue with the environment variables and initialization above. If initialization was interrupted, use the same data directory, account, password and tenant arguments to resume. For an existing instance, stop the service and verify a backup before any explicit [component update](docs-site/content/docs/enterprise-web.en.mdx). Do not repeat initialization.

### Personal: desktop and web

1. Download the Windows or macOS installer from the [latest personal release](https://github.com/CalmBuilder/Super-SAG/releases/latest). Windows x64 installers are unsigned; macOS Apple Silicon and Intel packages are test builds without notarization. Read the [installation guide](docs-site/content/docs/installation.en.mdx) first.
2. Open the app, add a folder and wait for indexing. Quick search needs no model key; configure an answer model in settings for Q&A.
3. To use the personal web app from a computer or phone, enable **Settings → Remote services → Web service**, then open the host's actual address and enter its access code. The device and host must be able to reach each other.

On a host without a desktop, build the CLI from source and follow the personal web guide to start it. The personal web app uses a shared access code and its built-in HTTP is not encrypted. Use a trusted network or a controlled HTTPS reverse proxy for access from other devices. [Personal web guide](docs-site/content/docs/remote-access.en.mdx) · [Model setup](docs-site/content/docs/models.en.mdx)

## Data and permissions

- **Enterprise:** projects and originals uploaded through the web live on the server under `<enterprise-data-directory>/tenants/<tenant-id>/web-library/`; tenant data and indexes are separate. The selected tenant and folder permissions determine what a member can access.
- **Personal:** folders and originals created through the personal web app live under `<application-data-directory>/web-library/` on the host; existing folders added to the knowledge base remain in place. The web access code is shared, and API key folder scopes do not provide per-user web permissions.
- **Models and privacy:** quick search needs no network model. Deep search, Q&A and optional cloud parsing send the required data to the services you configure. Check important conclusions, especially counts, against the source. [Data and privacy](docs-site/content/docs/privacy.en.mdx)

## Documentation and development

[Quick start](docs-site/content/docs/quick-start.en.mdx) · [Enterprise](docs-site/content/docs/enterprise-web.en.mdx) · [CLI](docs-site/content/docs/cli.en.mdx) · [API](docs-site/content/docs/api-guide.en.mdx) · [Architecture](docs-site/content/docs/architecture.en.mdx) · [Development](docs-site/content/docs/development.en.mdx)

With Node.js and Rust installed, run `npm ci` and `npm run check` for development. A standalone npm package and an independent signed update channel have not been published. See [CONTRIBUTING.md](CONTRIBUTING.md) to contribute.

Super-SAG is distributed under the [MIT License](LICENSE). Third-party licenses are retained in `src-tauri/licenses/` and the relevant dependency directories.
