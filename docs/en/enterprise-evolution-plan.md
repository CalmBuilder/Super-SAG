# Super-SAG Enterprise Evolution Plan (P0–P4)

[简体中文](../zh-CN/企业版演进实施计划.md) · [Documentation index](README.md)

Date: 2026-12-15

Status: planning document; not yet implemented. This document was checked against the current `feature/enterprise-tenants` source. Actual behavior is defined by the source code and acceptance results of later releases.

## 1. Positioning and Principles

The current enterprise edition targets Linux deployments on an internal LAN. It provides a browser-based multi-tenant knowledge base with folder permissions, retrieval, cited Q&A, notes, relationship exploration, API/MCP, and Agent access. Its core value is trustworthy retrieval with verifiable evidence, permission control, and Agent access. It is not intended to replicate a full general-purpose collaboration suite.

Principles:

- **Act only on source-confirmed problems or reproduced tests.** Every change needs source evidence, a reproducible issue, or a concrete customer requirement. Unproven optimizations are validated first.
- **Keep the default single-server deployment simple.** SQLite and local files remain the default; do not force small deployments to introduce an external database or object storage.
- **Test uncertainty before deciding.** Concurrency, performance, security-header compatibility, and storage abstractions need a baseline test or benchmark before implementation and scope decisions.
- **Do not degrade indexing or Q&A.** No phase may reduce existing indexing, retrieval, or Q&A capability; formats, permissions, citations, and performance require before/after checks (Section 9).
- **Avoid premature complexity.** No real-time editing, comment/approval workflows, plugin marketplace, multi-node HA, or Kubernetes/Helm without concrete demand.
- **One primary open-source reference per module.** Choose a mature reference at module granularity rather than per isolated feature, avoiding conflicting designs that break cohesion across topics in the same module. Standards/RFCs are external contract baselines; other projects are compatibility test targets only, not parallel design references (Section 12).
- **Preserve existing strengths.** Tenant isolation, folder ACLs, permission-version invalidation, API key scopes, operation recovery intents, citation verification, and local parsing remain intact.

| Priority | Theme | Trigger |
| --- | --- | --- |
| P0 | Credentials, login security, audit visibility, backup/restore tooling | Source-confirmed gaps; implement now |
| P1 | Remaining security headers, deployment experience, supervision and observability baseline | Source-confirmed gaps or test-confirmed need |
| P2 | User groups, data sources, identity/quota features required by customers | Concrete customer or scale demand |
| P3 | Externalization and horizontal-scaling foundation: control-DB concurrency, optional S3 storage | Measure first; implement only when gates are met |
| P4 | HA, distributed search, Kubernetes/Helm | After P3 prerequisites and real availability/scale needs |

## 2. Source Verification and Evidence Classification

### 2.1 Change Items and Source Evidence

| Plan item | Current source facts | Evidence level | Decision |
| --- | --- | --- | --- |
| P0-1 Password lifecycle | `control.sql` `users` has only password hash and related fields; `http_api/enterprise.rs` has login/logout/session routes but no change/reset password APIs; `control/platform.rs` only creates users | Source-confirmed gap | P0 |
| P0-2 Login throttling and audit | `enterprise.rs` login route only limits concurrency with `passwords: Semaphore::new(2)`; `control.rs::sign_in` verifies password and inserts session without audit | Source-confirmed gap | P0 |
| P0-3 Audit query/export | `control.sql` has `audit_logs` written in many business transactions, but enterprise HTTP routes, platform APIs, and frontend have no audit query/export entry | Source-confirmed gap | P0; validate query/index performance with synthetic data |
| P0-4 Backup/restore tooling | `scripts/enterprise-launcher.py` actions are only `start/stop/restart/status/certificate`; `app.sh` has no backup command; docs provide manual `tar`; `tests/enterprise-backup-e2e.py` already covers stopped manual backup/same-path restore | Source-confirmed no tooling; manual flow tested | Build tooling/verification on top of existing flow |
| P1-1 Security headers | `core/src/http_api/web.rs` static asset responses already set `Content-Security-Policy` (with `frame-ancestors 'self'`), `Referrer-Policy: no-referrer`, and `X-Content-Type-Options: nosniff`; enterprise downloads also set `nosniff`/`no-store`; no explicit HSTS, `Permissions-Policy`, or unified API error response headers | Source-confirmed partial implementation | Add only missing items after browser tests; do not re-add CSP or break rendering |
| P1-1 Session management | `enterprise.rs` has current session view and logout only; no session list/other-device logout; cookie lifetime 12 hours | Source-confirmed gap | Minimal view/revoke in P1; no complex device management yet |
| P1-2 Deployment and Docling guidance | `app.sh` only says use an enterprise bundle containing Docling when missing; docs cover building/importing; `main` vs enterprise source vs bundle distinction is explained but easy to misread | Source/docs confirmed | Improve error next steps and docs |
| P1-3 Supervision/log/health | `enterprise-launcher.py` uses `subprocess.Popen(start_new_session=True)`, appends to `enterprise.log`, has no rotation/auto-restart/health check; the personal CLI has a separate systemd autostart and does not validate the enterprise launcher | Source-confirmed gap | Provide systemd example, rotation, health checks; keep `app.sh` compatible |
| P2-1 User groups | `control.sql` `folder_permissions.principal` allows only `user` or `tenant_all`; no group/department tables | Source-confirmed gap | P2 demand-driven |
| P2-2 Data sources | `docs-site/content/docs/enterprise-web.mdx` states online sources are being integrated item by item, Feishu/Lark unavailable, API source verified with mock interface | Docs-confirmed | Complete external integration by customer priority |
| P2-3 Identity/quotas | Control DB and routes have no OIDC/SAML/LDAP/MFA or tenant quota implementation | Source-confirmed absent; not blocking current single-server LAN edition | Implement only on customer requirement |
| P3-2 Control DB concurrency | `core/src/enterprise/control.rs` `Control` holds one `db: Mutex<Connection>` used by both `read()` and `write()`; WAL is enabled; `core/src/store.rs` has 64 read-only `query_readers` as existing precedent | Source-confirmed reads serialized; impact at target scale unproven | Benchmark first, then decide whether to implement read/write separation |
| P3-3 PostgreSQL | No PostgreSQL code path; `rusqlite 0.37 bundled` uses WAL; SQLite single-writer model will not change by upgrading versions | Source-confirmed; SQLite upgrade does not fix application Mutex; PostgreSQL need unproven | Conditional optional backend after P3-1/P3-2 |
| P3-4 Local/S3 storage | `managed_files`, `store.rs` `roots`/`documents` use `path TEXT`; docs say enterprise registered files contain server absolute paths and require original absolute path on restore | Source-confirmed local-only paths | S3 is an explicit product deployment option; design `StorageRef` and minimal file abstraction, run compatibility spike before full refactor |
| P4 HA/search/K8s | Current system is single process + local SQLite/disk + in-process background jobs; no multi-instance shared locks/queues or external search | Source-confirmed; no target-scale evidence | Conditional later phases; not current release scope |

