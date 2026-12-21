# Super-SAG Enterprise Evolution Plan (P0–P4)

[简体中文](../zh-CN/企业版演进实施计划.md) · [Documentation index](README.md)

Draft 2026-12-15 · Revised 2026-12-17 · Source baseline `d632186` on `feature/enterprise-tenants`

**P0 and P1 specification F1.1 is frozen. Features and capacity await acceptance.** Section 2 records current behavior. Follow Section 8 for sequencing and [baseline appendices A–D](enterprise-p0-p1-baseline.md) for parameters, transitions, commands and error codes. P2–P4 remain conditional. See the [enterprise guide](../../docs-site/content/docs/enterprise-web.en.mdx) and release evidence for shipped behavior. [Section 12.3](#123-weknora-reference-scope-and-adaptation-boundaries) maps accounts, tenants, permissions and audit to their sole primary reference, WeKnora.

## 1. Product direction and priorities

The enterprise edition runs on a Linux LAN server. Its browser workspace shares the personal edition's interface and retrieval engine. Teams should be able to work concurrently, find all authorized material and verify factually correct answers against the originals. Membership and folder permissions also govern API, MCP and Agent access. Operators must be able to recover documents, history and access boundaries after a failure.

**Start with three tasks.** Fix the expected answers for a regression corpus, measure real browser concurrency and rehearse a stopped-write backup and isolated restore. Establish those baselines before changing accounts, audit behavior or database schemas. Check every phase for unauthorized access, data loss, misleading citations and concurrency regressions.

| Phase | Work | Entry criteria |
| --- | --- | --- |
| P0 | Answer and concurrency baselines, SQLite maintenance review, recovery, accounts and audit | Start with P0-0. Verify recovery before upgrading existing data |
| P1 | Address measured connection limits, web security, deployment and monitoring | Prioritize by P0 impact and address reproduced blockers promptly |
| P2 | Groups, connectors, organizational identity, feedback and resource quotas | Decide independently on customer demand or measured resource risk |
| P3 | Control database tuning, optional PostgreSQL and optional object storage | Evaluate separately under Section 8. Keep SQLite and local files by default |
| P4 | Failover, multiple instances, distributed search and orchestration | Confirm availability or scale targets and check each prerequisite |

Preserve tenant isolation, folder ACLs, version invalidation, recovery intents and local parsing. Verify personal mode whenever shared code changes. Apply the reference mapping and exceptions in Section 12. Defer a general collaboration suite and plugin marketplace until there is demand.

## 2. Source Verification and Evidence Classification

### 2.1 Change Items and Source Evidence

| Plan item | Current source facts | Evidence level | Decision |
| --- | --- | --- | --- |
| P0-0 Workspace concurrency | `src/WebApp.svelte` polls the session. `src/lib/enterprise-connection.ts` opens an event stream after tenant selection. Each HTTP/1.1 listener in `core/src/http_api.rs` and `core/src/http_api/enterprise.rs` has 64 connection permits by default and drops new connections when full. The direct HTTPS limit is configurable at deployment | Source verified. See the [F1.1 progress record](../acceptance/2026-12-18-enterprise-f1.1-progress.md) for measurements | Separate users, pages, connections and throughput in Section 3 |
| P0-0 Answer quality | `tests/enterprise-five-villages-qa-browser.cjs` records answers, source matches and history flags. It can catch a per-question error and still exit normally | Source verified | Check facts and target citations per question in Section 9 |
| P0-1 Password lifecycle | `control.sql` stores password hashes and session versions. `control/platform.rs` supports account creation, freezing and reactivation. Enterprise routes lack password change and reset | Source verified | Keep Argon2 and reuse current login and session versions |
| P0-2 Login protection and audit | `passwords: Semaphore::new(2)` in `enterprise.rs` limits concurrent password checks. `control.rs::sign_in` verifies credentials and starts sessions without counting consecutive failures or auditing logins | Source verified | Keep concurrency limits and add account cooldown and audit |
| P0-3 Audit query/export | `control.sql` has `audit_logs` written in many business transactions, but enterprise HTTP routes, platform APIs, and frontend have no audit query/export entry | Source-confirmed gap | P0; validate query/index performance with synthetic data |
| P0-4 Backup/restore tooling | `scripts/enterprise-launcher.py` actions are only `start/stop/restart/status/certificate`; `app.sh` has no backup command; docs provide manual `tar`; `tests/enterprise-backup-e2e.py` already covers stopped manual backup/same-path restore | Source-confirmed no tooling; manual flow tested | Build tooling/verification on top of existing flow |
| P1-1 Security headers | `core/src/http_api/web.rs` sets CSP, no-referrer and nosniff. `core/src/http_api.rs` sets no-store on common JSON responses and errors using the same helper. Enterprise downloads set nosniff and no-store | Partial coverage | Check individual response types |
| P1-1 Session management | `enterprise.rs` has current session view and logout only; no session list/other-device logout; cookie lifetime 12 hours | Source-confirmed gap | Minimal view/revoke in P1; no complex device management yet |
| P1-2 Deployment and Docling guidance | `app.sh` only says use an enterprise bundle containing Docling when missing; docs cover building/importing; `main` vs enterprise source vs bundle distinction is explained but easy to misread | Source/docs confirmed | Improve error next steps and docs |
| P1-3 Supervision and health | `scripts/enterprise-launcher.py` detaches the server, appends to enterprise.log and checks the HTTPS home page and new logs on startup. Ongoing diagnostics, restart and rotation are missing | Source verified | Separate process presence, readiness and health |
| P2-1 User groups | `control.sql` `folder_permissions.principal` allows only `user` or `tenant_all`; no group/department tables | Source-confirmed gap | P2 demand-driven |
| P2-2 Data sources | `docs-site/content/docs/enterprise-web.mdx` states online sources are being integrated item by item, Feishu/Lark unavailable, API source verified with mock interface | Docs-confirmed | Complete external integration by customer priority |
| P2-3 Identity and P2-5 quotas | No organizational identity integration or tenant resource quotas found | Source review | Separate work items |
| P3-2 Control database | `core/src/enterprise/control.rs` uses one `Mutex<Connection>` for reads and writes with WAL. Tenant `store.rs` has 65 lazy `query_readers` slots, 0 for fast search and 1–64 for statistics | Serialized access, impact unmeasured | Measure wait and hold time |
| P3-3 PostgreSQL | Currently SQLite only. `store.rs::enterprise_index_active` and the launcher depend directly on `control.sqlite` | Source verified | Prototype must include startup and index publication |
| P3-4 Local and S3 | `managed_files.path`, `roots`, `documents`, CLI registration and conversions depend on local paths | Source verified | Exercise objects and local working copies end to end |
| P4 Availability | Single server, local disk and in-process schedulers. Tenant `sag.sqlite` also holds conversations, drafts and synchronization state | Source verified | Define all state required for takeover |

### 2.2 Evidence and open questions

- In the review, the original `control.sql` schema held 100,000 synthetic audit rows for 20 tenants. One tenant returned 5,000 unique rows over 100 descending pages of 50 with no gaps. A rare action and result filter scanned the table on the first page. An experimental composite index in memory changed the plan to an index lookup. Compare real filter distributions and write costs before choosing indexes.
- Using the 0.1.3 CLI in a source layout, `import-docling` on an empty directory failed because the instance was uninitialized. Staging a simulated component before `init` succeeded. This checked startup order only. Verify real document parsing separately.
- The SQLite source ID in the 0.1.3 Linux x86_64 CLI matches 3.50.2. The [SQLite WAL documentation](https://www.sqlite.org/wal.html#the_wal_reset_bug) describes a rare WAL-reset issue during concurrent writes or checkpoints across connections and fixes including 3.50.7 and 3.51.3. In P0 inspect actual builds, patches and writer paths, assess an upgrade separately and verify recovery and read/write compatibility. No instance corruption was observed. Upgrading the dependency leaves the application mutex in place.
- Capacity, control database contention and new header compatibility still need measurement. Compare against the original behavior under identical conditions. Evaluate external backends only when Section 8 criteria apply.

## 3. P0 Establish concurrency and answer baselines, then protect data and accounts

### P0-0 Browser concurrency and answer baselines

**Define each unit.** Count signed-in accounts, concurrently active accounts, pages with a selected tenant, persistent connections, in-flight requests, arrivals and completions per second separately. One account may open several pages. Foreground pages try to refresh their session every 2.5 seconds, skipping refreshes when busy or waiting on a prior refresh. Each page with a selected tenant also holds an event stream (SSE) with an idle heartbeat and access check about every 10 seconds.

For 100 independent foreground pages with no timer throttling or skips, session polling alone would generate about 40 requests per second in addition to 100 persistent streams. The default 64 permits on one listener also serve login, search, uploads and Q&A. At that limit the listener cannot sustain all 100 streams. **64 is the default connection limit. 100 is a test tier. Supported user capacity remains unmeasured.** Set `SAG_ENTERPRISE_TLS_CONNECTION_LIMIT` to configure direct HTTPS. Test direct HTTPS and proxied loopback HTTP separately, record the applied limit, and count connections on both sides of the proxy.

#### Workloads

Use [Appendix A](enterprise-p0-p1-baseline.md#a-load-and-acceptance-parameters) for matched isolated runs. Combined acceptance requires 1, 10 and 30 pages. Probe 60 and 100 pages. Use real browsers for sign-in and tenant selection. Record supplemental protocol traffic separately. Run common workloads on the legacy version first. Test added capabilities separately when available and explain inapplicability on the old build.

| Scenario | Actions | Observe |
| --- | --- | --- |
| Idle and reconnect | Use one tenant, several tenants and multiple tabs per account. Enter, refresh, briefly disconnect and recover | Connection failures, SSE survival and reconnects, skipped polls, history and permission refresh |
| Login and throttles | Separate normal login, rule boundaries and shared-egress bursts. Count throttled legitimate traffic as failures | Password slots, 429 reasons, success and time to usable screen |
| Mixed activity | Beyond natural polls, add 20 business reads, 2 switch writes and 1 key search per second plus Q&A and downloads. Audit follows business calls | End-to-end latency, actual completions and control reads and writes |
| Tenant interference | A uploads, converts and indexes while B browses, searches and asks. Swap and retest. Separately add audit export after P0-3 | Tenant waits, first token and completion, disk, backlog and availability |
| Revocation and overload recovery | Revoke access during download, streaming answers or sync. Increase load to the first failed tier, then reduce and retest | Old requests stop producing protected output, tasks stay unique, resources drain, recovery time |

#### Diagnosis and pass criteria

1. Measure admission, TLS, event streams and password computation first. Separate authorization, control lock wait and hold times, SQL execution and commit, tenant database, file operations, conversion, retrieval and model latency. Account for key usage timestamps and audit writes during Key authentication and repeated authorization per download chunk of up to 64 KiB. Record CPU, memory, open files, disk latency, queue depth and oldest wait.
2. For each tier, tenant and operation, report sample size, P50/P95/P99, success rate, timeouts, refused connections, unexpected errors, retries and `SQLITE_BUSY`. Include failures before HTTP is established. Count expected denials separately. Busy or throttled responses to legitimate users affect availability. Flag unreliable percentiles on small samples. Report initial attempts and final results after retries.
3. Use A3 for denominators, timing, sample thresholds and controls. Report the highest contiguous passing tier and first failed tier with untested and blocked reasons. **Baseline collection may document failures. Failed tiers cannot support capacity claims.**
4. If admission saturates first, follow P1-4. If control lock waits dominate latency, confirm under P3-1 before evaluating P3-2. Change one major factor at a time and repeat the same load.
5. Build the Section 9 set of questions and expected answers in parallel. Repeat affected tiers after P0/P1 changes to connections, login, authorization, jobs or audit traffic. Repeat the full matrix before storage decisions. Save commands, parameters and redacted results in `docs/acceptance/`.

**Report capacity by scenario, tier and tenant.** Distinguish highest passing, first failing and untested tiers. Attach client and server timelines.

| Scenario and tenant | Target pages / established pages / stable streams | Target / sent / completed requests per second | Concurrent answers / jobs | P95 / P99 per operation | Failures and causes | Revocation and recovery times | Verdict and evidence |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Pending | — | — | — | — | — | — | Untested |

### P0-1 Credential lifecycle

1. **One regular password.** Keep `init`, web provisioning and operator CLI `add-user`. Web and CLI can sign in directly after creation or reset. P0 and P1 exclude temporary passwords, mandatory first-login changes and restricted sessions. Creation and reset never echo passwords.
2. **Self-service change.** Verify the current password and confirm a different new password. When an administrator assigns a password, advise the recipient at handoff to change it promptly. The administrator could use that account until the change. Administrator status alone grants no document access.
3. **Lost password.** A system administrator must verify the recipient and reauthenticate before resetting another account. Reject admin self-reset. For loss of sole administrator access follow [Appendix B1](enterprise-p0-p1-baseline.md#b-account-and-job-transitions) offline recovery. Record actor, target and result.
4. **Concurrency and upgrade.** Keep Argon2 and compute outside locks. Recheck versions, rights and state inside the transaction. Update hash, `session_version`, sessions, affected grants and audit atomically. Require fresh login after change or reset. Preserve existing passwords and enabled states on upgrade. Verify compatibility and rollback under C3.

| Action | Browser and CLI | API/MCP and jobs |
| --- | --- | --- |
| Routine self-service change | Invalidate all prior logins for the user immediately | Keep independent grants and prompt a key and job review |
| Administrator reset or suspected compromise | Reset invalidates all target logins and preserves freezes. Freeze before resetting suspected compromise | Revoke keys and disable related jobs under B2. Original creators resume individually after review |
| Freeze account | Invalidate globally. Web operations protect governance. The operator CLI can pause affected tenants under existing rules | Revoke keys and disable jobs. Reactivation cannot restore old keys |
| Leave tenant or lose folder access | Limit effects to the affected scope. Rejoining creates a fresh membership | Revoke former membership grants on departure. Recompute folder visibility and stop unauthorized operations |

**Acceptance** covers direct sign-in after creation, self-change, admin reset including while frozen, unfreeze, two devices, multiple tenants, web and CLI, concurrent old-password login and reset, and sole-admin recovery. Verify invalidation of old values and logins and traceability of successes and failures without passwords. Apply Section 10 to in-flight requests.

### P0-2 Consecutive login failures and audit

- After 5 consecutive wrong passwords for one account, pause new checks for 30 seconds. Reset on expiry or success. Web, CLI and actor reauthentication share the B3 account counter.
- Keep the existing 2 password slots. Distinguish account cooldown from service saturation under D1. Exclude exponential backoff, per-IP throttling, proxy client identification, CAPTCHA, Redis and permanent lockout from P0 and P1.
- Use the same credential error and cooldown rules for unknown accounts, frozen accounts and wrong passwords. Record successes, failures and denials in platform audit. Log only the masked TCP peer network, which may identify a proxy. Never use it for throttling.
- **Acceptance** covers timing boundaries, concurrency, cleanup, both 429 responses and audit under A2.5, B3, D1 and D2. Other accounts sharing an egress can sign in during one account’s cooldown.

### P0-3 Minimal audit query and export

1. Define events before implementing P0-1/2. Preserve action names and `result` values `ok/failed/denied`. Separate authentication, authorization and business completion. Legacy ok events from `api_key_scope` prove only key authentication. Commit successful changes with the operation. Persist failures and router throttles independently. Check rollback visibility, alerts on audit write failures and bounded overload behavior.
2. [Appendix D](enterprise-p0-p1-baseline.md#d-interfaces-and-acceptance-decisions) defines actors, redaction, retention and write failures. Tenant owners/admins see only their tenant. System administrators use the separate platform route.
3. JSON sorts by descending ID and returns `{items,next_cursor,snapshot_max_id,snapshot_id}` on the first page. Bind subsequent pages to authorization, filters and snapshot. Restart the query after invalidation by retention.
4. `format=csv` uses identical permissions, filters and ceiling. Reauthorize by batch and check again before output. Export events stay outside the snapshot. Require completion marker and client verification before delivery. Defer external SIEM integration.
5. **Acceptance** covers at least 8 event classes including login failures, throttles, membership, folder permissions, original deletion, restore, model settings, Docling and data clearing. With 100,000 synthetic rows check platform and tenant filters, concurrent inserts, cancellation on demotion, no gaps or duplicates, matching query/export IDs and redaction. Compare `EXPLAIN QUERY PLAN` and write costs before adding indexes.

### P0-4 Backup and restore tooling

| Proposed command | Execution requirements |
| --- | --- |
| `./app.sh backup --output <archive.tar>` | Stop service. Before any open that might update the schema, take a maintenance lock excluding server starts, supervisor restarts and direct CLI writes. Hold it through archival. Refuse pending operations with recovery guidance |
| `./app.sh verify-backup <archive.tar> --sha256 <hash>` | Work without an existing instance and leave data unchanged. Check provenance, manifest, version, entry types, path boundaries, sizes and hashes. Checksums alone establish content consistency |
| `./app.sh restore --archive <archive.tar> --sha256 <hash>` | Dispatch before launcher checks for an existing instance. Require the same version and original absolute path with an absent or verified empty, non-link target. Check space, exclude writes and overwrites, stage and verify before switching and preserve rollback on interruption |

Stream the archive outside the data directory with mode 0600. Include instance markers, control and tenant databases, originals, indexes, settings, credentials, TLS and shared Docling. List version, time, absolute path, sizes and digests. Follow [Appendix C](enterprise-p0-p1-baseline.md#c-backup-restore-and-rollback) for durable maintenance, version matching, interruption, review, release and rollback. Manual fallback preserves isolation. Define separate consistency procedures for S3 and external databases in Section 6.

**Restore in isolation.** A snapshot cannot reveal later revocation. Block business access and scheduling until release. Revoke old sessions and all restored keys. Review passwords, permissions, external credentials and certificates separately under C2. Keep uncertain access blocked. Resume jobs individually under B2 after release.

**Acceptance** extends `tests/enterprise-backup-e2e.py` and retains administrator, credentials, CA, tenant isolation, component and second-instance checks. Cover concurrent maintenance, corrupt or missing entries, low disk, interrupted retries and overwrite refusal. Revoke after backup and then restore. Old sessions, keys and passwords invalidated after backup must fail, jobs must stay paused and unauthorized members must be denied. Download and hash originals with SHA-256, search their content and reopen historical answers and citations after fresh login. Fail with nonzero status and no secrets in output.

## 4. P1 Connection capacity, security and operations

### P1-1 Security headers and session management (narrowed to gaps)

- Inventory static pages, successful and failed JSON, downloads, event streams and proxy paths. Preserve CSP including `frame-ancestors 'self'`, `Referrer-Policy: no-referrer` and nosniff. Add `Permissions-Policy: camera=(), microphone=(), geolocation=()` to HTML and static responses. Ensure nosniff and no-store on API JSON and errors. Exclude stack traces, internal paths and credentials.
- Send `Strict-Transport-Security: max-age=31536000` only over direct TLS or verified HTTPS, without preload. Under [RFC 6797 Section 8.1](https://www.rfc-editor.org/rfc/rfc6797#section-8.1) browsers do not retain HSTS for IP literals. On the default LAN IPv4 path test direct computer and phone access, CA trust and certificate renewal. Verify HSTS separately with a domain. Preserve Host/Origin checks on proxy and loopback paths.
- Add own-session listing and revoke-others under D1. New Cookies and server sessions share one lifetime setting, default 12 hours. Revoked sessions return `401 sign_in_required`. Test with password changes and resets.
- **Acceptance** exercises login, Markdown, Mermaid, HTML, images, fonts, uploads, downloads, search and Q&A in a real browser with no new CSP violations. Inspect streaming and error paths.

### P1-2 Source deployment and enterprise documentation

Distinguish personal `main`, enterprise source and the release bundle in both READMEs and both enterprise deployment pages. Keep nonzero exit on missing components and provide actionable guidance matching instance state.

| Scenario | Sequence |
| --- | --- |
| New installation from release | Verify and extract the bundle with Docling, then run `./app.sh init` and `./app.sh start` |
| New installation from enterprise source | Prepare frontend dependencies and development CLI. Build the complete component for the target architecture into `enterprise-components/docling` or set `SAG_ENTERPRISE_DOCLING_BUNDLE` to the component directory, then init and start |
| Existing instance | Confirm the original data directory, stop and back up. For an explicit update use `./app.sh enterprise --data-dir <directory> import-docling --component <component-directory>` with the matching bundle component. Avoid repeating init |

**Acceptance** follows both languages for both new installation paths from empty directories. Test missing components, interrupted initialization recovery and existing-instance updates. `import-docling` requires an initialized instance. Verify commands and the documentation build.

### P1-3 Process supervision, log rotation and health checks

- With a systemd unit installed, let it track the foreground service and have `app.sh` delegate lifecycle commands. Otherwise use the launcher. Retain certificate, component, instance and C1 checks in both modes. On abnormal exit systemd retries after 5 seconds with at most 3 starts per 60 seconds. Suppress automatic starts during normal stops and maintenance. Rotate `enterprise.log` at 50 MiB in both modes, keep 5 archives and verify reopening.
- Preserve the process-presence meaning of `./app.sh status`. `app.sh build` depends on its exit code and must refuse to build while even an unhealthy server is running. Retain HTTPS and log readiness checks. The proposed unauthenticated `GET /enterprise/health` liveness probe retains Host validation, returns only 200 and `{"status":"ok"}` and skips the database. Distinguish admission saturation from process exit.
- Extend local `./app.sh diagnose` from P0-4. When the maintenance phase permits startup, check process, readiness, instance lock, directory writability, database, Docling, disk and queues. Return nonzero with reasons on check failure, free space below 10% or below 1 GiB, connection saturation or queue timeout. Return 0 when healthy. Break down use, waits, rejections and retries by tenant without content or credentials.
- **Acceptance** tests crash restart, normal stop, ongoing logging after rotation, low disk, permission failures, unavailable components and saturated connections. Local diagnostics return nonzero on faults while build and backup still identify a running service. Diagnostics recover after remediation.

### P1-4 Workspace connections and concurrency

If P0-0 proves admission blocks a required tier, prioritize repair. Record the limit if only probes fail. Verify resource limits and recovery in both cases. Measure before selecting production connection, in-flight and queue limits. Before changes record current, proposed and rollback values with memory and file descriptor budgets. Change one major factor at a time.

- **Connections and queues.** Budget separately for event streams, streaming answers, file transfers, short requests and health checks. Bound connections, in-flight operations, queue length and maximum waits within file descriptor, memory and CPU budgets. Leave headroom for login, revocation and normal interaction. Once tenant identity is known, prevent a single tenant from exhausting shared resources.
- **Disconnect and reconnect.** Evaluate coalescing duplicate polls, staggering reconnects and limiting retries. Revalidate sessions, tenant, folder access and history on reconnect. Preserve server-side authorization checks. Reclaim resources on disconnect, cancellation and timeout. Check retry outcomes by operation ID for writes such as file replacement.
- **Acceptance.** Retest the failing tier, steady state, bursts, local overload and recovery under A3. Revoked sessions cannot receive protected content. Loss of folder rights stops affected output while preserving other authorized access. Check diagnostics, resource reclamation, tenant success and tail latency.

## 5. P2 Respond to customer needs or resource risks

Assess each item independently. Confirm scenarios, impact and acceptance criteria before implementation.

### P2-1 User groups and batch folder authorization

Current roles are tenant owner/admin/member, with folder grants for specific users or the whole tenant (`folder_permissions.principal IN ('user','tenant_all')`). Works for small teams; per-user grants become costly for departments/projects.

Trigger: customer needs department/project-group batch grants, or member count makes per-user grants unmanageable.

- Introduce an explicit group principal and preserve the existing whole-tenant meaning of a missing `member_id` in legacy grants. Combine user, tenant and group grants only at the nearest custom ACL boundary, taking the highest effective level there. Parent group grants must not cross into independently governed children. Initially retain at least one active directly assigned manager per custom folder.
- **Acceptance** covers joining, leaving, group deletion, re-invitation, freezing, tenant suspension, parent/child isolation and overlapping grants. Audit changes and update the ACL version. Check old sessions, keys, in-flight jobs, citations and notes can no longer expose revoked material.

### P2-2 Enterprise data sources

- Complete external integration for online sources in priority order based on customer demand.
- Keep Feishu/Lark restrictions documented and displayed while unverified; do not present unverified connectors as supported.
- Preserve creator tenant identity, target-folder write permission checks, conflict preservation, and audit behavior.

Each released connector requires evidence from a real external service. Exercise creator departure or demotion, target folder access changes, credential expiry, disabling LAN access, conflicts, incremental retries and restart. Check repeated jobs preserve member edits before updating bilingual support documentation.

### P2-3 Identity and security integrations (on demand)

- Prefer standard OIDC/SAML when connecting to organizational identity; LDAP/AD/SCIM only when the customer environment requires them.
- Add MFA when stronger login protection is needed; TOTP first, then hardware keys.
- Integrate organizational identity on demand. The default single-server installation requires no external identity service.

### P2-4 Knowledge quality feedback (optional)

- If user feedback requires it, add answer feedback/issue marking or source correction connected to existing citation verification and converted-draft editing.
- Start with lightweight recording and statistics. The feedback interface can wait. Fact and evidence checks begin in P0-0.

### P2-5 Tenant quotas and job scheduling

Measure storage growth, active jobs, queue waits and rejections by tenant in P1. If requested or if a tenant repeatedly starves others, assess storage, upload, indexing and conversion limits independently of SSO. Size limits from measurements and define over-limit messages, cancellation and resource reclamation after restart. Repeat the P0-0 interference test, checking that lightly loaded tenants meet targets and retries do not count twice.

## 6. P3 Choose concurrency and storage changes by bottleneck

P3 improves concurrency, storage choice, and extensibility while keeping SQLite + local disk as the default. **No data migration assumption and no mandatory PostgreSQL.**

```text
Default single-server: SQLite + local files + local Docling
Optional expansion: SQLite or PostgreSQL + local files or S3 + local/shared Docling
Multi-instance: shared control plane + shared storage + task/lock coordination (P4)
```

### P3-1 Repeat P0-0 and identify the bottleneck

P0-0 owns the initial measurement. Repeat it on the candidate including added audit activity, real polling and event streams. Compare idle, mixed and high-load tail latency. Report browser end-to-end and control database times separately. If admission, password computation, file operations, conversion or model latency bind first, address that stage and retest. Keep the default implementation without evidence of control database blocking.

Reuse Appendix A3. Control authentication and permission read P95 ≤ 50 ms, control write transaction P95 ≤ 100 ms, unexpected failures < 0.1% per legitimate operation. Include lock wait for both reads and writes and separate password work and networking. Collect these workload-specific metrics starting at P0-0.

### P3-2 Control database concurrency

Proceed only if P3-1 attributes observable blocking or write failures to the global mutex. Evaluate each change at the same load.

1. Evaluate one writer with a bounded read-only pool. Keep `BEGIN IMMEDIATE` and open readers lazily. Apply lazy management from `store.rs` and size the pool and wait limits from data. Record pool waits, lock hold times, timeouts and cancellations. Keep internal errors private.
2. Reduce slow work first. Move hashing, large file preparation, networking and bulk serialization outside critical sections. List file steps that must stay synchronized with publication. Uploads in `library.rs` take a control transaction before accessing the tenant database. Conversion publication in `store.rs` independently reads control state during a tenant transaction. Define a common lock order and avoid wrapping cross-database calls in one mutex.
3. Preserve staging, intent recording, final authorization and ACL version checks, revision and hash verification, publication, audit and recovery. Define when readers see changes. [WAL readers hold snapshots](https://www.sqlite.org/isolation.html). Keep related reads consistent and recheck current committed permissions before output or commit using a fresh view.
4. In `tests/enterprise-file-crash-e2e.py` interrupt after intent, file publication, tenant commit and control commit. Add replacement, revocation and same-operation retries. Cover all eight intent types and pause only the affected tenant. Check originals, citations, audit and absence of repeated jobs.

**Acceptance** compares P95/P99, CPU, throughput, lock waits and per-tenant errors at identical load. Require no unhandled `SQLITE_BUSY`, deadlock, authorization regression or data corruption. Repeat membership, session, permission and Section 9 checks. Retain the single-server default and record the decision if benefits are unmeasurable or regressions occur.

### P3-3 PostgreSQL as a conditional optional backend

When any PostgreSQL criterion in Section 8 is met, start with a control-plane prototype. SQLite remains the default. Retain tenant `sag.sqlite` and FTS5. PostgreSQL can operate with local files and one instance.

1. Inventory all 23 control tables. Assign one writer for users, sessions, tenants, membership, folder grants, keys, audit, network policy, jobs, idempotency and 8 recovery intent types. Define interfaces around transactions such as changing grants, recording an operation and completing recovery. Isolate rusqlite types and SQL incrementally.
2. Address instance validation in `scripts/enterprise-launcher.py` and direct reads by `store.rs::enterprise_index_active`, including indexing, publishing conversions and binding document revisions. Test in isolation with no legacy `control.sqlite` present to rule out stale authorization reads.
3. Exercise last-administrator protection, ownership transfer, revocation and same-operation retries with concurrent transactions. Define uniqueness constraints, locks and retries. Use idempotent intents or an outbox across databases. Avoid cross-engine transaction assumptions and long-term dual writes to any logical table.
4. Define write quiescence, cutover, export/import, backup, upgrade and rollback commands. Reconcile counts, relationships, versions, grants, credential state and file digests. Account for writes made since cutover before rehearsing rollback.

**Acceptance** on both backends covers startup, sign-in, folder permissions, upload, indexing, retrieval, reopening conversations, refusing publication when a tenant or folder is disabled mid-conversion, restart recovery and Section 9. Meet predeclared capacity targets. Personal mode and default enterprise deployments run without PostgreSQL. Stop expansion if the prototype fails.

### P3-4 Dual local and S3-compatible object storage

Select local disk or S3 per deployment first, optionally per tenant. Give each revision one authoritative locator. Existing data needs no advance migration.

1. **Unified storage reference model**
   Current affected persistence includes `managed_files.path` defined in tenant `sag.sqlite` by `library.rs::database` (plus related original read/download/replace/delete/restore paths). Abstract the file-operation interface first, then extend storage reference fields:
   - `storage_backend`: `local` or `s3`
   - `local_path`: path relative to the enterprise data directory (read legacy absolute paths for compatibility)
   - `bucket`, `object_key`: S3 location
   - `size`, `sha256`, optional version identifier

   Enforce exactly one valid locator per row in DB constraints and code.

2. **Unified file-storage interface**  
   Expose open, stream write, range read, delete, copy, verify, list and cleanup operations. Use standard S3 APIs. MinIO, RustFS, AWS S3 and Ceph RGW are candidate compatibility targets.

3. **Object keys and tenant isolation**  
   Organize keys by tenant prefix and stable file identity/revision/content hash, not display filename alone; use streaming uploads, validate size/SHA-256, and prevent symlink/path-traversal/cross-tenant access.

4. **Per-deployment configuration**  
   Default `local`; enterprise users can enable S3 endpoint, bucket, region, credential references, HTTPS. Credentials live in protected configuration/Secret storage, never business tables or logs.

5. **Backup/restore and lifecycle**  
   Local deployments use P0 stopped-service backup. S3 deployments document DB snapshots plus bucket versioning/replication/object manifest verification and DB/object consistency. Distinguish recoverable removal from permanent deletion.

6. **Compatibility verification**  
   Once triggered under Section 8, run the same tests against at least two real S3 implementations. Cover streaming, multipart upload, range reads, verification, deletion, concurrency, outage retries and tenant isolation. Use test doubles for fault injection only. Claim support only for verified products and versions.

7. **End-to-end verification**
   Separate file ID, revision and digest from object location and local working copies. Exercise upload, conversion, indexing, cache eviction and rebuild, replacement, original download, note citations, revocation and restore. Define CLI registration for pre-positioned files. Existing local files remain readable and backed up. Keep cache paths out of permanent references.

Acceptance criteria

- Pass both object API and end-to-end prototypes before changing all paths.
- Local upload/read bytes and SHA-256 match; S3 streaming upload/range read/delete/retry pass; cross-tenant object keys inaccessible.
- Default `local` adds no dependency and passes Section 9 no-degradation; S3 mode passes permissions, citations, notes, backup/restore.
- Credentials never appear in logs/errors/frontend; backup/restore detects DB/object reference mismatch.

Not doing:

- existing local files are not auto-migrated; provide a separate verified tool only if requested;
- default single-server deployment does not require an object-storage service;
- object storage is not a shared disk for SQLite database files to bypass control-DB concurrency.

## 7. P4: HA, Distributed Search, and Kubernetes/Helm

Assess evidence and demand separately under Section 8. P4 does not block current 0.1.x releases.

### P4-1 HA and multi-instance

Agree on a recovery time objective (RTO) and acceptable data loss window (RPO). A promise of zero committed data loss requires RPO zero and reconciliation against committed operations. A read pool or PostgreSQL alone cannot establish failover readiness.

1. Inventory takeover state. `sag.sqlite` holds conversations, drafts, preferences, sync progress, file revisions, operation records and note dependencies. Separate rebuildable indexes from durable state. Recover control and tenant databases, originals, conversions, configuration and credentials to a consistent point. Never share WAL files directly across hosts.
2. Rehearse single-active failover first. On primary loss or network partition, fence the old writer before the standby takes over. Verify restore, upgrade, readiness and failback. Suspend writes if exclusive ownership is uncertain.
3. Classify sessions, rate limits, revocations, history locks, transient graph state and schedulers for sharing, reconstruction or invalidation. Use leases and idempotency keys for shared jobs. Verify retries avoid duplicate writes and charges and preserve intents. Specify Docling per node or as a worker. Provide clear dependency errors and deny access on uncertain authorization.
4. Evaluate stateless web replicas only after failover passes. With local tenant databases, pin tenant routes and write ownership. Shared search still requires coordination of tenant business state.

**Acceptance** injects process exit, network partition, old primary return and job interruption. Within agreed RTO and RPO verify consistent data, correct permissions and reopenable history and citations. Repeat P0-0 and Section 9.

### P4-2 Distributed search cluster

Introduce Elasticsearch/OpenSearch/other search/vector services only when evidence shows: single-tenant index size/concurrency exceeds single-node FTS5 latency; multiple instances must search the same tenant concurrently with replicas; existing SQLite search maintenance/scaling becomes a real bottleneck.

Define compatibility for queries, permission filtering, Chinese tokenization/scoring, citation positions, and version checks before migration; never change permission boundaries or citation accuracy when replacing search.

Once Section 8 criteria apply, compare recall, ranking, permission scope and citation positions against the old backend on a fixed corpus and query set. Require agreed targets before rollout and retain single-server FTS5 by default.

### P4-3 Kubernetes/Helm

Last. Provide Helm/Kubernetes delivery only when services are split into stateless web, independent workers, external DB/object storage, and a customer genuinely needs orchestration/elastic scaling. Keep `app.sh`, systemd, and release packages for single-server and mid-size customers.

## 8. Sequence and Decision Gates

### 8.1 Near-term sequence

1. **P0-0** Pin samples and environment, run common workloads in A and D4 and review SQLite maintenance risk. Record failures. Repair confirmed mandatory admission blockers first and retest without moving schema changes forward.
2. **P0-4** Provide read-only maintenance diagnostics first. Rehearse quiescent backup, offline verification, isolated restore, revocation review and rollback on a legacy schema copy. Only then migrate a copy under C3.
3. **P0-1, P0-2, P0-3** Unify events and failure handling under D2 first. Deliver passwords, login protection and audit query and export. Add capability-specific tests as each lands and repeat common load.
4. **P1** Finish session and header changes, setup, supervision, monitoring and admission validation. Run combined acceptance under A and apply Sections 9 and 10 to the release candidate.

**F1.1 revision (2026-12-17).** F1 specified 60 requests per source per minute and a delay doubling from 1 to 60 seconds from account failure 5. To simplify single-server LAN deployment and avoid shared-egress interference, use a fixed 30-second pause after 5 consecutive failures per account. Remove source quotas and proxy client identification. After implementation retest A2.1, A2.5, B3, D1, D2 and actor reauthentication for changes and resets. Sequencing and capacity thresholds remain unchanged.

**Specification change control.** Freeze P0 and P1 sequencing, behavior, interfaces and acceptance including appendices A–D. Record source differences and measured results. For scope, defaults, rights, error semantics or threshold changes, document old and new values, reason, impact and retests. After review update both language versions and revision identifiers. Keep original revisions on earlier results. Freezing specifications grants no production change or release authority.

### 8.2 Decide subsequent work from evidence

Evaluate each item independently. Meeting an entry condition starts an assessment or prototype. Rollout still requires acceptance. Record why work was not triggered, was deferred or stopped.

| Item | Entry condition |
| --- | --- |
| P2 | Select groups, connectors, organizational identity and feedback by demand. Resource risks independently trigger P2-5 |
| P3-1 and P3-2 | Repeat tests with the new audit workload. Change connections and transactions only when the control lock causes measurable blocking or write failures |
| P3-3 PostgreSQL | Any one suffices. Control database targets remain unmet after relevant tuning, multiple instances or failover are explicitly required, or the customer requires independent database operations and backup. The latter two cases can skip an unnecessary read pool |
| P3-4 S3 | Customer selects object storage. Verify two real implementations and end-to-end behavior independently of the database choice |
| P4-1 | Agree on recovery objectives and takeover design. Verify single-active operation and fencing first. Multiple instances require coordinated state, storage access and jobs |
| P4-2 | Measured single-server search bottleneck or explicit need for concurrent same-tenant queries across replicas |
| P4-3 | Customer requires elastic orchestration and Section 7 service separation is complete |

## 9. Answer correctness, indexing and concurrency acceptance

### 9.1 Select checks by impact

- **Every enterprise product release candidate** requires real browser login to that deployment, tenant selection and real-model tests of answerable and insufficient-evidence cases. Deny unauthorized operations before model invocation. Apply D4 to facts, originals, history and permissions. Record source, CLI and bundle digests. Use API calls and fixtures only for supplemental diagnosis.
- **Connection, authentication, authorization, audit traffic or scheduler changes** require relevant P0-0 scenarios, including concurrent tenants and in-flight revocation. Changes affecting indexing, storage, databases, paths, retrieval, model calls or actual concurrency require the full relevant performance matrix. For internal documentation or wording alone verify bilingual consistency, commands, links, build, search and affected flows. Describe unaffected scope.
- **Comparable runs** follow A1 and A3 for environment, warm-up, samples, repetitions and absolute and relative thresholds. Record resource peaks and reasons for retests. Judge real answers by facts and evidence without requiring verbatim matches.
- **Corpus:** cover current core formats: text, Markdown, code, text PDF, scanned/image PDF, DOCX, XLSX (including hidden-row setting), PPTX, images, notes, folders; record Docling/MinerU component/config where needed.
- **Queries:** folder scope limits, quick keyword search, filename lookup, deep search fixed responses, Q&A fixed context and citation verification; record expected source files, excerpt/position, and permission scope.
- **Flows:** add, incremental change, reindex, remove/restore, converted-draft editing, note citation verification, relationship exploration, API/MCP search, Q&A citations.

### 9.2 Per-question checks and pass criteria

1. Before execution pin the question, role, tenant, folder scope, file SHA-256 and revision, page or sheet rows, counting rules, expected facts and abstention conditions. For default-scope questions give no filename hints or manual search narrowing.
2. Use redacted examples for hidden rows, duplicates, same-name revisions, missing access and insufficient evidence. Use a count case with 12 visible and 14 hidden matching records and no duplicates. Expect 26 with hidden rows included and 12 with visible rows only. A response giving both 17 and 26 for the same scope fails even if the citation matches. Use a separate duplicate case with a specified deduplication key and expected count.
3. Preclassify cases under D4 as answerable, authorized with insufficient evidence or unauthorized. Open originals for answerable facts and locations. For insufficient evidence require an explicit gap and allow no citations. Reopen both classes from history. Preserve denial evidence without requiring a conversation or citation for unauthorized actions.
4. Record pass, failure or unrun status and reason per case. Missing cases, contradictions, unsupported facts, wrong citations, missing required history or unauthorized access cannot pass. Check history, notes, citations and subsequent model input after revocation. Exit status and source matches are supplementary.

| Capability | Metric | Pass criterion |
| --- | --- | --- |
| Format/index coverage | format matrix, success/failure count, parsing engine | all baseline-successful files remain 100% indexed; no new failures; no format support removed; engine fallback order unchanged (unless approved bug fix updates baseline) |
| Index content/citations | searchable text, extracted body, citation positions | fixed corpus search results, citation sources/positions match baseline; any difference needs explicit reason, review record, and baseline update — never silent |
| Index performance | Total time, per-file P95, peak memory | Compare the median of each metric over 3 runs on the same machine. Total time ≤ control × 1.05, per-file P95 and peak memory ≤ control × 1.10, no additional failures or retries |
| Incremental and maintenance | Watcher, reindex, remove, restore, save converted drafts | Pass relevant regression cases. Median time over 3 runs of the same change ≤ control × 1.10 |
| Isolated quick search | Fixed queries, scope and latency | Match recall, ranking and rights or approved improvements. No unauthorized results. Apply A3 P95 ≤ control × 1.05 only in isolation |
| Deep search/Jev | Candidates, evidence and citations under recorded responses | Accurate sources and permissions. Model requests and input budget within +5% of baseline unless reviewed |
| Answers and citations | Correctness, sources, history and usage | 100% completion on normal fixture cases. Apply D4 to each real case. Fixed comparisons keep requests and context tokens within +5% unless reviewed |
| Permissions/isolation | tenant/folder ACL, API key, session invalidation | all existing permission tests pass; no widened read scope or bypass of permission versions |
| Concurrent mixed load | Parallel indexing, search, Q&A and control actions | Apply A3 absolute limits and error budgets by tenant. Mixed quick search, first answer token and completion P95 each ≤ matched control × 1.10. Apply A3 when no comparable baseline exists. Require recovery after load drops |

### 9.3 Commands and Records

Select applicable checks under Section 9.1 and record the exact commands. The full regression suite includes the following checks.

```sh
npm run check
npm test
cargo test --manifest-path protocol/Cargo.toml
cargo test --manifest-path client/Cargo.toml
cargo test --manifest-path core/Cargo.toml
cargo test --manifest-path cli/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml --lib
```

| Scope | Existing tests |
| --- | --- |
| Deployment and recovery | `tests/package_enterprise_test.py`, `tests/enterprise-launcher-e2e.py`, `tests/enterprise-backup-e2e.py`, `tests/enterprise-real-pdf-bundle-e2e.py` |
| Authorization, interfaces and faults | `tests/enterprise-contracts-e2e.cjs`, `tests/enterprise-program-e2e.py`, `tests/enterprise-file-crash-e2e.py` and relevant folder, conversion and maintenance interruption cases |
| Browser and documents | `tests/enterprise-https-browser.cjs`, `tests/enterprise-hidden-rows-browser.cjs`, `tests/enterprise-five-villages-qa-browser.cjs` and relevant answer, note and exploration cases |

The current `.github/workflows/pr-e2e.yml` matches main only. List actual enterprise tests and manual evidence and add an enterprise automation entry point. Inspect individual live-model results and verify target citations and conversation identifiers. The P0-0 capacity harness and report remain planned deliverables.

Save redacted results in `docs/acceptance/<date>-enterprise-<phase>.md`. Include candidate identity, environment, browser, roles, model, expected and actual facts, citation locations, traceable conversation or request identifiers, results per load tier, commands and failure or skip reasons. Keep originals, secrets and sensitive answers in a controlled environment. Missing evidence or a failed required check blocks completion and release.

## 10. Cross-phase verification

- **Revocation boundary.** After a permission change, account freeze, tenant pause or key revocation commits, recheck identity, scope and versions before the next protected read, output, model submission or write publication. Deny unauthorized actions and cancel affected work. Record commit and stop times. Already delivered bytes cannot be recalled.
- **Recovery.** Define status and recovery for database failures, low disk, unavailable components or object storage, unexpected process exit and restart. Check unrelated tenant availability, originals, revisions, intents, audit and idempotent retries.
- **Secrets.** Allow only necessary transient entry or existing one-time key delivery. Never echo passwords. Keep secrets out of persistent client state, logs, errors, audit and exports. Use mode 0600 for sensitive backups.
- **Docs and release.** Update both languages in `docs-site/content/docs/` and relevant redacted screenshots when UI, commands, installation or support change. Run `npm --prefix docs-site run build` and check links and search. Accept the candidate, verify content, commit in Chinese, push and release only with current authorization. Link downloads only to published releases.

## 11. Definition of done

- **P0/P1** Specification F1.1 is frozen. Implementation completion requires real workspace baselines, measured limits, applicable mandatory tiers in A, functional and fault tests in B–D, deployment and process checks and Sections 9 and 10. Claim only validated capacity.
- **P2/P3** Record each item as untriggered, deferred, prototype failed or accepted. Untriggered optional backends do not block other work. Claim only verified capabilities. Preserve default single-server compatibility.
- **P4** Provide takeover drills and consistency evidence against customer objectives. Verify and declare active-active, search services and orchestration separately.

## 12. Open-Source Reference and Contract Baseline Rules

### 12.1 Principles

1. **At most one external primary reference per module.** Use the mapping in 12.2. Explicit project-only exceptions cite repository contracts and tests. Split module boundaries and record an ADR before introducing a second primary reference.
2. **Standards/protocols take precedence over project implementation.** OWASP/NIST, RFCs, S3 API, SQLite/PostgreSQL official docs, systemd manuals, and similar sources are external contract baselines. When a reference project conflicts with standards, existing security/data contracts, or Section 9 no-degradation requirements, the standard/existing contract wins.
3. **Borrow behavioral contracts, not complexity.** Adopt state machines, interface boundaries, failure semantics, edge cases, and test scenarios. Do not introduce the reference project's language, database, or framework dependencies merely because it uses them.
4. **Other projects are not parallel design references.** Compatibility targets (MinIO, RustFS, AWS S3, Ceph RGW) only verify one S3 interface's implementation compatibility; they are not a second design source. Switching the primary reference requires an ADR and updated module contract card.
5. **Pin versions and check licenses.** Record project name, version/commit, reading date, and relevant sections. When only ideas/contracts are referenced, record citations as appropriate; before reusing code, verify license/distribution compatibility and keep attribution. Never copy GPL/AGPL/SSPL or other incompatible code into distributed artifacts.

### 12.2 Module-to-Primary-Reference Map

| Module | Covered plan items | Single primary reference | External standards/contracts | Boundary notes |
| --- | --- | --- | --- | --- |
| Users, tenants, permissions and audit | P0-1 through P0-3, P1-1 sessions, P2-1, P2-3 | **WeKnora** 0.9.1, `91da83771` | OWASP ASVS, Password Storage, Credential Stuffing Prevention, Logging, NIST SP 800-63B and applicable identity protocols | Reference role separation, password changes, revocation and audit. Retain local folder grants and recovery semantics. Apply B3 for account cooldown |
| Backup and restore | P0-4 | **restic** | tar/checksum manifest conventions, stopped-SQLite consistency, existing `tests/enterprise-backup-e2e.py` | Manifest/checksum/verify/restore-refusal/post-restore validation; do not introduce restic repository format, deduplication, or encrypted repository dependency |
| Web security headers | P1-1 non-session part | **Helmet** | OWASP Secure Headers, ASVS, CSP spec | Add only missing HSTS (TLS)/Permissions-Policy/API error headers; existing CSP and browser tests are current constraints; do not copy all middleware |
| Enterprise process supervision and operations | P1-3 | **systemd** | systemd.service(5), journald, logrotate(8) | Service lifecycle, failure restart, stop timeout, logs and health checks; personal CLI autostart is not the enterprise reference |
| Online data-source sync | P2-2 | **Airbyte** | Provider official APIs/SDKs, existing online-job permission/conflict/audit contracts | Borrow connector state, retry, incremental cursor, and conflict contracts only; do not introduce the Airbyte platform, and provider SDKs are not a second design framework |
| SQLite control-DB concurrency | P3-2 | **SQLite official documentation** (WAL, locking, `BEGIN IMMEDIATE`, busy timeout) | Existing `store.rs query_readers` pattern, current `rusqlite 0.37 bundled` | Solve this process's control-DB connection/transaction model only; do not mix PostgreSQL design into SQLite work; benchmark first |
| PostgreSQL optional backend (when triggered) | P3-3 | **PostgreSQL official documentation** | Transaction isolation, advisory locks, migration and backup/restore guidance | Create a separate module contract card and ADR only after decision gate; separate from SQLite work; no premature ORM rewrite |
| Object-storage abstraction | P3-4 | **Rust `object_store` crate** | S3 API specification, `StorageRef` contract | Unified local/S3 interface with streaming/multipart/checksum/retry semantics; MinIO, RustFS, AWS S3, Ceph RGW are compatibility test targets only, not parallel design references |
| Background jobs and coordination (when triggered) | P4-1 task/lock part | **River** | Transactional outbox, idempotency, lease/visibility timeout, PostgreSQL official locking docs | Borrow transactional enqueue, retries, leases, idempotency contracts; do not introduce Kafka/Temporal or similar heavy components |
| Distributed search | P4-2 | **OpenSearch** | Index switching, permission filters and Section 9 corpus | Apply Section 8 triggers and verify tokenization, permissions and citations before switching |
| Container orchestration (when triggered) | P4-3 | **Kubernetes / Helm official documentation** | Release artifact/configuration/health-check conventions | Provide delivery templates only after multi-instance and externalization prerequisites |

P0-0 and P3-1 measurements, P1-2 guidance and P1-4 admission tests use project behavior and tests without an external architecture reference. Select references for P2-4 and P2-5 when triggered. The version of `pros/WeKnora` was checked in the main working tree. The enterprise branch does not include that directory. Pin remaining versions, sections and dates when starting each module. Test SQLite and PostgreSQL as distinct backends.

### 12.3 WeKnora Reference Scope and Adaptation Boundaries

**WeKnora is the sole primary reference for accounts, tenants, permissions and audit.** This covers P0-1 through P0-3, P1-1 session management and conditional P2-1 and P2-3. Check behavior and failure cases below. Apply local authorization boundaries and appendices B and D for implementation and acceptance.

**Source location.** Read-only check on 2026-12-17 under `pros/WeKnora/` in the main working tree, repository `Tencent/WeKnora`, `VERSION=0.9.1`, commit `91da837714736d80502eaf963d036bc5e89939a4`. From the enterprise tree run `git worktree list` to locate the main tree, then `git -C <main-worktree>/pros/WeKnora rev-parse HEAD`. If the revision differs, use `git show <pinned-commit>:<relative-path>` inside the reference repository. Paths in column two start at the WeKnora root. Line numbers apply only to this revision.

| Work | WeKnora source and entry points | Behavior to examine | Super-SAG mapping and differences |
| --- | --- | --- | --- |
| Provisioning and login | `CreateSystemUser` at `internal/handler/system.go:1834`, `AdminCreateUser` at `internal/application/service/user.go:905`, `Login` at `internal/handler/auth.go:260` | System administration, account validation and creation audit | `src/components/PlatformUsers.svelte` and `platform_add_user` in `core/src/enterprise/control/platform.rs`. Require an explicit regular password and reject duplicate accounts. Exclude automatic generation and return of `generated_password` |
| Change, reset and sessions | `ChangePassword` at `internal/handler/auth.go:779`, `ResetUserPassword` at `internal/handler/system.go:1759`, `ChangePassword` at `internal/application/service/user.go:829` and `AdminResetPassword` at line 875 | Verify the old value and prevent reuse for self-change. Reject administrator self-reset. Revoke logins on change or reset | `core/src/enterprise/control.rs` and `core/src/http_api/enterprise.rs`. Keep Argon2, Cookie and Origin. Apply B1 atomic version changes and administrator reauthentication. Treat keys and jobs separately under B2. D1 defines local session listing |
| Freeze and last administrator | `SetUserStatus` at `internal/handler/system.go:1705`, `SetUserActive` at `internal/application/repository/user.go:279` and `RevokeSystemAdmin` at line 334 | Status changes, last administrator protection and rollback on revocation failure | `platform_set_user_enabled`, `set_user_enabled` and `set_system_admin`. Concurrent freezes and privilege removals must leave one administrator. Retain different tenant governance rules for web and operator CLI |
| Create and switch tenants | `CreateTenant` at `internal/handler/tenant.go:235`, `BuildLoginMemberships` at `internal/application/service/user.go:369` and `SwitchTenant` at line 1290, `resolveTenantRole` at `internal/middleware/auth.go:795` | Membership lists, selected identity and role revalidation | `platform_create_tenant`, `platform_set_tenant_enabled` and `Control::switch`. Use `X-Sag-Tenant` and `X-Sag-Scope` and reject stale scope. Platform status never grants tenant or folder rights automatically |
| Invitations, roles and departure | `Create`, `Accept` and `Revoke` in `internal/application/service/tenant_invitation.go`, `AddMember`, `UpdateRole` and `RemoveMember` in `internal/application/service/tenant_member.go`, `HasPermission` at `internal/types/tenant_member.go:59` | Invitation lifecycle, role boundaries, departure cleanup and denials | `Control::invite`, `Control::accept` and `Control::edit_member`. Keep owner/admin/member, folder ACLs and fresh membership IDs on reinvitation. Exclude four-tier roles, invite links and email registration from F1.1 |
| Login protection | `internal/router/routes_auth_tenant.go:237` and `PublicAuthRateLimit` at `internal/middleware/auth_public_ratelimit.go:121` | Check route boundaries and 429 responses. This middleware covers invitation registration and lookup. The login route omits it | Apply B3 and D1 to account cooldown in enterprise HTTP and `Control::sign_in`. Keep password slots and add login audit. Omit invitation IP throttling |
| Tenant and platform audit | `ListTenantAuditLog` at `internal/handler/audit_log.go:54` and `ListSystemAuditLog` at line 216, `List` at `internal/application/repository/audit_log.go:43`, `LogDenied` at `internal/application/service/audit_log.go:83` | Separate authorization, action and result filters, descending ID cursors and denied events | WeKnora limits system view to `tenant_id=0`. Here platform rows use `tenant_id IS NULL` and system administrators may also query redacted cross-tenant events. Tenant views stay local. D2 and D3 define snapshots, retention, CSV and write failures |
| Concurrency and UI regression | `TestConcurrentAdminChangesKeepOneActiveAdmin` and `TestSetUserActiveRollsBackWhenRevocationFails` in `internal/application/repository/user_status_test.go`, `internal/application/repository/audit_log_scope_test.go`, `frontend/src/views/settings/TenantMembers.test.ts` and `frontend/src/views/system/SystemAuditLogRace.test.ts` | Concurrent admin changes, rollback, member operations, scope filters and out-of-order responses | Reproduce through local contract tests and real browsers. After tenant switch or demotion stale responses must never replace the current view. Never deliver partial exports |

Read `website-docs/03-features/01-tenant-auth.md`, `website-docs/03-features/20-platform-admin.md` and `website-docs/03-features/16-observability.md`. Reference workflows and tests only. Preserve SQLite, folder grants and operation recovery. Exclude the reference JWT, ORM, organization sharing, quota and asynchronous frameworks. Review groups and organizational identity when P2 triggers. The root `LICENSE` was checked. No code was reused. Before changing the pinned version record differences, update contracts and rerun the affected tests.

### 12.4 Document contracts in proportion to impact

Before adding a module or changing a behavioral contract, record the following in the change description or `docs/acceptance/`. Wording-only edits may refer to existing agreements and record affected entry points and checks.

- Module scope and covered plan items (may include several sub-items, but boundaries must be clear).
- External primary reference version or commit, reading date, standards and sections. For 12.2 exceptions record repository revision, paths and tests instead.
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
5. Link acceptance records to relevant contracts, actual results and applicable Section 9 baselines. Reproducible project results determine acceptance.

## 13. Boundaries for AI-assisted work

1. Follow current authorization. P0-0 measurements, evidence review and regression design are first-phase work. P3-1 repeats measurements later. Measuring requires no preexisting measurement result and grants no permission to change production settings or add a backend.
2. Verify branch, code, version and shipped behavior before work. Record discrepancies. For P2 through P4 document demand or test evidence under Section 8 and obtain explicit agreement before the respective implementation.
3. Establish applicable P0-0 and Section 9 baselines before changing concurrency, storage, indexing, Q&A or response headers. Keep estimates and isolated synthetic results distinct from demonstrated capacity.
4. Implement specified routes, commands, states, responses, error codes and environment variables under the appendices. Review additions or changes under Section 8. Align clients, servers, bilingual documentation and acceptance.
5. Use references for behavior only. Check existing capabilities, maintenance, licensing and build impact before adding dependencies. Preserve Argon2, Cookie/Origin checks, folder ACLs and recovery contracts.
6. Record commands, results, failures and unrun items in proportion to the change. For unresolved conflicts involving access, ownership, recovery or phase scope explain the impact and confirm before implementing the affected part.
