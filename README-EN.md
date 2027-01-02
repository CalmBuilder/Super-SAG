<p align="center"><img src="assets/branding/super-sag-icon.svg" alt="Super-SAG" width="72" /></p>

<h1 align="center">Super-SAG</h1>

<p align="center"><strong>Search your files, ask questions and check the original passages behind each answer.</strong></p>
<p align="center"><a href="README.md">简体中文</a> · English</p>
<p align="center"><a href="https://github.com/CalmBuilder/Super-SAG/releases?q=enterprise">Enterprise releases</a> · <a href="https://github.com/CalmBuilder/Super-SAG/releases/latest">Personal download</a> · <a href="#demo">Demo</a> · <a href="#quick-start">Quick start</a> · <a href="https://github.com/CalmBuilder/Super-SAG/issues">Feedback</a></p>

Super-SAG is an AI knowledge base for individuals and teams. Add a project folder to search PDFs, Office documents, spreadsheets, Markdown and source code. **Indexing and quick search work without a model key.** Configure an answer model to ask questions across files and open the passages cited in a reply.

| What you need | Edition | Download |
| --- | --- | --- |
| Share documents, manage folder access by department and hand work over to a colleague | **Enterprise** · Linux x86_64 server, browser access | [Enterprise releases](https://github.com/CalmBuilder/Super-SAG/releases?q=enterprise) |
| Search your own files and keep your existing folder structure | **Personal** · Windows x64, macOS Apple Silicon or Intel | [Latest personal release](https://github.com/CalmBuilder/Super-SAG/releases/latest) |

## Demo

**When and where should the press check in?** A search for “媒体签到” (press check-in) finds two files in the enterprise workspace. Compare the meeting notes with the event handbook, then open the schedule to verify the time and entrance.

[![Search two project files and verify the 9:30 AM check-in at the east entrance of Hall A](docs-site/public/images/super-sag-search-preview.webp)](docs-site/public/videos/super-sag-search.mp4?raw=true)

[Download the full video](docs-site/public/videos/super-sag-search.mp4?raw=true) · 25 seconds · English and Chinese captions · Silent recording with fictional project files

## Quick start

### Personal

1. [Download the installer](https://github.com/CalmBuilder/Super-SAG/releases/latest), open the app and add a folder. Originals stay in place. Super-SAG can index changes incrementally.
2. Open **Search** and enter a phrase from a document. Select a result to see the matching text in context.
3. Configure an answer model in [model settings](docs-site/content/docs/models.en.mdx). Try asking “What tasks are still open for the launch? List their owners and cite your sources.” Add Jev if you need deeper retrieval.

The Windows installer is unsigned. The macOS test builds are not notarized. If SAG Wiki and Super-SAG share the same uninstaller, follow the [Windows in-place upgrade instructions](docs-site/content/docs/installation.en.mdx) before using either uninstall entry.

To work across devices, enable the [personal web app](docs-site/content/docs/remote-access.en.mdx) under **Settings → Remote services**. It uses a shared access code and serves plain HTTP. Use a trusted network or an HTTPS reverse proxy.

### Enterprise

Choose a stable version from [Enterprise releases](https://github.com/CalmBuilder/Super-SAG/releases?q=enterprise). For that Linux x86_64 release, put every `*.tar.gz.part-*` file and the matching `*.bundle-info.json`, `*.SHA256SUMS` and `*.README.txt` files in one empty directory. Verify and extract the bundle as described in its README. GitHub’s Source code archives contain only the source tree.

**For a new instance**, install OpenSSL and provide a writable data directory. Run the following commands from the extracted folder, replacing the example IP with the server’s LAN address.

```sh
export SAG_ENTERPRISE_DATA_DIR=/srv/super-sag-enterprise
export SAG_ENTERPRISE_LAN_IP=192.168.1.20
./app.sh init --login admin --tenant "Team Library"
./app.sh start
./app.sh status
./app.sh certificate
```

Set the first administrator’s password when prompted. Trust the local CA on each client, then open the HTTPS address shown by `status`. Administrators can set up departments, add members and grant folder access.

**For an existing instance**, stop the service, create and verify a backup with the previous version, and follow the target release’s migration instructions. Never run `init` again on an existing data directory. See the [enterprise deployment and migration guide](https://github.com/CalmBuilder/Super-SAG/blob/feature/enterprise-tenants/docs-site/content/docs/enterprise-web.en.mdx).

## From files to answers

![A cited answer and the matching source passage in the personal workspace](docs-site/public/images/product-chat-en.png)

- **Bring in documents.** See [files and indexing](docs-site/content/docs/files.en.mdx) for supported formats and index status. Personal users can also connect [online sources](docs-site/content/docs/data-sources.en.mdx) such as Notion and GitHub.
- **Check an answer.** Use [quick search](docs-site/content/docs/search.en.mdx) to find a phrase. Limit [Q&A](docs-site/content/docs/chat.en.mdx) to a file or folder to verify dates, figures and references.
- **Connect apps and agents.** Query the library through the [CLI](docs-site/content/docs/cli.en.mdx), [API](docs-site/content/docs/api-guide.en.mdx) or [MCP](docs-site/content/docs/mcp-guide.en.mdx). Enterprise access depends on the tenant and permissions granted.

Enterprise uploads stay on the organization’s server. Personal web uploads stay on the host computer. Deep retrieval, Q&A and optional cloud parsing send the required content to the services you configure. Read [data and privacy](docs-site/content/docs/privacy.en.mdx) before connecting a provider.

## Documentation and development

[Documentation](docs-site/content/docs/index.en.mdx) · [Getting started](docs-site/content/docs/quick-start.en.mdx) · [Agent setup](docs-site/content/docs/agents.en.mdx) · [Development](docs-site/content/docs/development.en.mdx) · [Architecture](docs-site/content/docs/architecture.en.mdx) · [Contributing](CONTRIBUTING.md)

The default branch, `main`, contains the personal edition. [Enterprise source](https://github.com/CalmBuilder/Super-SAG/tree/feature/enterprise-tenants) is maintained separately with `enterprise-v*` release tags. For personal development, install Node.js and Rust, then run `npm ci` and `npm run check`.

Super-SAG uses the [MIT License](LICENSE). Third-party licenses are in `src-tauri/licenses/` and the relevant dependency directories.
