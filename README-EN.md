<p align="center"><img src="assets/branding/super-sag-icon.svg" alt="Super-SAG logo" width="96" /></p>

<h1 align="center">Super-SAG</h1>

<p align="center"><strong>Make organizational knowledge useful to people and AI.</strong></p>
<p align="center">Building a local-first knowledge base for enterprise knowledge management.</p>
<p align="center"><a href="README.md">简体中文</a> · English</p>
<p align="center"><a href="#get-started">Get started</a> · <a href="docs-site/content/docs/index.en.mdx">Documentation</a> · <a href="https://github.com/CalmBuilder/Super-SAG/releases">Releases</a> · <a href="https://github.com/CalmBuilder/Super-SAG/issues">Feedback</a></p>

<p align="center"><img src="docs-site/public/images/product-chat-en.png" alt="Super-SAG answering a question with references to source documents" width="960" /></p>
<p align="center"><sub>Ask questions about your documents and follow citations back to the source.</sub></p>

## From scattered files to usable knowledge

Bring documents, notes, code and connected sources into one searchable knowledge base. People can search and ask questions from the desktop or a browser, including on a phone; applications and agents can retrieve source passages through the CLI, API and MCP.

**Connect sources → Index → Find evidence → Answer with citations → Use with agents**

## What makes Super-SAG useful

**Index locally without embeddings.** Adding a folder builds a local full-text index without calling an LLM or embedding model. Quick search runs locally without a model key, and file changes can be indexed incrementally. [How indexing works](docs-site/content/docs/architecture.en.mdx)

**Search across documents for evidence.** SAG2 starts with full-text candidates, uses a configured Jev decision service to assess evidence, and can expand the search using terms found in relevant passages. This helps connect information across files when a single keyword is not enough. [Explore SAG2](docs-site/content/docs/sag2.en.mdx)

**Check answers against their sources.** Configure an answer model to ask questions about indexed material. Citations lead back to the original document and relevant passage; table-row references help when checking supported table content. Important conclusions still need human review. [Q&A guide](docs-site/content/docs/chat.en.mdx)

**Bring different kinds of knowledge together.** Index text, Markdown, code, PDF, Office documents, spreadsheets, EPUB and CHM. Connect sources such as Feishu, Notion, Yuque, GitHub and GitLab; supported connections can be synchronized on a schedule. Scanned or complex documents may require additional parsing or OCR configuration. [Connect sources](docs-site/content/docs/data-sources.en.mdx)

**Give agents access to the same knowledge.** Desktop, CLI and browser clients can share a host service and index. Applications and agents can use HTTP API or MCP; API keys can be restricted to selected folders. CLI Skills support Claude Code, Codex and OpenCode. [Agent integration](docs-site/content/docs/agents.en.mdx) · [MCP guide](docs-site/content/docs/mcp-guide.en.mdx)

## Get started

### Web and mobile

Once the host runs the Web service, use a browser on a computer, tablet or phone; no mobile app installation is needed. With the desktop app installed, enable **Settings → Remote services → Web service**. On a headless server, [install the CLI](docs-site/content/docs/development.en.mdx) and run:

```sh
super-sag api web access-code on
super-sag api web start --host 0.0.0.0 --port 24681
super-sag api status
super-sag api web code
```

On another device, open the **LAN address** reported by `api status` and enter the access code when prompted. The phone and host must be able to reach each other. `127.0.0.1` refers to the device you are using, and `0.0.0.0` is a bind address; neither is the server address to enter on a phone. See the [web service guide](docs-site/content/docs/remote-access.en.mdx) for LAN access and autostart.

Create a folder in the web app, upload documents and wait for indexing. To add an existing host folder instead, use `super-sag add /path/to/folder`. The host service owns the knowledge base and must keep running; a desktop window is optional.

<details>
<summary>Run the Web development service from source</summary>

Install Node.js and Rust, then run in the repository root:

```sh
npm ci
./app.sh
./app.sh status
./app.sh code
```

The development service listens on `0.0.0.0:8167` by default. Open the actual address shown by `status`, not `0.0.0.0`. Its data directory is separate from desktop data by default. [Development service details](docs-site/content/docs/remote-access.en.mdx)

</details>

### Desktop

1. Open [Releases](https://github.com/CalmBuilder/Super-SAG/releases) and choose an available installer. Windows x64 packages are unsigned; macOS Apple Silicon and Intel test packages are ad-hoc signed and not notarized. See the [installation guide](docs-site/content/docs/installation.en.mdx) for the current distribution details.
2. Open Super-SAG, add a folder and wait for its index. Use **Search** to find and open a source passage.
3. For deep search, configure a Jev decision service. For Q&A, configure an answer model as well, then ask a question and check the citations.

[Detailed quick start](docs-site/content/docs/quick-start.en.mdx) · [Model setup](docs-site/content/docs/models.en.mdx)

### Where are web files stored?

Folders created and files uploaded through the web are saved on the **server host** under `<application data directory>/web-library/`. For example, a file uploaded to a new `Project notes` folder lives at `<application data directory>/web-library/Project notes/guide.pdf`. Find the data directory under **Settings → Data and privacy**. The default `./app.sh` development service uses `.local/super-sag-web/` inside the repository.

Browser uploads only write to folders created through the web. Existing files are not overwritten on name conflicts, and host folders added with `super-sag add` stay in their original locations. [Web file management](docs-site/content/docs/remote-access.en.mdx)

## Deployment and data boundaries

- **Current scope:** the current service is designed around one host and a shared knowledge base. Browser access codes are shared; scoped API keys apply to API/MCP, not browser users. Individual user accounts, roles, multi-tenancy and enterprise audit are not yet a complete delivered capability.
- **Keep access controlled:** the built-in HTTP service does not provide TLS. Use it on a trusted network or behind a controlled HTTPS reverse proxy, enable the web access code and apply firewall restrictions. See [web service security](docs-site/content/docs/remote-access.en.mdx).
- **Understand data flow:** added local files stay in their original locations. Online imports and browser uploads create local copies. Quick search is local; deep search, Q&A and optional cloud parsing send the required data to the services you configure. See [data and privacy](docs-site/content/docs/privacy.en.mdx).

## Documentation and development

[Installation](docs-site/content/docs/installation.en.mdx) · [Search](docs-site/content/docs/search.en.mdx) · [CLI](docs-site/content/docs/cli.en.mdx) · [API](docs-site/content/docs/api-guide.en.mdx) · [Architecture](docs-site/content/docs/architecture.en.mdx) · [Development](docs-site/content/docs/development.en.mdx)

With Node.js and Rust installed, run `npm ci` and `npm run check` for development. A standalone npm package and an independent signed update channel have not been published. See [CONTRIBUTING.md](CONTRIBUTING.md) to contribute.

Super-SAG is distributed under the [MIT License](LICENSE). Third-party licenses are retained in `src-tauri/licenses/` and the relevant dependency directories.