### 2.2 Validation Rules Before Implementation

Before writing code for the following uncertain areas, run a test or benchmark and record the result in the change description. If the test does not justify the change, do not implement it (or keep it as a design document only):

1. **Does control-DB concurrency affect current/target load?** Benchmark the real `control.sqlite` schema with mixed auth, permission, member, write, and audit workloads; record P50/P95, lock wait, and `SQLITE_BUSY`. If target-load waits are negligible, defer P3-2; if blocked, implement read/write separation and re-measure.
2. **SQLite version and configuration:** Confirm the bundled SQLite version and WAL settings; prove the bottleneck is the application's single-connection mutex, not an old SQLite bug. Do not treat a dependency upgrade as the fix for this mutex.
3. **PostgreSQL decision:** Enter only if P3-2 still misses target scale or multi-instance/HA is required. Prototype control-plane data-access abstraction and SQLite/PostgreSQL parity before deciding scope.
4. **Security-header additions:** CSP already exists; first exercise login, Markdown/Mermaid/HTML reading, upload, search, and Q&A in a real browser to confirm behavior and actual gaps; then add only HSTS (TLS only), `Permissions-Policy`, and required API/error headers. Never change CSP without test coverage.
5. **S3 abstraction and RustFS:** Run a spike covering streaming upload, multipart, checksum, range read, retry, and isolation against at least two available S3 implementations (MinIO/RustFS/AWS S3/Ceph RGW) before full implementation. Do not rewrite all paths first.
6. **Audit query performance:** Generate synthetic `audit_logs` data, inspect `EXPLAIN QUERY PLAN` and paginated queries, then add only proven indexes to avoid slowing write transactions.
7. **Backup tooling:** Reuse `tests/enterprise-backup-e2e.py` as the baseline for stop, archive, verify, same-path restore, and start; tooling must not break the existing manual procedure.
8. **Anything affecting indexing/search/Q&A:** Capture the Section 9 baseline before changes and compare under the same environment afterward.

## 3. P0: Required Closed Loops Now

### P0-1 Credential lifecycle

Goal: users can change their password; system administrators can reset a user's password; created/reset accounts can require a password change; old sessions are invalidated after change/reset.

Implementation:

1. Add minimal state to `users` (for example `must_change_password`) using the existing `control.sqlite` `user_version` migration mechanism.
2. Add enterprise HTTP endpoints (follow the existing `/enterprise/...` route style and `body::<T>` JSON contract; update frontend and API docs when adding routes):
   - change own password after verifying the old password and validating confirmation/length; new password must differ from old;
   - system-admin reset of a user's password, without returning plaintext; generate a random initial password or accept admin input, return it only once in the create/reset response, and mark `must_change_password`;
   - after password change or admin reset, revoke all sessions of that user (increment `session_version` and delete the user's sessions); client returns to login; no old session may remain valid.
3. Return a must-change-password flag in login/session views; while required, allow only password-change and logout endpoints; successful change clears `must_change_password` and requires re-login.
4. Add the password-change page to the login/session flow and a reset-password action plus one-time password display notice to the system-admin user list (not viewable again after close).
5. Audit password change, reset, failure, and forced-change events without logging password content or one-time plaintext passwords.
6. Update Chinese and English enterprise user docs and CLI/API docs if a CLI path is added.

Do not require an email server; forgot-password recovery initially uses administrator reset.

Acceptance:

- A user can change their password with the correct old password; reusing the old password is rejected; after change all previous sessions (including other devices) become invalid immediately and re-login is required.
- An administrator can reset any enabled user's password; no plaintext appears in responses, logs, audit, or database; audit table contains the event; the user's old sessions become invalid immediately.
- Admin-created random passwords and resets mark the user for forced password change; a forced-change user calling any business API other than change-password/logout is explicitly rejected (`403` or documented error code), UI cannot bypass it, and the flag clears after change.
- Password rules, failures, hashing, and session-version updates have unit tests; browser flow (create/reset → login → forced change → re-login) passes.

### P0-2 Login throttling and login auditing

Goal: reduce brute-force and credential-stuffing risk on the LAN and make login activity traceable.

Implementation:

1. Add a login protection layer around `sign_in` in `control.rs`, tracking failures/backoff by normalized account and source address:
   - initial default contract: 5 consecutive failures for one account within a 15-minute window trigger progressive backoff (6th request delayed 1s, doubling each failure, capped at 60s); requests within backoff return a consistent 429/retry hint; successful login resets the account failure count; no permanent lockout.
   - more than 60 login requests per minute from one source IP return 429; thresholds are centralized in config/constants and covered by tests; changes require updating the contract card.
   - retain existing password-verification concurrency limit.
2. Pass client source address from the listener to the enterprise router. `enterprise.rs` currently retains only `local`; direct TLS uses the TCP peer address. Behind a reverse proxy, trust forwarded client headers only when explicitly configured as a trusted proxy.
3. Audit successful login, failed login, throttled login, disabled user, and unauthorized cases with account, source, result, and time; never log passwords; record failure outcomes in existing `audit_logs.result` (e.g. `failed`/`denied`).
4. Keep throttling state in memory for the first version; restart clears it. Move it to persistent/shared state only if cross-process or multi-instance consistency is required.
5. Return consistent login failure responses to avoid revealing whether an account exists; throttled accounts return an explicit 429 distinct from credential errors without leaking whether the account exists or internal details.

Acceptance:

- After 5 consecutive failures for the same account within 15 minutes, the 6th request and later follow the specified backoff; success resets the count; >60 login requests/minute from one IP return 429; normal paced logins work.
- Login success, failure, and throttling produce queryable audit records with `result` matching the actual outcome, redacted.
- Source-address handling is tested for direct TLS, loopback HTTP, and trusted reverse proxy; forged `X-Forwarded-For` cannot bypass throttling without a configured trusted proxy.
- Login failure does not reveal account existence/disabled state (except the explicit throttling 429).

### P0-3 Minimal audit query and export

Goal: make existing `audit_logs` usable for administrators, covering accounts, members, permissions, file deletion/restore, tenant settings, and high-risk maintenance.

Implementation:

1. Add minimal query API and UI following WeKnora's tenant/platform separation, cursor pagination, and filter semantics while adapting existing `audit_logs` fields:
   - tenant audit API: scope verified with existing `X-Sag-Tenant` + `X-Sag-Scope`; only tenant owners/admins can read their tenant logs; system admins have a separate platform audit API for platform/cross-tenant logs;
   - fixed query parameters: cursor `after_id` (descending `id`), `limit` (1–100, default 50), `action`, `result` (`ok`/`failed`/`denied`), `actor` (member/user ID), optional `from`/`to` time range; response `{items, next_cursor}` with `next_cursor=0` on an empty batch;
   - UI provides the same filters, cursor pagination, and export entry.
2. First version provides both JSON query API and CSV export (`format=csv` using current filters and scope, UTF-8); export respects caller scope; exporting is itself audited.
3. Standardize event names and `result` for login, member, permission, file, model configuration, Docling/component, and data-cleanup operations; agreed `result` values are `ok`/`failed`/`denied` (legacy default `ok` compatible); record failures where possible without secrets, passwords, or sensitive content.
4. Do not start with tamper-proof ledgers, external SIEM, or a full compliance suite; keep extension points.
5. Do not add unnecessary audit columns in this phase; add cursor pagination and decide indexes based on Section 2.2 query-plan tests.

Acceptance:

- Tenant admins only see their tenant logs and cannot see other tenants; system admins can query platform/cross-tenant logs; cursor pagination has no duplicates or omissions (backward via `after_id`).
- In a synthetic flow, at least 8 high-risk event categories (login failure/throttling, permission change, original deletion, data clearing, etc.) are generated, filterable by `action`/`result`/`actor`/time, and exportable; query and export counts match.
- Export files are valid CSV containing no passwords, API keys, model keys, or sensitive content; export action is audited.
- Filtering/pagination work with 100,000 synthetic audit records; query plans show no unexplained full table scan (or index decision is documented).

### P0-4 Backup and restore tooling

Goal: build repeatable, verifiable commands on top of the documented manual backup and existing E2E test.

Implementation:

1. Add backup/restore entry points with fixed command contract: `./app.sh backup --output <archive.tar>`, `./app.sh verify-backup <archive.tar>`, `./app.sh restore --archive <archive.tar>`; require stopped service or perform a safe stopped-service check with an explicit error. Keep the existing manual steps.
2. The backup archive contains:
   - control DB, tenant data, originals, indexes, settings, credentials, and TLS files in the enterprise data directory;
   - a readable manifest with version, time, original absolute data-directory path, sizes, and checksums;
   - permissions readable only by the service account.
3. Restore first verifies manifest/checksums, confirms the target will not silently overwrite an existing instance, extracts, and instructs verification after start.
4. Provide a `verify` mode that changes nothing; keep the manual procedure in docs as fallback.
5. Extend the existing `tests/enterprise-backup-e2e.py` flow to cover the tool commands without reducing original checks (accounts, tenants, indexes, credentials, CA, Docling integrity, second instance).
6. Document local and future S3 backup/restore procedures separately.

Acceptance:

- Commands generate a mode-0600 archive after stop; `verify` detects tampering/missing files and exits non-zero.
- Restore refuses an existing unexpected data directory; after restore to an empty/original path, accounts, tenants, permissions, files, indexes, model credentials, CA, and Docling state work.
- Existing `tests/enterprise-backup-e2e.py` remains passing; output never leaks passwords or keys.
- Archive handling is streaming/uses tar and does not load the whole data directory into memory.

## 4. P1: Baseline Security, Delivery, and Operations

### P1-1 Security headers and session management (narrowed to gaps)

Source check: `core/src/http_api/web.rs` static assets already set CSP, Referrer-Policy, and nosniff; CSP already includes `frame-ancestors 'self'`; downloads set nosniff/no-store. CSP is not a missing item.

Implementation:

- Run browser tests over login, Markdown/Mermaid/HTML reading, upload, search, and Q&A to confirm current CSP/Referrer behavior is not broken.
- Add only source-confirmed missing items with a fixed header contract: direct TLS/confirmed HTTPS responses add `Strict-Transport-Security: max-age=31536000` (no preload; note browsers ignore HSTS for IPv4 addresses per spec); HTML/static resources add `Permissions-Policy: camera=(), microphone=(), geolocation=()`; keep existing `Content-Security-Policy`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`; API JSON/error responses include at least `X-Content-Type-Options: nosniff` and `Cache-Control: no-store` without forcing CSP onto JSON.
- Add minimal current-session view and sign-out-other-sessions; keep session lifetime configurable without reducing security.
- Verify CSP/header compatibility with inline scripts, images, fonts, and downloads; adjust policy with tests instead of weakening security.

Acceptance:

- Direct TLS test HTML/static responses include the specified HSTS and Permissions-Policy; all HTML/static responses keep existing CSP/Referrer/nosniff; API/error responses include nosniff and no-store without leaking stack/paths/credentials.
- Browser automation covers existing reading, diagrams, upload, search, Q&A with no CSP console violations.
- Session list/revoke tests pass; old session requests return 401/403 immediately after revocation.

### P1-2 Source deployment and enterprise documentation

- Clearly distinguish in README and `docs-site/content/docs/enterprise-web.mdx` (and English): personal `main`, enterprise branch source, and enterprise release package.
- When `./app.sh init` cannot find Docling, keep non-zero exit and print actionable next steps: download a bundle containing the component, or build the component for the target architecture and run `import-docling`, with command examples.
- Keep the release package's bundled-Docling path simple while making source-deployment prerequisites explicit.
- Sync Chinese and English user documentation.

Acceptance: empty-directory release deployment works by following docs; source deployment works after preparing Docling per docs; missing component error includes next-step commands and non-zero exit; docs-site build passes and commands match scripts.

### P1-3 Process supervision, log rotation, and health checks

- Provide a systemd unit example/install command as recommended deployment while retaining `./app.sh`. The personal CLI autostart in `core/src/api_autostart.rs` is not the enterprise launcher and cannot count as enterprise verification.
- Restart the service after abnormal exit; distinguish normal stop from crash; retain diagnostics on startup failure.
- Add log rotation for the enterprise log (journald/systemd, logrotate, or launcher rotation); cap growth.
- Add baseline health checks and separate external/local endpoints: HTTP `GET /enterprise/health` is an unauthenticated liveness probe returning only 200 `{"status":"ok"}` (no DB access, no paths/credentials); `./app.sh status` or local maintenance command reports detailed checks: process and instance lock, data-directory writability, free disk threshold (initial suggested alert below 10% or 1 GiB, configurable), database openability, and Docling state.
- Include disk/runtime summary in status output; leave extension points for metrics rather than building Prometheus/Grafana now.

Acceptance: systemd unit starts and restarts on abnormal exit in a test machine/container, while `app.sh stop` does not trigger unwanted restart; log rotation limits file count/size and service keeps writing; simulated missing component, bad permissions, or low disk threshold makes `./app.sh status`/local detailed health report unhealthy without leaking secrets, while the external HTTP liveness probe still reflects only process liveness.

## 5. P2: Product Capabilities Driven by Concrete Customer Demand

P2 is not default work; confirm the customer scenario, impact, and acceptance before implementation.

### P2-1 User groups and batch folder authorization

Current roles are tenant owner/admin/member, with folder grants for specific users or the whole tenant (`folder_permissions.principal IN ('user','tenant_all')`). Works for small teams; per-user grants become costly for departments/projects.

Trigger: customer needs department/project-group batch grants, or member count makes per-user grants unmanageable.

Initial scope: tenant groups granted folder permissions (union with user grants), preserving inheritance/custom folder rules and ACL version invalidation; group and permission changes audited.

Acceptance (refined when triggered): group grant/revoke/member changes take effect immediately; union semantics tested; existing folder ACL regressions pass; no member's visibility is expanded unintentionally.

### P2-2 Enterprise data sources

- Complete external integration for online sources in priority order based on customer demand.
- Keep Feishu/Lark restrictions documented and displayed while unverified; do not present unverified connectors as supported.
- Preserve creator tenant identity, target-folder write permission checks, conflict preservation, and audit behavior.

Acceptance: each released connector has a real external/customer integration record, conflict/demotion/freeze tests, and updated documentation.

### P2-3 Identity and security integrations (on demand)

- Prefer standard OIDC/SAML when connecting to organizational identity; LDAP/AD/SCIM only when the customer environment requires them.
- Add MFA when stronger login protection is needed; TOTP first, then hardware keys.
- Add tenant/user storage and job-concurrency quotas where needed; thresholds from benchmarks.
- Do not make SSO/MFA/quotas default blockers for current single-server LAN edition or introduce mandatory external identity services.

### P2-4 Knowledge quality feedback (optional)

- If user feedback requires it, add answer feedback/issue marking or source correction connected to existing citation verification and converted-draft editing.
- Start with lightweight collection/statistics, not a large analytics platform.

## 6. P3: Externalization and Horizontal-Scaling Foundation (Revised)

P3 improves concurrency, storage choice, and extensibility while keeping SQLite + local disk as the default. **No data migration assumption and no mandatory PostgreSQL.**

```text
Default single-server: SQLite + local files + local Docling
Optional expansion: SQLite or PostgreSQL + local files or S3 + local/shared Docling
Multi-instance: shared control plane + shared storage + task/lock coordination (P4)
```

### P3-1 Measure and benchmark first

Before changing storage/DB, establish baselines:

- control-DB read/write wait time, lock hold time, write-transaction duration, and DB errors, especially `SQLITE_BUSY`;
- P50/P95 of auth, permission checks, folder listing, member management, and audit writing;
- time breakdown of upload/download, indexing, conversion, Q&A, and DB work;
- workloads simulating login, tenant switching, folder browsing, search, writes, and high-risk operations by tens to hundreds of users;
- compare SQLite behavior against target concurrency and record results in acceptance documentation;
- re-capture the baseline after P0/P1 changes that alter `control.sqlite` reads/writes (login audit, audit write/query), or explicitly include those added writes in the load, so stale baselines do not drive P3-2/P3-3 decisions.

Reference workload (confirm with product/deployment before running; record hardware): 4 CPU cores, 8 GB RAM, SSD; 100 active users; mixed auth/ACL/folder reads about 20 req/s; control-plane writes about 2/s; audit writes about 1/s; plus background indexing/search/Q&A workload. Adjust to real customer scale and document changes.

Acceptance: repeatable benchmark script/instructions exist; baseline data (P50/P95, errors, resource use) is saved under `docs/acceptance/`; the report clearly states whether the control-DB lock causes observable read blocking or write failures at target load. If not, keep P3-2 as observation only.

### P3-2 Control-DB concurrency optimization (before PostgreSQL)

Current state: `core/src/enterprise/control.rs` holds one `db: Mutex<Connection>`; WAL is enabled, but the application-level mutex serializes all reads. Upgrading SQLite itself does not fix this application-level lock. `core/src/store.rs` already has 64 read-only `query_readers` as a reusable pattern.

Implementation:

1. Change `Control` to one write connection plus multiple read-only connections or an equivalent pool:
   - writes still use a single writer and `BEGIN IMMEDIATE` transactions;
   - reads use concurrent read-only connections under WAL; follow `store.rs` `query_readers` pattern with a centralized read-connection constant (initial default 8, adjusted after benchmark; no magic numbers scattered in business code);
   - preserve `read()`/`write()` API or a thin wrapper to minimize caller changes.
2. Shorten write transactions: no file I/O, password hashing, network requests, heavy serialization, or long waits inside transactions; move preparation/validation outside when necessary.
3. Keep read queries short and avoid holding a connection for slow operations; use query-plan tests before adding indexes.
4. Normalize `SQLITE_BUSY`/timeout handling so users do not see low-level errors; add cancellation/timeouts where business semantics permit.
5. Compare P95, error rate, and CPU before/after under the same workload and rerun all enterprise permission/member/session tests.

Implementation gate and acceptance:

- Only implement after P3-1 baseline shows the global Mutex causes observable read blocking (e.g. concurrent read wait grows with write transactions) or write failures.
- After implementation, target-load control-DB reads/writes have no unhandled `SQLITE_BUSY`; auth/ACL/folder reads are not globally blocked by one write transaction.
- Initial targets: auth/permission read P95 ≤ 50 ms and control-plane write commit P95 ≤ 100 ms on reference hardware at confirmed load (use baseline if already better); error rate < 0.1%; Section 9 no-degradation gates pass.
- Write transactions contain no file/network/password-hash work; default single-server deployment remains SQLite-only with no new DB operations.
- If tests show negligible blocking/benefit at target load, record the conclusion and defer the change.

### P3-3 PostgreSQL as a conditional optional backend

Enter PostgreSQL implementation only if any trigger is met:

- after P3-2, target-scale control-DB write throughput/latency still fails gates;
- multiple web instances or HA failover are explicitly required;
- a customer explicitly requires an external database/backup system.

Scope when triggered: migrate control plane first, not all tenant search indexes.

1. Abstract data access and migrations so business logic stops embedding SQLite-specific SQL.
2. Migrate control-plane tables first: users, sessions, tenants, members, folder permissions, API keys, audit. Per-tenant search indexes remain SQLite until the distributed-search phase is evaluated separately.
3. Do not introduce cross-SQLite/PostgreSQL transaction dependencies; use idempotency, intent tables, or an outbox for operations spanning backends and test recovery.
4. Test both backends; SQLite remains default, PostgreSQL is explicit opt-in. Export/import, backup/restore, and upgrade migrations require commands and verification.
5. PostgreSQL can be chosen without multi-instance and can coexist with local file storage; backend choices are independent.

Acceptance:

- Complete control-plane data-access abstraction and minimal SQLite/PostgreSQL parity test first; stop and do not expand if it fails.
- Both backends pass existing enterprise control-plane and browser core flows; differences are fixed or documented.
- No business transaction writes across both databases; cross-backend operations have idempotency/recovery tests.
- Target P3-1 performance goals are met and Section 9 no-degradation passes.
- SQLite default path adds no deployment dependency; PostgreSQL backup/restore/failure docs are complete.

Not doing:

- no long-term dual writes to the same logical table;
- no migration of every existing table/query merely for future possibilities;
- no change to retrieval, citation, or permission semantics when changing databases.

### P3-4 Dual local and S3-compatible object storage

Goal: allow enterprise deployments to choose local disk or S3-compatible object storage; this is not a migration prerequisite. Prefer deployment-level selection and optionally tenant-level selection; each file uses one backend.

1. **Unified storage reference model**
   Current affected persistence includes `managed_files.path` defined in tenant `sag.sqlite` by `library.rs::database` (plus related original read/download/replace/delete/restore paths). Abstract the file-operation interface first, then extend storage reference fields:
   - `storage_backend`: `local` or `s3`
   - `local_path`: path relative to the enterprise data directory (read legacy absolute paths for compatibility)
   - `bucket`, `object_key`: S3 location
   - `size`, `sha256`, optional version identifier

   Enforce exactly one valid locator per row in DB constraints and code.

2. **Unified file-storage interface**  
   Business code depends on abstract operations (open/stream write/range read/delete/copy/exists+checksum/list+cleanup), not raw local path joining. S3 uses standard S3 APIs; RustFS, MinIO, AWS S3, Ceph RGW are interchangeable, with no RustFS-proprietary dependency.

3. **Object keys and tenant isolation**  
   Organize keys by tenant prefix and stable file identity/revision/content hash, not display filename alone; use streaming uploads, validate size/SHA-256, and prevent symlink/path-traversal/cross-tenant access.

4. **Per-deployment configuration**  
   Default `local`; enterprise users can enable S3 endpoint, bucket, region, credential references, HTTPS. Credentials live in protected configuration/Secret storage, never business tables or logs.

5. **Backup/restore and lifecycle**  
   Local deployments use P0 stopped-service backup. S3 deployments document DB snapshots plus bucket versioning/replication/object manifest verification and DB/object consistency. Distinguish recoverable removal from permanent deletion.

6. **Compatibility verification**  
   Run the Section 2.2 S3 spike first, then full implementation; shared tests cover MinIO, RustFS, AWS S3, Ceph RGW (streaming upload, multipart, range reads, checksum, delete, concurrency, unavailability retry); document verified versions/limits.

Acceptance:

- S3 compatibility spike passes at least one local implementation (MinIO or RustFS) and one standard S3 endpoint/test double before full path refactor.
- Local upload/read bytes and SHA-256 match; S3 streaming upload/range read/delete/retry pass; cross-tenant object keys inaccessible.
- Default `local` adds no dependency and passes Section 9 no-degradation; S3 mode passes permissions, citations, notes, backup/restore.
- Credentials never appear in logs/errors/frontend; backup/restore detects DB/object reference mismatch.

Not doing:

- existing local files are not auto-migrated; provide a separate verified tool only if requested;
- default single-server deployment does not require an object-storage service;
- object storage is not a shared disk for SQLite database files to bypass control-DB concurrency.

## 7. P4: HA, Distributed Search, and Kubernetes/Helm

Implement only after P3 measurements and trigger gates; P4 is not a blocker for current 0.1.x releases.

### P4-1 HA and multi-instance

Prerequisites: P3-2 done or P3-3 optional PostgreSQL enabled; files/conversion results on shared storage; sessions, throttling, background jobs, distributed locks, idempotency no longer process-memory-only; Docling deployable per node or as separate Worker; search-index access strategy chosen.

Sequence:

1. Active-passive/single-active failover first; verify backup, restore, upgrade, health checks.
2. Then evaluate multiple stateless web instances; route tenant SQLite/search indexes to a fixed node per tenant until shared search supports full active-active.
3. Background tasks use shared queue/lease and idempotency keys to avoid duplicate writes/billing or lost recovery intents.
4. External dependency failures (model APIs, object storage, DB, proxy) return explicit retryable errors; never silently degrade into wrong permissions or citations.

Acceptance (refined to customer SLO when triggered): under agreed fault injection, primary failure recovers within target RTO with no committed data loss (RPO per agreement); indexing/search/Q&A do not degrade; shared tasks neither duplicate writes nor lose recovery intents.

### P4-2 Distributed search cluster

Introduce Elasticsearch/OpenSearch/other search/vector services only when evidence shows: single-tenant index size/concurrency exceeds single-node FTS5 latency; multiple instances must search the same tenant concurrently with replicas; existing SQLite search maintenance/scaling becomes a real bottleneck.

Define compatibility for queries, permission filtering, Chinese tokenization/scoring, citation positions, and version checks before migration; never change permission boundaries or citation accuracy when replacing search.

Acceptance: fixed corpus and query set compare recall/ranking/citation positions and permission scope against old backend and meet pre-approved targets; default single-node/FTS path is not forcibly replaced; do not introduce without measured bottleneck.

### P4-3 Kubernetes/Helm

Last. Provide Helm/Kubernetes delivery only when services are split into stateless web, independent workers, external DB/object storage, and a customer genuinely needs orchestration/elastic scaling. Keep `app.sh`, systemd, and release packages for single-server and mid-size customers.

## 8. Sequence and Decision Gates

```text
P0-4 Backup/restore tooling (land first or in parallel with P0-1 as safety net for later schema changes)
P0-1 Password lifecycle
P0-2 Login throttling and audit
P0-3 Audit query/export
        ↓
P1-1 Missing security headers/session management (test existing CSP first)
P1-2 Source deployment and Docling guidance/docs
P1-3 systemd, log rotation, health checks
        ↓
P2 Customer-driven: groups, data sources, SSO/MFA/quotas, feedback
        ↓
P3-1 Metrics and benchmark baseline
P3-2 Control-DB read/write separation only if baseline confirms blocking
P3-3 Optional PostgreSQL only when gates are met
P3-4 S3 compatibility spike first, then optional S3 storage
        ↓
P4-1 Active-passive/multi-instance HA (requires shared state/task coordination)
P4-2 Distributed search only with measured need
P4-3 Kubernetes/Helm last
```

Decision gates:

1. Implement P3-2 only if P3-1 baseline proves the global Mutex causes observable blocking; otherwise keep observation conclusion.
2. Start P3-3 PostgreSQL only if P3-2 still fails target load or multi-instance/HA is required.
3. Enable P3-4 S3 only when a customer chooses S3 and the spike passes; default remains local.
4. Start P4-1 multi-instance HA only after P3 shared state, object storage, and task coordination are ready.
5. Start P4-2 distributed search only on measured single-node limits or multi-instance same-tenant concurrent search requirements.
6. Start P4-3 Kubernetes/Helm only for actual container-orchestration/elastic-scaling needs.

## 9. No-Degradation Acceptance for Indexing and Q&A

Before any phase (especially P3 storage/DB/path changes), capture a baseline; after implementation compare on the same hardware, same data copy, same configuration, and same model/stub. Save the baseline report under `docs/acceptance/` as part of the change.

### 9.1 Fixed Baseline

- **Environment:** same test machine/CPU, RAM, SSD, and system load; record versions/settings; use recorded/stub model services for deterministic runs plus one live-model smoke.
- **Corpus:** cover current core formats: text, Markdown, code, text PDF, scanned/image PDF, DOCX, XLSX (including hidden-row setting), PPTX, images, notes, folders; record Docling/MinerU component/config where needed.
- **Queries:** folder scope limits, quick keyword search, filename lookup, deep search fixed responses, Q&A fixed context and citation verification; record expected source files, excerpt/position, and permission scope.
- **Flows:** add, incremental change, reindex, remove/restore, converted-draft editing, note citation verification, relationship exploration, API/MCP search, Q&A citations.

### 9.2 Pass/Fail Criteria

| Capability | Metric | Pass criterion |
| --- | --- | --- |
| Format/index coverage | format matrix, success/failure count, parsing engine | all baseline-successful files remain 100% indexed; no new failures; no format support removed; engine fallback order unchanged (unless approved bug fix updates baseline) |
| Index content/citations | searchable text, extracted body, citation positions | fixed corpus search results, citation sources/positions match baseline; any difference needs explicit reason, review record, and baseline update — never silent |
| Index performance | full index wall time, per-file P95, peak memory | same machine 3 runs: median total time ≤ baseline +5%; per-file P95 ≤ baseline +10%; no clear peak-memory increase (target ≤ +10%); failures/retries not increased |
| Incremental/maintenance | watcher, single-file reindex, remove/restore, converted-draft save | all existing regression tests pass; same change time ≤ baseline +10% (small-file noise re-tested) |
| Quick search | fixed query results, scope filter, latency | recalled files/ranking/permission scope match baseline or approved improvement; P95 ≤ baseline +5%; no unauthorized results |
| Deep search/Jev | candidates/final evidence/citations under fixed/recorded Jev responses | returned sources, citations, permission filtering match baseline; model request count/input budget does not increase (over +5% requires approval/explanation) |
| Q&A/citations | completion rate, citation verification, source permission, model requests | 100% completion with fixed stub; all citations point to existing authorized source/position; failures not silent; model requests/context tokens ≤ baseline +5% unless explicitly approved |
| Permissions/isolation | tenant/folder ACL, API key, session invalidation | all existing permission tests pass; no widened read scope or bypass of permission versions |
| Concurrent mixed load | indexing + search/Q&A + control-plane ops simultaneously | no failed requests/data corruption; search/Q&A P95 ≤ baseline +10%; no unhandled `SQLITE_BUSY` |

### 9.3 Commands and Records

Run at least existing checks and regressions:

```sh
npm run check
npm test
cargo test --manifest-path protocol/Cargo.toml
cargo test --manifest-path client/Cargo.toml
cargo test --manifest-path core/Cargo.toml
cargo test --manifest-path cli/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

Enterprise acceptance scripts (as environment permits): `tests/enterprise-backup-e2e.py`, `tests/enterprise-launcher-e2e.py`, `tests/enterprise-contracts-e2e.cjs`, `tests/enterprise-https-browser.cjs`, Docling/package E2E, and corresponding indexing/Q&A/permission/notes/graph browser scripts. Write results and performance baselines to `docs/acceptance/<date>-enterprise-<phase>.md` with failed/skipped reasons.

Verdict: all regressions, security, backup, and phase-specific functional tests pass; Section 9.2 capability/performance criteria are met; any indexing/search/Q&A regression blocks merge/release until fixed or explicitly reviewed and approved as a baseline change.

## 10. Cross-Phase Verification

- **Data security:** permission changes, user freezing, tenant pausing, and API key revocation apply immediately to old sessions/requests; backups remain mode 0600.
- **Regression:** existing search, deep retrieval, cited Q&A, note verification, relationship exploration, upload/replace/remove/restore, online sources, and Agent API/MCP continue to work; indexing and Q&A capability must not degrade.
- **Concurrency/failure:** database errors, low disk, object-storage outage, missing Docling, killed process, and restart all have explicit state and recovery paths.
- **Security:** passwords, model keys, API keys, TLS private keys, and object-storage credentials never enter logs, errors, audit exports, or frontend state.
- **Documentation:** when UI, CLI parameters, installation, or support scope changes, update both Chinese and English `docs-site/content/docs/` pages in the same task and run the docs-site build check per repository conventions; update internal docs here too.
- **Release:** each phase is independently delivered and verified; do not document unverified plan items as supported capabilities.

## 11. Definition of Done

P0/P1: the multi-user knowledge base has password lifecycle, login protection and audit visibility, verifiable backup/restore, security-header gap closure, clear deployment guidance, and a supervised service; all P0/P1 acceptance criteria and Section 9 no-degradation pass.

P3: the control DB is no longer limited by a single global mutex connection (or benchmark evidence shows no change is needed at current target scale); enterprises can choose local or S3-compatible storage per deployment with consistent permissions, verification, backup/restore, and regression coverage; default SQLite/local deployment and indexing/search/Q&A capabilities do not degrade.

P4: under explicit business triggers and acceptance load, failover-capable deployment, shared state, and task coordination are available; search and container orchestration land only for real bottlenecks or customer demand, never as complexity replacing product value.

## 12. Open-Source Reference and Contract Baseline Rules

### 12.1 Principles

1. **One primary reference per module.** A module (which may cover several P0–P4 items) has exactly one mature open-source project as its primary behavioral reference at a time, avoiding conflicting state machines, error semantics, or permission models inside one module. Adding a second reference requires splitting the module boundary and writing an ADR; silent mixing is prohibited.
2. **Standards/protocols take precedence over project implementation.** OWASP/NIST, RFCs, S3 API, SQLite/PostgreSQL official docs, systemd manuals, and similar sources are external contract baselines. When a reference project conflicts with standards, existing security/data contracts, or Section 9 no-degradation requirements, the standard/existing contract wins.
3. **Borrow behavioral contracts, not complexity.** Adopt state machines, interface boundaries, failure semantics, edge cases, and test scenarios. Do not introduce the reference project's language, database, or framework dependencies merely because it uses them.
4. **Other projects are not parallel design references.** Compatibility targets (MinIO, RustFS, AWS S3, Ceph RGW) only verify one S3 interface's implementation compatibility; they are not a second design source. Switching the primary reference requires an ADR and updated module contract card.
5. **Pin versions and check licenses.** Record project name, version/commit, reading date, and relevant sections. When only ideas/contracts are referenced, record citations as appropriate; before reusing code, verify license/distribution compatibility and keep attribution. Never copy GPL/AGPL/SSPL or other incompatible code into distributed artifacts.

### 12.2 Module-to-Primary-Reference Map

| Module | Covered plan items | Single primary reference | External standards/contracts | Boundary notes |
| --- | --- | --- | --- | --- |
| Users, tenants, permissions, and audit | P0-1, P0-2, P0-3, P1-1 session management, P2-1 groups, P2-3 identity/MFA | **WeKnora** (local source `pros/WeKnora`, version `0.9.1`, commit `91da83771`, checked 2026-12-15) | OWASP ASVS, Password Storage Cheat Sheet, Credential Stuffing Prevention, NIST SP 800-63B, OWASP Logging Cheat Sheet; OIDC/SAML/SCIM/TOTP when needed; existing `audit_logs` table and folder ACL contracts | Continue the existing WeKnora reference for password change/admin reset/session revocation, tenant members and invitations, four-role matrix semantics, separation of system admin and tenant admin, audit events/filtering/cursor pagination/retention, API key capabilities/scopes, quotas, etc. Keep the project's folder ACL, tenant isolation, and intent-recovery contracts; do not wholesale adopt WeKnora's organization sharing, ORM, bcrypt, email/Redis/MySQL dependencies. Where WeKnora's login path does not cover login-failure backoff, supplement with the security standards above without adding a second open-source design reference |
| Backup and restore | P0-4 | **restic** | tar/checksum manifest conventions, stopped-SQLite consistency, existing `tests/enterprise-backup-e2e.py` | Manifest/checksum/verify/restore-refusal/post-restore validation; do not introduce restic repository format, deduplication, or encrypted repository dependency |
| Web security headers | P1-1 non-session part | **Helmet** | OWASP Secure Headers, ASVS, CSP spec | Add only missing HSTS (TLS)/Permissions-Policy/API error headers; existing CSP and browser tests are current constraints; do not copy all middleware |
| Enterprise process supervision and operations | P1-3 | **systemd** | systemd.service(5), journald, logrotate(8) | Service lifecycle, failure restart, stop timeout, logs and health checks; personal CLI autostart is not the enterprise reference |
| Online data-source sync | P2-2 | **Airbyte** | Provider official APIs/SDKs, existing online-job permission/conflict/audit contracts | Borrow connector state, retry, incremental cursor, and conflict contracts only; do not introduce the Airbyte platform, and provider SDKs are not a second design framework |
| SQLite control-DB concurrency | P3-2 | **SQLite official documentation** (WAL, locking, `BEGIN IMMEDIATE`, busy timeout) | Existing `store.rs query_readers` pattern, current `rusqlite 0.37 bundled` | Solve this process's control-DB connection/transaction model only; do not mix PostgreSQL design into SQLite work; benchmark first |
| PostgreSQL optional backend (when triggered) | P3-3 | **PostgreSQL official documentation** | Transaction isolation, advisory locks, migration and backup/restore guidance | Create a separate module contract card and ADR only after decision gate; separate from SQLite work; no premature ORM rewrite |
| Object-storage abstraction | P3-4 | **Rust `object_store` crate** | S3 API specification, `StorageRef` contract | Unified local/S3 interface with streaming/multipart/checksum/retry semantics; MinIO, RustFS, AWS S3, Ceph RGW are compatibility test targets only, not parallel design references |
| Background jobs and coordination (when triggered) | P4-1 task/lock part | **River** | Transactional outbox, idempotency, lease/visibility timeout, PostgreSQL official locking docs | Borrow transactional enqueue, retries, leases, idempotency contracts; do not introduce Kafka/Temporal or similar heavy components |
| Distributed search (when triggered) | P4-2 | **OpenSearch** | Search alias/version switching, permission-filter contract, Section 9 fixed-corpus baseline | Enable only after measured single-node FTS5 bottleneck; do not use Elasticsearch/Meilisearch simultaneously as design references; switching requires ADR |
| Container orchestration (when triggered) | P4-3 | **Kubernetes / Helm official documentation** | Release artifact/configuration/health-check conventions | Provide delivery templates only after multi-instance and externalization prerequisites |

Note: P1-2 (source deployment and Docling guidance/docs) is not an architecture module requiring an open-source reference; it follows the existing launcher, release bundle, and documentation-site workflow. P2-4 (knowledge-quality feedback) selects its single reference and contract card only after a concrete requirement. SQLite and PostgreSQL are separate backend modules at different stages; switching requires an ADR boundary rather than mixing both implementations.

### 12.3 WeKnora Reference Scope and Adaptation Boundaries

The current enterprise edition already references WeKnora for users, tenants, and authorization. Continue using **WeKnora as the single primary reference** for this module; do not add Keycloak (identity) or GitLab (audit) as parallel design references. If Keycloak/GitLab are consulted for behavior checks, they are only external-standard implementation comparisons and do not change the module contract.

- **Pinned reference baseline:** `pros/WeKnora`, `VERSION=0.9.1`, commit `91da83771`; focus on docs `website-docs/03-features/01-tenant-auth.md`, `20-platform-admin.md`, `16-observability.md` and source `internal/handler/auth.go`, `system.go`, `audit_log.go`, `internal/types/tenant_member.go`.
- **Adopted contracts/flows:**
  - Self-service password change (verify old password; new password must differ), admin password reset, and revoking all sessions after change/reset; generated random initial passwords are shown only at creation and never logged/audited.
  - Separation of system administrators from tenant Owner/Admin; cannot disable/demote self or the last system administrator; disabling a member immediately revokes sessions.
  - Tenant member/invitation/role-change/invite-revoke/accept lifecycle and audit events; tenant-level and platform-level audit queries with `action`/`result` (maps to WeKnora's outcome)/`actor` filters, cursor pagination, and retention.
  - Design direction for session versioning/revocation, API key capabilities/scopes, storage quotas, and encrypted sensitive credentials where later needed.
  - Reference its Chinese/English documentation and test organization, especially admin-denial cases, cross-tenant isolation, and audit redaction tests.
- **Not adopted directly / requires project adaptation:**
  - Keep the project's Argon2 password hashing and existing session/Origin/Cookie checks; do not downgrade to the reference's bcrypt or JWT login protocol.
  - Reference its four-tier role hierarchy semantics and test approach, but **do not change the existing owner/admin/member roles or folder ACL in this round**; adding roles or a contributor tier requires a separate ADR and migration plan after P2-1 demand is confirmed.
  - Keep folder-level ACLs, tenant-separated SQLite, and `sag.sqlite`/control-DB schema; do not wholesale adopt WeKnora's organization/KB sharing model, database/ORM, or async-task framework. Future user groups extend this module's member/role/audit contracts.
  - Do not introduce email registration, OIDC, Redis, quota center, or other dependencies from the reference that are unnecessary for the current single-server LAN edition; if P2-3 needs them later, follow this module's contract and standards.
  - The inspected reference login path does not contain complete per-account failure backoff; P0-2's login throttling and login audit are supplemented per OWASP/NIST and included in this module's contract card/tests.
- **No automatic upstream drift:** Do not follow WeKnora upstream automatically during implementation; updating the reference version requires updating this contract card, recording commit differences, and rerunning contract tests.

### 12.4 Required Module "Reference Contract Card" Before Coding

Before coding a module, record in the change description or under `docs/acceptance/`:

- Module scope and covered plan items (may include several sub-items, but boundaries must be clear).
- Single primary reference project, pinned version/commit, reading date; external standard/official-doc sections.
- Adopted contracts/flows: state machines, interfaces, error semantics, transaction boundaries, retry/idempotency, permission/authorization boundaries, failure/recovery behavior.
- Explicitly rejected complex capabilities and why (prevent scope creep).
- Integration with existing code/DB/frontend/audit/permissions/intent-recovery mechanisms; cross-module interfaces use existing types/tables/APIs.
- Automated tests derived from reference contracts/standards; license verification record if code is reused.
- Impact and validation approach for Section 9 no-degradation of indexing and Q&A.

### 12.5 Rules to Prevent Reference Conflicts

1. If two candidate projects appear for one module, compare constraints and operational cost, select one, and record why the other was rejected in an ADR; never take half of each flow.
2. When the primary reference has multiple modes/options, choose the minimal mode matching current positioning and document it; do not enable its advanced enterprise/distributed capabilities by default.
3. Cross-module collaboration uses explicit internal contracts (e.g., identity produces audit events consumed by the unified audit module; storage provides one file interface). Reference-specific concepts do not leak into business code.
4. When a reference conflicts with existing contracts, preserve existing external contracts and security boundaries; update the module contract card and review rather than silently changing behavior.
5. Every phase's acceptance record includes the reference contract card, test results, and Section 9 baseline comparison. A reference project does not replace acceptance; reproducible project tests and criteria remain authoritative.

## 13. AI-Assisted Implementation Constraints (Anti-Hallucination and Scope Control)

AI may assist implementation, but must follow these rules; stop and report rather than filling gaps by guessing:

1. **Implement only the currently approved phase.** By default only P0 and P1 are approved for implementation. P2/P3/P4 are gated; do not implement PostgreSQL, S3, user groups, SSO, HA, distributed search, or Kubernetes/Helm unless the corresponding test/requirement evidence is recorded under `docs/acceptance/` and explicitly approved.
2. **Verify source before editing.** At task start, check that files, symbols, and behavior referenced here still exist; if the source differs, source wins and note the discrepancy. Never invent functions, tables, routes, or configuration keys.
3. **Test uncertain items first.** For concurrency, storage, indexing/search/Q&A, or security-header changes, run baseline/tests per Sections 2.2 and 9 first and save results; do not guess thresholds, SQL, paths, or migrations without evidence.
4. **Fix contracts before coding.** Before adding routes, CLI commands, schema columns, response formats, error codes, or environment variables, record them in the reference contract card/APIs and review; do not invent one set in backend and another in frontend. Sync public behavior to Chinese and English `docs-site/content/docs/` and this plan.
5. **Reference projects are behavioral references only.** Do not copy code from WeKnora or other references; verify licenses separately before any reuse. Do not replace existing Argon2, Cookie/Origin checks, SQLite, folder ACLs, or intent recovery because a reference project uses bcrypt/JWT/ORM/Redis/MySQL.
6. **No unnecessary dependencies.** Before adding a Rust/Node dependency, check existing `Cargo.toml`/`package.json`, maintenance status, license, and build impact; use existing capabilities or the standard library when sufficient.
7. **Acceptance must be reproducible.** Every change includes unit/integration/browser/E2E tests, executed commands and results, and Section 9 no-degradation comparison; unrun or failing items must be listed explicitly, never marked as passed.
8. **Stop and ask on ambiguity.** If implementation conflicts with this plan, requires changing priorities/module boundaries/data models, or has unclear security semantics, ask a concrete question and wait rather than expanding scope or silently changing existing contracts.
