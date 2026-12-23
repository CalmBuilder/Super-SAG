# Super-SAG Enterprise Evolution Plan (P0–P4)

[简体中文](../zh-CN/企业版演进实施计划.md) · [Documentation index](README.md)

Draft 2026-12-15 · Original Section 2 baseline `d632186` on `feature/enterprise-tenants` · P2 permissions reviewed against `6d91fc9` on 2026-12-21 · Worktree progress and future access priorities updated 2026-12-23

**P0 and P1 specification F1.1 is frozen.** Section 2 records the original baseline. See the [enterprise guide](../../docs-site/content/docs/enterprise-web.en.mdx) and release evidence for delivery and acceptance status. Follow Section 8 for sequencing and [baseline appendices A–D](enterprise-p0-p1-baseline.md) for parameters, transitions, commands and error codes. The [P2-1 baseline](enterprise-p2-1-baseline.md) and [P2-7 baseline](enterprise-p2-7-baseline.md) were frozen on 2026-12-22. This round also implemented [P2-8](enterprise-p2-8-baseline.md), [P2-9](enterprise-p2-9-baseline.md) and [P2-10](enterprise-p2-10-baseline.md). Other P2 items, P3 and P4 remain conditional. Read [Section 5](#5-p2-respond-to-customer-needs-or-resource-risks) for access workflows and [Section 12.3](#123-weknora-reference-scope-and-adaptation-boundaries) for their sole primary reference, WeKnora.

**Local citation retest passed on 2026-12-23. Delivery remains on hold.** Local checks passed for P2-1 and P2-7 through P2-10. The [earlier 0.1.6 candidate](../acceptance/2026-12-23-enterprise-016.md) covered 8/26 records. The first revision misstated an ID. Both failures remain recorded. After both editions adopted the same table citation rules, the new Enterprise development build cited 26/26 records in a single independent response and 12/12 when hidden rows were excluded. See the [seven local browser scenarios](../acceptance/2026-12-23-enterprise-table-citations.md). The distribution bundle still needs separate verification. The full F1.1 two-host matrix is deferred until the entire plan is implemented. The published version remains 0.1.5.

## 1. Product direction and priorities

The enterprise edition runs on a Linux LAN server. Its browser workspace shares the personal edition's interface and retrieval engine. Teams should be able to work concurrently, find all authorized material and verify factually correct answers against the originals. Membership and folder permissions also govern API, MCP and Agent access. Operators must be able to recover documents, history and access boundaries after a failure.

**The deployment serves one company and follows WeKnora’s organization, tenant and membership model.** The company is the `Organization`. Each department is a separate `Tenant`. Employees work as department members (`TenantMember`). A single account can join several departments. Each operation uses only the active department’s membership and permissions.

```text
Company (organization)
├── Administration (tenant) — Wang (member) — policies, administrative records
├── Finance (tenant) — Zhang (member) — expense guide, receipts
└── Engineering (tenant) — Li (member) — technical documents
```

For example, Finance shares the expense guide with the company. Li can read it from Engineering. Receipts stay in Finance. Sharing does not make Li a Finance member. This is a P2 target. Test existing department isolation and new organization sharing separately.

**Start with three tasks.** Fix the expected answers for a regression corpus, measure real browser concurrency and rehearse a stopped-write backup and isolated restore. Establish those baselines before changing accounts, audit behavior or database schemas. Check every phase for unauthorized access, data loss, misleading citations and concurrency regressions.

| Phase | Work | Entry criteria |
| --- | --- | --- |
| P0 | Answer and concurrency baselines, SQLite maintenance review, recovery, accounts and audit | Start with P0-0. Verify recovery before upgrading existing data |
| P1 | Address measured connection limits, web security, deployment and monitoring | Prioritize by P0 impact and address reproduced blockers promptly |
| P2 | Company organization, department tenants, employee and folder access, cross-department sharing, handover, downloads, connectors, identity, feedback and quotas | Assess items using the Section 5 model and Section 8 gates |
| P3 | Control database tuning, optional PostgreSQL and optional object storage | Evaluate separately under Section 8. Keep SQLite and local files by default |
| P4 | Failover, multiple instances, distributed search and orchestration | Confirm availability or scale targets and check each prerequisite |

Preserve tenant isolation, folder ACLs, version invalidation, recovery intents and local parsing. Verify personal mode whenever shared code changes. Apply the reference mapping and exceptions in Section 12. Defer a general collaboration suite and plugin marketplace until there is demand.

## 2. Source Verification and Evidence Classification

### 2.1 Change Items and Source Evidence

**How to read the table.** The P0 and P1 rows below preserve gaps at `d632186` for comparison. The following status includes uncommitted changes on top of `6d91fc9`. Use the linked acceptance records for new work.

| Status | Scope and evidence |
| --- | --- |
| Implemented with targeted acceptance records | [Passwords](../acceptance/2026-12-19-enterprise-p0-1.md), [cooldown](../acceptance/2026-12-19-enterprise-p0-2.md), [audit](../acceptance/2026-12-19-enterprise-p0-3.md), [backup and restore](../acceptance/2026-12-19-enterprise-p0-4.md) and [sessions](../acceptance/2026-12-20-enterprise-p1-1.md). Count only cases recorded as passing |
| Implemented, full acceptance pending | Joint P0/P1 load and in-flight revocation matrix. See [acceptance scope](../acceptance/2026-12-21-enterprise-014-scope.md) |
| Implemented and retained | A department owner or administrator invites an existing account. The employee accepts and then selects the department. Preserve pending invitations. See [employee onboarding](#p2-1-company-organization-department-tenants-and-local-access) |
| Local checks complete, publication on hold | P2-1 steps 1 through 3 are complete. Step 4 passed local checks for department isolation, API keys, MCP, jobs and in-flight revocation. The seven browser passes apply only to that build. The two-host matrix and a service diagnostic incident remain open. See the [test record](../acceptance/2026-12-22-enterprise-p2-1-review.md) |
| Local access checks passed, earlier step 4 build passed 6/7 live cases | [P2-7 revision 1](enterprise-p2-7-baseline.md). Local access, transfer, revocation and restore checks passed. The Excel total of 26 including hidden rows was correct. The earlier answer misstated one sample ID and missed the row coverage required by this test. See [section 9](../acceptance/2026-12-22-enterprise-p2-7-review.md#9-个人版一致性整改2026-12-22). Release remains on hold. |
| Steps 1–4 passed local permission checks | [P2-8 revision 1](enterprise-p2-8-baseline.md). Chinese and English browser sessions verified roles, folders, file operations, revocation and signing in again. See the [review](../acceptance/2026-12-22-enterprise-p2-8-review.md). |
| Steps 1–4 passed local checks | [P2-9 revision 1](enterprise-p2-9-baseline.md). Control schema 4, the department setting, server enforcement and web UI are in place. Migration, rollback, interrupted downloads, program access, personal edition comparisons and one live model question passed. P2-7 and release gaps remain open. See the [review](../acceptance/2026-12-23-enterprise-p2-9-review.md). |
| Steps 1–4 passed local checks | [P2-10 revision 1](enterprise-p2-10-baseline.md). Verified publication, read-only access, model approval, withdrawal and recovery. Joint browser acceptance included one live answer, its citation and reopening the saved conversation. P2-7 and release gaps remain. See the [review](../acceptance/2026-12-23-enterprise-p2-10-review.md). |
| First priorities for a later access upgrade, deferred this round | P2-6 independent personal knowledge workspaces and P2-3 centralized authentication (LDAP, OIDC and related systems) |
| Lower priorities for later work | Department groups, expiring grants, batch permission change previews, centralized concurrency scheduling and quotas |

| Plan item | Source facts at the stated baseline | Evidence level | Decision |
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
| P2-1, P2-10 | At `6d91fc9`, `control.sql` has tenants and employee memberships. Folder principals are `user` or `tenant_all`. Company organizations, organization-to-department memberships, organization shares and intra-department groups are absent | P2 source review at `6d91fc9` | Reuse tenants for departments. Plan organization membership and sharing. Assess groups within departments separately |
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

Assess each item independently. Follow the [P2-1 organization baseline](enterprise-p2-1-baseline.md) and [P2-7 handover baseline](enterprise-p2-7-baseline.md). Remaining contracts are proposals. Only claim capabilities delivered in a release. Review the [WeKnora source index](#1231-p2-source-index) and apply Section 8 before implementation. Preserve the three tenant roles, folder grants and single-server storage.

**Keep the two memberships separate.** A company admits departments. A department admits employees. The former enables participation in sharing. The latter lets an employee select a department workspace. Each relationship needs its own authorization.

**P2 scope.** Keep employee invitations, personal confirmation and department switching as implemented. Preserve pending invitations, active memberships, roles and folder grants on upgrade. No automatic admission or reinvitation is required. Allow cross-department sharing only for online reading, search and Q&A. Notes stay within their department. Answers using another department’s material cannot be saved as notes.

| Business entity | WeKnora model and identity | Super-SAG boundary |
| --- | --- | --- |
| Company | `Organization`, `organization_id` | Add a company record for department membership and sharing. No tenant aggregates the company’s materials |
| Department | `Tenant`, `tenant_id` | Reuse tenants. Each department has its own `tenants/<tenant_id>/sag.sqlite` for the index and `web-library/` for originals |
| Department in the company | `OrganizationTenantMember`, organization ID + tenant ID | Add a role for the department in the organization. The representative employee is for display and audit only. A transfer leaves the department’s association intact |
| Employee and department membership | `User`, `TenantMember`, user ID + tenant ID | Reuse `users` and `tenant_members`. Each membership has a distinct `member_id`, status and role |
| Employee personal workspace (optional) | `Tenant` with an `owner` membership for the employee | Reuse a separate tenant. P2-6 distinguishes its ownership, access and handover rules from those of a department work folder |
| Assets and shares | `KnowledgeBase`, `KnowledgeBaseShare` | Originals and indexes stay with the source tenant. A department shares an explicitly selected folder by stable ID under P2-10 |

**Applying four WeKnora designs**

| Reference design | Local rule | Key acceptance check |
| --- | --- | --- |
| [Personal workspace as a tenant](#p2-6-personal-workspaces-employee-work-folders-and-knowledge-ownership) | Choose a provisioning policy. The employee owns the personal tenant and joins departments separately | Switch between workspaces and verify isolation of identically named files, conversations and citations |
| [Tenant ownership and creator identity](#p2-6-personal-workspaces-employee-work-folders-and-knowledge-ownership) | Retain the tenant and creator. Evaluate current grants for access | Department originals remain after a transfer and the creator loses former grants |
| [Organization sharing](#p2-10-sharing-across-departments-within-one-company) | Finance publishes a selected folder to the company. Check source, recipient and employee rights on every use | Old citations stop working on withdrawal. Unshared receipts stay hidden |
| [Reading and downloads](#p2-9-reading-original-downloads-and-time-limits) | Authorize local actions separately. Start with read-only cross-department sharing as proposed | Readers can inspect text and ask questions without gaining original downloads, even through direct requests |

### P2-1 Company organization, department tenants and local access

**Scope.** Add three tables for organizations, department memberships and requests. P2-1 organization membership grants no local folder permissions. Cross-department access is limited to approved P2-10 shares. Approval defaults to off. Once enabled a valid code only allows an application. Recheck every write inside the local transaction. See the [baseline and acceptance sequence](enterprise-p2-1-baseline.md).

1. **Create departments.** The system administrator creates separate tenants for Administration, Finance and Engineering, each with its own owner. Reuse `provisioning → active`. For existing deployments verify department-to-tenant IDs first. Never split mixed data or grant access based on folder names. If migration is necessary, check originals, indexes, roles, grants and rollback on a copy separately.
2. **Create the company organization.** Following WeKnora, an owner or administrator of the designated lead department creates the organization. For example, persist Administration’s ID as `owner_tenant_id` and enroll it as organization admin. Commit together or roll back. Block direct removal or demotion of the owner department. A transfer of the employee who created the organization leaves its owning department unchanged.
3. **Admit a department.** A department owner or administrator acts for the department. When approval is required, even a valid organization code cannot admit it directly. Review only pending applications for this organization. Display the proposed role and use the reviewer’s selection, then a valid requested role, then `viewer`. Without approval, a valid organization code admits the department as `viewer`. Roles are `viewer/editor/admin`. Managing other departments’ applications, roles and removal requires both local administrator authority and an organization `admin` role for the acting department. Retries cannot duplicate membership. Organization codes never enroll employees.
4. **Employees join a department (existing flow).** After the system administrator creates an account, a department owner or administrator enters the enabled account’s login in member management and sends an invitation. The employee must accept before selecting that department. New members start as ordinary members. Only the department owner can change roles. Only grants to everyone in the current department and direct folder grants count in this phase. Explicitly selected shared content also requires P2-10 access checks.
5. **Check local access.** Validate the account, current department, active membership and session version → find the closest independent grant boundary starting at the requested folder → take the highest personal or department-wide grant there, defaulting to no access → narrow by action and key scope. `tenant_all` covers only this department, up to edit. System, organization and department administrator roles alone grant no folder read access. Keep at least one active directly assigned manager per independent folder.

**Optional extension.** Add local groups only if a unit such as the expenses team within Finance needs batch grants. Bind membership to the current `member_id` within that department and allow multiple groups. Include valid group grants in local evaluation. A missing group never implies everyone. Restrict and audit enrollment, removal, group deletion and self-grants. Use P2-10 for cross-department collaboration. Never write another department’s member ID into a local grant.

**Existing invitation endpoints and states.** These actions cover ordinary employees. Creating a department still assigns its first owner during provisioning. Organization codes admit departments to the company only.

| Action | Existing behavior |
| --- | --- |
| Invite | `POST /enterprise/invite` uses the current department and login to create a `member` in state `invited` and return its `member_id`. Inviting a pending or active member again returns the original ID and preserves the role. Pending members cannot enter |
| Confirm | `POST /enterprise/accept` verifies the signed-in invitee, `member_id` and department status. It changes that record to `active` and records the join time. Repeating acceptance for the same active identity makes no further change. Select the department separately through `POST /enterprise/switch` |
| Remove and reinvite | `remove` on `POST /enterprise/member` handles both pending and active members. On success the record becomes `ended` and the old ID no longer works. Reinvitation creates a fresh ID, requires a new confirmation and restores no old personal grants |

**Acceptance.** Retain tests for denial before confirmation, rejection of another employee’s acceptance, reinvitation after removal and isolation across departments. Add checks for confirmation of a pre-upgrade invitation, repeated invitations and acceptance, frozen accounts, removing pending entries and concurrent acceptance and removal. Separately test unauthorized department applications, approval modes, role precedence, repeated approval and protection of the founding department. Independent subfolders and department-wide grants must remain local. With groups enabled, test retained direct access after leaving and loss of the last grant.

### P2-2 Enterprise data sources

- Complete external integration for online sources in priority order based on customer demand.
- Keep Feishu/Lark restrictions documented and displayed while unverified; do not present unverified connectors as supported.
- Preserve creator tenant identity, target-folder write permission checks, conflict preservation, and audit behavior.

Each released connector requires evidence from a real external service. Exercise creator departure or demotion, target folder access changes, credential expiry, disabling LAN access, conflicts, incremental retries and restart. Check repeated jobs preserve member edits before updating bilingual support documentation.

### P2-3 Centralized authentication and other security integrations

**First priority in the next access upgrade.** Centralized authentication (LDAP, OIDC and similar integrations) ranks alongside P2-6. Both are deferred this round. Choose the integration based on the customer’s identity service. Other security features in this section keep their own priorities.

- Prefer standard OIDC/SAML when connecting to organizational identity; LDAP/AD/SCIM only when the customer environment requires them.
- Add MFA when stronger login protection is needed; TOTP first, then hardware keys.
- Integrate organizational identity on demand. The default single-server installation requires no external identity service.
- **OIDC flow.** Start authentication → validate the callback and external identity binding → resolve or provision a local account → list active workspaces for selection. Show only a personal workspace, only joined departments, or both as applicable. With neither, allow no material access. Show pending invitations separately and require the invitee’s confirmation. Reject conflicting bindings, frozen accounts and invalid callbacks. External department names, emails or job titles cannot grant local folder access. Test all four combinations, first login, replayed callbacks, transfers and stale sessions after switching.

### P2-4 Knowledge quality feedback (optional)

- If user feedback requires it, add answer feedback/issue marking or source correction connected to existing citation verification and converted-draft editing.
- Start with lightweight recording and statistics. The feedback interface can wait. Fact and evidence checks begin in P0-0.

### P2-5 Tenant quotas and job scheduling

Measure storage growth, active jobs, queue waits and rejections by tenant in P1. Keep existing concurrency controls in this round. Scheduling and quotas follow independent personal workspaces and centralized authentication. Then assess storage, upload, indexing and conversion limits based on customer needs and measured contention. Size limits from measurements and define over-limit messages, cancellation and resource reclamation after restart. Repeat the P0-0 interference test, checking that lightly loaded tenants meet targets and retries do not count twice.

Use WeKnora’s quota defaults and ingestion checks as references. Meter each department tenant independently. Charge originals to the source department and avoid double counting shared references. Decide how to handle existing tenants. Reserve capacity by operation ID, settle after publication and release or reconcile after failure or recovery. Test concurrent uploads, replacements, excess usage, crash retries and continued writes by other departments. Base scheduling on local measurements.

### P2-6 Personal workspaces, employee work folders and knowledge ownership

**First priority in the next access upgrade.** Independent personal knowledge workspaces rank alongside P2-3 centralized authentication. Both are deferred this round. Once available, companies can choose whether to enable personal workspaces.

**A personal workspace is itself a tenant.** Zhang can have a personal workspace and work in Finance and Engineering under one account with three independent memberships. Zhang owns the personal tenant. Each department assigns its own role and folder permissions. An independently authorized work folder inside Finance still belongs to Finance. The desktop personal library stays on the employee’s device. No content synchronizes automatically between these locations.

#### Provisioning and switching

1. **Choose a policy.** WeKnora defaults `auth.default_tenant_mode` to `create_personal` and also supports `tenantless`. We propose retaining current account-only creation followed by department invitation and employee confirmation as the local default. If the company opts into automatic personal provisioning, apply `create_personal` to new accounts. Policy changes apply prospectively. Existing staff need explicit provisioning. These are reference names. The current release has no such switch.
2. **Provision a personal tenant.** Look up the personal workspace binding by stable account ID. Reuse it if present. Otherwise record a unique binding, provisioning tenant and employee’s `owner` membership in one control database transaction. Initialize separate `sag.sqlite` and `web-library/` under that tenant ID. Validate, activate and audit. On failure keep the workspace inaccessible and resume by the same ID on retry. Use a common policy for supported account creation paths, including administrator creation and future first-time OIDC sign-in. Sending or accepting a department invitation does not create, replace or transfer a personal tenant.
3. **Isolation.** Persist tenant type and a unique personal account binding. Treat existing tenants as departments without guessing from names or membership counts. Personal tenants are owner-only. Web, CLI, API and recovery paths must reject adding other members, ownership transfers, creating or joining organizations and publishing or receiving organization shares. Meter, search and answer in the selected space only, even for the same employee.
4. **Department work folder.** After accepting Finance’s invitation, Zhang can receive a separately authorized folder. Verify readers before uploading. Management includes reading, so an additional manager gains access. Before enabling employee-only management, verify the configuration split below and P2-7 handover.
5. **Concurrent appointments.** Zhang can join Finance and Engineering under one account with two membership records. On switching to Engineering, revalidate membership and update `member_id` and `scope_version`. Clear the old view and discard delayed responses. Roles, folder grants, history, drafts, photos and keys remain separate. Queries cover authorized local material and valid P2-10 shares only.

**Separate configuration and content management.** Today `tenant_configuration_allowed` requires an owner or administrator to manage every active folder. A single employee-managed folder can block all administrators. Split checks by action.

| Action | Authorization and test |
| --- | --- |
| Operations such as conversion concurrency | Department owners and administrators can adjust these settings without folder read access. Check that the administrator can adjust concurrency but cannot read Zhang’s files |
| Models, credentials, proxies, CLI access and external transmission | Check configuration authority and affected data policies separately. Reject uncertain permissions. Configuration authority cannot widen what may be sent |
| Folder grants, originals and clearing department data | Check target folder rights per action. Clearing still requires department management authority and management of all relevant folders |

#### Asset ownership and lifecycle

- **Writes.** WeKnora uses `TenantID` for workspace ownership and an optional `CreatorID` for attribution and some edit checks. Derive tenant and actor on the server from the current valid identity. Identify content by tenant ID, folder or file ID and revision. Preserve `created_by` on folders and the original `uploaded_by` on files. Record subsequent revision actors separately. Handover preserves history. Attribution grants no permanent access.
- **Transfers and departure.** Finance retains originals, indexes and shares. Personal workspaces do not move on transfer. Seal the personal tenant in the account suspension transaction, record the reason and revoke session, key and job access. Reopen only after reactivation and review of the original binding, owner and reason. Follow company retention policy on departure without automatic transfer to department administrators. Apply P2-7 if a department would lose its sole manager.
- **Acceptance.** Test both policies, duplicate requests, interrupted provisioning, invitation acceptance without a duplicate personal tenant and sole-owner suspension. Under one account, store identically named files with distinct content in the personal workspace and two departments. Check Linux originals, indexes, search, answers, historical citations, downloads and keys. Have a second employee replace a department file and transfer the initial uploader out of the department. Verify ownership, both actors and actual access.

### P2-7 Department transfers, departure, handover and emergencies

**A transfer affects the relevant memberships only.** When Zhang moves from Finance to Engineering, check both rosters, complete handover and end Finance membership at the effective time. Engineering invites Zhang and grants access separately after acceptance. Keep an existing Engineering membership for a dual member. Finance folders, jobs, shares and keys stay behind. **For departure from the company, inventory every membership, complete handover in each department and disable the account.** Start with a single-account department checklist. Assess bulk operations separately. WeKnora covers part of this workflow.

1. List sole ownership, management of independent folders, jobs and keys by tenant and membership. Show each item only to authorized operators. Handover itself grants no access to content.
2. Verify an active recipient in the same tenant. Keep one active owner through the transfer. Assign direct folder managers before removing old grants. Recheck the authorization version. Block the relevant departure on conflict or missing recipients. Record completed steps and audit events so a retry cannot repeat a transfer.
3. End the old membership, revoke keys, stop jobs and invalidate the old session scope. Keep credentials and private conversations out of the transfer. Rejoining creates a fresh membership ID. Test concurrent revocation, interrupted retries, old keys and in-flight answers.

**Suspension and recovery.** Preserve the normal web transaction rollback when a department would lose its sole owner or an independent folder manager. Identify the required handovers. Apply sealing only once P2-6 is enabled. In an emergency, reuse the operator CLI to disable access, pause departments left without management and preserve service elsewhere. Protect the last system administrator. Check that the successor is an active department member, restore governance, revalidate and audit. Never transfer personal tenants. Test a department owner who also manages a folder alone. Transferred duties must stay revoked after unfreezing. Before enabling P2-6 add the same case with personal tenant ownership.

**Scope.** [P2-7 revision 1](enterprise-p2-7-baseline.md) defines the checklists, identity checks, emergency recovery and sequencing. Check versions first for ownership transfer, removal, changes to folder managers or permission mode, and account suspension or reactivation. P2-8 covers other roles and ordinary folder grants.

### P2-8 Effective access and change previews

Employees can inspect their own effective access in the active department. Folder managers query people and folders within their managed scope. Explain direct, department-wide, group and inherited grants under P2-1. For P2-10 shares show the source department, shared scope, receiving department role and permitted actions. Hide unauthorized people, paths and folders.

**Check versions on every save.** Return target and authorization versions when reading folder grants, memberships or shares. Verify authority and those versions in the write transaction. Reject missing or stale versions and require refresh and confirmation. If two administrators open a folder and one revokes Zhang’s grant, the other’s stale submission must not restore it. Optional batch previews compare one snapshot and cannot replace ordinary save checks.

### P2-9 Reading, original downloads and time limits

**Frozen on 2026-12-23.** [P2-9 revision 1](enterprise-p2-9-baseline.md) and the [feasibility review](../acceptance/2026-12-23-enterprise-p2-9-review.md) define four implementation and acceptance steps. One switch per department defaults to off. Only owners or administrators who already qualify to configure the department may change it. With restrictions on, readers retain text, search and Q&A. Downloading originals requires edit or manage access on the file’s folder. P2-10 still caps shared access.

**Delivery rules.** Follow WeKnora’s action-specific checks. Ordinary previews and managed images linked from Markdown both deliver original images. Check the image’s own permissions. Restricted previews allow only text and verified derivatives. Plain text can match the original and remains copyable. Test direct requests, revisions, old citations, tighter policy and revocation during streaming. Keep existing scopes and text access in the CLI, API and MCP.

- **Assess timed grants later.** Defer them until after independent personal workspaces and centralized authentication. For expiring membership or folder grants, define a separate validity window. Check server time on each use, remove the expired grant from consideration and recompute remaining access. Test exact expiry, restart, long-running work and sole manager protection.

### P2-10 Sharing across departments within one company

**Frozen on 2026-12-23.** [Revision 1](enterprise-p2-10-baseline.md) starts with preview, followed by publication, withdrawal and restore, then reading and model access, and finally UI and joint acceptance. All four steps passed local checks. Sources use Enterprise management → Folder access → Manage sharing. Recipients explicitly select shared files in the scope picker. A live model check covered the answer, citation and saved conversation. Release acceptance remains separate under sections 9 and 10.

**Reuse WeKnora’s organization relationships and permission calculation.** WeKnora shares knowledge bases. Here, shares cover folders and start read-only, with local restrictions on model use and notes. For example, Administration manages the company organization, Finance holds the `editor` role and Engineering holds `viewer`. Finance shares the expense guide folder with the company organization. Li can search it, ask questions and open citations from Engineering. Finance receipts remain under local grants. Organization shares reach eligible departments in the company. New departments may gain existing shares when they join. Show the audience before publishing. Keep material limited to named project participants out of company-wide sharing.

1. **Publish.** The folder manager initiates publication. An owner or administrator of the source department with management of that folder confirms it. The department needs at least `editor` in the organization. Identify the share by organization, source tenant and folder IDs. Record the source enrollment ID, scope, ceiling, requester, confirmer, status and version. We propose allowing one person with both qualifications to confirm. Process the same operation ID and parameters once. Reject ID reuse with different parameters. Include the selected folder and inheriting descendants, including newly created inheriting children. Exclude independent subtrees. Require fresh confirmation before exposing existing material by restoring inheritance or otherwise expanding scope. Originals and indexes stay at the source.
2. **Authorize.** Verify active membership in the receiving department, both department states, both memberships in the same company and a valid share. For each path take the lesser of the share grant and the receiving department’s organization role, then cap by the employee’s active department rights and requested action. Take the highest surviving result. Deny if validation fails or no path remains. Evaluate local grants under P2-1. Never pool the employee’s other department identities.
3. **Read-only scope.** Initially allow authorized text previews, search and Q&A only. Sharing cannot grant downloads, editing, management, resharing or source membership. Assess Agent and machine access separately. **Keep notes within the department.** Exclude notes in shared folders from cross-department previews, search and Q&A. Hide Save as note for answers using another department’s material. On the server, check all sources used for the answer, including material omitted from the final citations. Reject cross-department, mixed or unverifiable sources without writing notes, files or indexes. Apply the same check to reopened history and direct save requests. Keep existing rules for purely local answers.
4. **Retrieval, models and citations.** Search authorized scopes per source. Preserve source and recipient tenant IDs, organization, share ID and version, both enrollment IDs, file ID, revision and digests. Recheck membership, both authorization versions and the share before returning text, calling a model, continuing output, restoring history or opening citations. Resolve legacy records only in their original tenant. Each source must permit the chosen recipient model service. Intersect policies for mixed sources. Check the actual endpoint, model and proxy before every send, including overrides and fallback. Never pass credentials between departments. Withhold restricted content if permission is uncertain, explain the Q&A limit and preserve permitted local reading.
5. **Revoke.** We propose letting a current source folder manager, department owner or administrator narrow or revoke the share without further approval from the publisher. These roles retain that authority if the publisher leaves. Revocation authority grants no right to read the content. Company-side operators need both local administrative authority and their department’s organization `admin` role. They can only reduce or revoke. Invalidate old scopes on folder changes, suspension, exit, transfer or role changes. Commit department exit and withdrawal of its publications together. Cache cleanup failure cannot preserve access. Rejoining creates a new enrollment ID. A returning source must republish. A returning recipient can only qualify for currently active company shares. Never restore revoked records.

**Acceptance.** Use real accounts in Administration, Finance and Engineering plus a dual member. Verify isolation before publication and guide-only access afterward. Cover unauthorized confirmation, repeated publication, withdrawal after the publisher leaves, new inheriting children, restoring inheritance, matching file names and IDs, source or recipient rejoining, cache cleanup failure, downgrade, old citations and revocation mid-answer. Use a controlled model endpoint to verify that unapproved text and chunks never leave. Put a local note in the shared folder and verify that other departments cannot find or cite it. Verify permitted local note saves and rejection of mixed or cross-department saves with no persisted artifacts.

#### P2 authorization recovery

Extend recovery for enabled capabilities only. P2-1 adds organizations, department membership, roles, invite codes and admission requests. Defer tables and workflows for future features.

As each feature ships, extend C2 review by stable ID to personal tenant bindings and seals, organization memberships and roles, share scopes and versions, group and timed grants and model policies. Review grants by principal type. A missing member ID alone never implies everyone. Replay later revocations from independent records and verify both source and recipient. Keep spaces sealed or sharing disabled if evidence is insufficient. Test backup → withdrawal, department exit or personal suspension → restoration of the earlier backup. Old links, sessions, jobs and shares must not regain access. Reject unknown permission states on migration and rollback.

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

**P2 planning revision (2026-12-21).** The company is the organization and departments are tenants. Retain employee invitations and confirmation by the invitee. Exclude cross-department note permissions. Clarify configuration authority, suspension, recovery, concurrent edits, organization approval, original delivery, model use and revocation. Only target contracts change. Preserve F1.1, appendices A–D and current release behavior.

**P2-1 freeze (2026-12-22).** The [review](../acceptance/2026-12-22-enterprise-p2-1-review.md) distinguishes WeKnora behavior from local adaptations. Start with compatibility cases, then control database migration, recovery, organization services and web UI. Verify Administration, Finance, Engineering and a dual-role employee. Consider P2-10 after the necessary P2-7, P2-8 and P2-9 protections. Prioritize P2-6 and the identity integration in P2-3 in the next access upgrade. Each can ship independently. See section 8 for other items.

**P2-1 storage verification (2026-12-22).** The [isolated test record](../acceptance/2026-12-22-enterprise-p2-1-review.md) covers executables from 0.1.3 to 0.1.5, interrupted migration, rollback and organization review.

**P2-1 UI revision 2 (2026-12-22).** Follow the [baseline](enterprise-p2-1-baseline.md). Reuse the user, tenant, data source network, member and folder access panels on a dedicated enterprise management page, then connect organization admission and review. Keep the preferences dialog, folder shortcut and project interaction patterns. Test entry before and after selection, lost permissions, return and drafts, collapsed account creation, narrow screens and preferences.

**P2-1 step 3 complete, step 4 partially verified (2026-12-22).** The management page and organization endpoints are connected. Department admission, review, removal and exit passed. Competing reviews committed one decision. A demoted administrator could no longer review pending requests. Organization roles grant no folder access. See the [development browser, model and concurrency results](../acceptance/2026-12-22-enterprise-p2-1-review.md).

**P2-1 step 4 local review (2026-12-22).** The [candidate review](../acceptance/2026-12-22-enterprise-p2-1-review.md) records two incorrect statements from the first run and the revised answers. Checks covered originals, history, revocation and concurrent isolation. The formal two-host matrix is pending and one inaccurate service diagnosis remains unexplained. Defer publication until the user access changes and release checks are complete.

**P2-7 freeze (2026-12-22).** The [source and behavior review](../acceptance/2026-12-22-enterprise-p2-7-review.md) is complete. Specification work may overlap pending P2-1 tests. Full P2-1 acceptance remains open. Recovery commands and actual grants are unchanged.

**P2-7 step 1 (2026-12-22).** Checklists filter fields by viewer. Folder grants, eligible members and the permission version come from a single snapshot. Database comparisons, concurrency tests and browser checks in both languages passed. A separate expected failure reproduced retained rights after recovery and reactivation. Step 2 covers normal handover, departure and stale form rejection. Steps 3 and 4 cover emergency recovery and acceptance across all access paths.

**P2-7 step 2 (2026-12-22).** Normal handover, departure, browser account state changes and stale form protection are implemented. Checks covered concurrent actions, lost responses, rollback on audit failure, dual membership and real browser behavior. Step 3 still needs operator preview and recovery with removal of superseded grants. Step 4 acceptance remains pending. Release is on hold.

**P2-7 step 3 (2026-12-22).** Emergency suspension, read-only preview and versioned recovery are implemented. A former owner who signs in again cannot reclaim transferred management rights. Other valid grants remain. With no transfer, the original grants apply once both account and department are active. [Acceptance notes](../acceptance/2026-12-22-enterprise-p2-7-review.md) distinguish the indexing and search comparison against 0.1.5 from earlier P2-1 Excel prompt corrections. Step 4 remains open. Release is on hold.

**P2-7 step 4 (2026-12-22).** Local checks covered three departments, dual membership, normal and emergency transfers, stale tabs, narrow screens, revocation during answers, downloads, API calls, MCP calls and jobs, and restoration from a stopped instance. Originals, citations and access scopes matched expectations. After admission the model described receipt 3 as repeating receipt 2. The matching receipts were 1 and 3. This fails section 9.2. The [acceptance record](../acceptance/2026-12-22-enterprise-p2-7-review.md) tracks the answer defect separately. Retrieval, indexing, query processing and prompts were unchanged. The formal two-host matrix was not repeated.

**P2-7 step 4 follow-up (2026-12-22).** Both editions received the complete receipt. We revised the enterprise guidance for listing distinct values and extended the offline check. Before and after admission the answer listed three distinct IDs, cited the correct source and included the original details. All seven cases passed. Six conversations reopened and revocation prevented a model call. Retrieval, indexing, calculations and access checks were unchanged. See [section 8 of the acceptance record](../acceptance/2026-12-22-enterprise-p2-7-review.md#8-去重题复现和修订2026-12-22). Step 4 passed locally. Release remains on hold.

**Alignment with Personal (2026-12-22).** The previous 7/7 applied to the earlier build with additional enterprise instructions. Those instructions have been removed and web deep search now uses the personal file ranking rules. The controlled comparison passed for tools, evidence, quick search and deep search. The new browser run passed 6/7. The Excel question including hidden rows failed the original criteria. The personal run also lacked citations for every row. P2-8 and release were paused. Access work resumed after the comparison review. Track the shared Excel issue separately and keep release on hold.

**Sequence for user access changes (2026-12-22).** Review each item against the WeKnora source and local folder access rules in Section 5 and the table below. Freeze each implementation scope before coding. F1.1 and P2-1 acceptance criteria are unchanged.

1. P2-7 covers department transfers, departures, handover, emergency suspension and recovery. Check owners, direct folder managers, keys, sessions and active jobs.
2. P2-8 explains effective access and checks versions when saving membership and folder changes. Test that a stale form cannot reinstate a grant revoked by a second administrator.
3. P2-9 checks the distinction between reading content and downloading originals across the browser, CLI, API and MCP. Preserve defaults for existing deployments.
4. After verifying the necessary safeguards above, test P2-10 read-only sharing of explicitly selected folders within the company, revocation and recovery. Apply Sections 9 and 10 to the release candidate after the access changes are complete.

**Priorities for future access upgrades (2026-12-23).** P2-9 and P2-10 complete the scope of this round. Prioritize P2-6 independent personal knowledge workspaces and P2-3 centralized authentication (LDAP, OIDC and related systems) in the next access upgrade. Both have equal priority. Choose their order based on demand. Department groups, expiring grants, batch permission change previews and centralized concurrency scheduling and quotas come after both. Defer all six items and exclude them from this release’s acceptance criteria. Keep existing concurrency safeguards unchanged.

### 8.2 Decide subsequent work from evidence

Evaluate each item independently. Meeting an entry condition starts an assessment or prototype. Rollout still requires acceptance. Record why work was not triggered, was deferred or stopped.

| Item | Entry condition |
| --- | --- |
| P2-1, P2-10 | Verify the company organization, department isolation and concurrent appointments before accepting cross-department sharing and revocation |
| P2-6 and P2-3 centralized authentication | Equal first priorities for the next access upgrade. Verify sole-owner suspension and recovery for personal workspaces. Check external identity binding, suspension and existing folder permissions for centralized authentication |
| P2-7 through P2-9 | Verify emergency suspension and recovery, stale saves and restricted previews. Assess batch previews and timed grants separately. Rehearse model restrictions, revocation and restore before enabling sharing |
| P2-2 and P2-4 | Evaluate connectors and feedback separately as needed |
| Department groups, timed grants, batch permission previews and P2-5 | Follow both priority upgrades. Evaluate each against demand and resource measurements |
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

#### Personal reference and enterprise access boundaries (2026-12-22)

The reference for this work is Personal `main` at `6366f55f824da2800b996e45b1e98ea7fa764c06`. Pin the reference again at each sync. **Shared computation.** Maintain parsing, indexing, retrieval and answers together against the personal edition baseline, including P2-10. Run `node tests/enterprise-prompt-e2e.cjs` and the isolated `--inspection` comparison. See [Excel review](../acceptance/2026-12-23-enterprise-p2-10-review.md). The 0.1.6 comparison applies the shared Excel source location fix to that commit. Personal remains the baseline for parsing, indexing, quick and deep search, answers, tool calls and citations. Use upstream SAG-Wiki to trace differences and retain this project’s default indexing of hidden rows.

1. For the same originals, readable files, settings and model, use the personal rules for parsing, chunking, indexing, quick search, deep search, answers and citations. The search page keeps the personal file limit. Answer tools and programmatic APIs keep their own limits. Apply access checks before ranking.
2. Adapt only identity, directory scope, exact files and versions, private path and error handling, revocation and final access checks. Check authorization before scoring and before returning results. Compare system messages, tool definitions, arguments and every business field in tool results. Explicitly verify how protected paths map to file IDs. Do not add instructions for individual test questions or rewrite model answers.
3. Install Docling document and media components once per deployment. Keep originals, conversions, indexes and model credentials within their tenant. OCR worker pools belong to tenant services. Isolated tests may read a matching deployment bundle with a separate test data directory. Keep the current concurrency scheduling and worker pool policy unchanged in this phase.
4. Keep the criteria in section 9.2. Assess parity and factual correctness separately. Compare failures with the personal edition and record shared issues without introducing enterprise-only prompts.

### 9.2 Per-question checks and pass criteria

1. Before execution pin the question, role, tenant, folder scope, file SHA-256 and revision, page or sheet rows, counting rules, expected facts and abstention conditions. For default-scope questions give no filename hints or manual search narrowing.
2. Use redacted examples for hidden rows, duplicates, same-name revisions, missing access and insufficient evidence. Use a count case with 12 visible and 14 hidden matching records and no duplicates. Expect 26 with hidden rows included and 12 with visible rows only. A response giving both 17 and 26 for the same scope fails even if the citation matches. Use a separate duplicate case with a specified deduplication key and expected count.
3. Preclassify cases under D4 as answerable, authorized with insufficient evidence or unauthorized. Open originals for answerable facts and locations. For insufficient evidence require an explicit gap and allow no citations. Reopen both classes from history. Preserve denial evidence without requiring a conversation or citation for unauthorized actions.
4. Record pass, failure or unrun status and reason per case. Missing cases, contradictions, unsupported facts, wrong citations, missing required history or unauthorized access cannot pass. Check history, notes, citations and subsequent model input after revocation. Exit status and source matches are supplementary.

**Inspection count including hidden rows, 2026-12-23.** The owner retained the row coverage requirement for this case. One independent Enterprise answer from the live model must correctly count 26 and directly cite all 26 distinct records. Verify coverage by inspection ID, source content and file revision. Counting citation markers, listing retrieved evidence, controlled outputs and successful replays cannot establish this result. Other questions retain their existing criteria.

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

The current `.github/workflows/pr-e2e.yml` matches main only. List actual enterprise tests and manual evidence and add an enterprise automation entry point. Inspect individual live-model results and verify target citations and conversation identifiers. See the [P0-0 two-host workload results](../acceptance/2026-12-19-enterprise-f11-lan.md). Apply Section 9.1 to the candidate and record failures and untested cases separately.

Save redacted results in `docs/acceptance/<date>-enterprise-<phase>.md`. Include candidate identity, environment, browser, roles, model, expected and actual facts, citation locations, traceable conversation or request identifiers, results per load tier, commands and failure or skip reasons. Keep originals, secrets and sensitive answers in a controlled environment. Missing evidence or a failed required check blocks completion and release.

## 10. Cross-phase verification

- **Revocation boundary.** After a permission change, account freeze, tenant pause or key revocation commits, recheck identity, scope and versions before the next protected read, output, model submission or write publication. Deny unauthorized actions and cancel affected work. Record commit and stop times. Already delivered bytes cannot be recalled.
- **Recovery.** Define status and recovery for database failures, low disk, unavailable components or object storage, unexpected process exit and restart. Check unrelated tenant availability, originals, revisions, intents, audit and idempotent retries.
- **Secrets.** Allow only necessary transient entry or existing one-time key delivery. Never echo passwords. Keep secrets out of persistent client state, logs, errors, audit and exports. Use mode 0600 for sensitive backups.
- **Docs and release.** Update both languages in `docs-site/content/docs/` and relevant redacted screenshots when UI, commands, installation or support change. Run `npm --prefix docs-site run build` and check links and search. Accept the candidate, verify content, commit in Chinese, push and release only with current authorization. Link downloads only to published releases.

## 11. Definition of done

- **P0/P1** Specification F1.1 is frozen. Implementation completion requires real workspace baselines, measured limits, applicable mandatory tiers in A, functional and fault tests in B–D, deployment and process checks and Sections 9 and 10. Claim only validated capacity.
- **P2/P3** Freezing defines the specification. Track implementation and open tests until acceptance. Record final outcomes as untriggered, deferred, prototype failed or accepted. Untriggered optional backends do not block other work. Claim only verified capabilities. Preserve default single-server compatibility.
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
| Users, tenants, permissions and audit | P0-1 through P0-3, P1-1 sessions, P2-1, P2-3, P2-6 through P2-10 | **WeKnora** 0.9.1, `91da83771` | OWASP ASVS, Password Storage, Credential Stuffing Prevention, Logging, NIST SP 800-63B and applicable identity protocols | Section 12.3 separates reference flows from local extensions. Retain folder grants and recovery semantics. Apply B3 for account cooldown |
| Tenant storage quotas | Storage portion of P2-5 | **WeKnora** at the same revision | Local operation recovery and metering tests | Reference default quotas and ingestion checks. Assess scheduling separately |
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

P0-0 and P3-1 measurements, P1-2 guidance and P1-4 admission tests use project behavior and tests without an external architecture reference. Select references for P2-4 and the scheduling part of P2-5 when triggered. The version of `pros/WeKnora` was checked in the main working tree. The enterprise branch does not include that directory. Pin remaining versions, sections and dates when starting each module. Test SQLite and PostgreSQL as distinct backends.

### 12.3 WeKnora Reference Scope and Adaptation Boundaries

**WeKnora is the sole primary reference for accounts, tenants, permissions and audit.** The table below covers P0-1 through P0-3 and P1-1 sessions. See [12.3.1](#1231-p2-source-index) for P2. Apply local authorization boundaries, appendices B and D and Section 10 for acceptance.

**Source location.** Read-only check on 2026-12-17 under `pros/WeKnora/` in the main working tree, repository `Tencent/WeKnora`, `VERSION=0.9.1`, commit `91da837714736d80502eaf963d036bc5e89939a4`. From the enterprise tree run `git worktree list` to locate the main tree, then `git -C <main-worktree>/pros/WeKnora rev-parse HEAD`. If the revision differs, use `git show <pinned-commit>:<relative-path>` inside the reference repository. Paths in column two start at the WeKnora root. Line numbers apply only to this revision.

| Work | WeKnora source and entry points | Behavior to examine | Super-SAG mapping and differences |
| --- | --- | --- | --- |
| Provisioning and login | `CreateSystemUser` at `internal/handler/system.go:1834`, `AdminCreateUser` at `internal/application/service/user.go:905`, `Login` at `internal/handler/auth.go:260` | System administration, account validation and creation audit | `src/components/PlatformUsers.svelte` and `platform_add_user` in `core/src/enterprise/control/platform.rs`. Require an explicit regular password and reject duplicate accounts. Exclude automatic generation and return of `generated_password` |
| Change, reset and sessions | `ChangePassword` at `internal/handler/auth.go:779`, `ResetUserPassword` at `internal/handler/system.go:1759`, `ChangePassword` at `internal/application/service/user.go:829` and `AdminResetPassword` at line 875 | Verify the old value and prevent reuse for self-change. Reject administrator self-reset. Revoke logins on change or reset | `core/src/enterprise/control.rs` and `core/src/http_api/enterprise.rs`. Keep Argon2, Cookie and Origin. Apply B1 atomic version changes and administrator reauthentication. Treat keys and jobs separately under B2. D1 defines local session listing |
| Freeze and last administrator | `SetUserStatus` at `internal/handler/system.go:1705`, `SetUserActive` at `internal/application/repository/user.go:279` and `RevokeSystemAdmin` at line 334 | Status changes, last administrator protection and rollback on revocation failure | `platform_set_user_enabled`, `set_user_enabled` and `set_system_admin`. Concurrent freezes and privilege removals must leave one administrator. Retain different tenant governance rules for web and operator CLI |
| Create and switch tenants | `CreateTenant` at `internal/handler/tenant.go:235`, `BuildLoginMemberships` at `internal/application/service/user.go:369` and `SwitchTenant` at line 1290, `resolveTenantRole` at `internal/middleware/auth.go:795` | Membership lists, selected identity and role revalidation | `platform_create_tenant`, `platform_set_tenant_enabled` and `Control::switch`. Use `X-Sag-Tenant` and `X-Sag-Scope` and reject stale scope. Platform status never grants tenant or folder rights automatically |
| F1.1 invitations, roles and departure (retained) | `Create`, `Accept` and `Revoke` in `internal/application/service/tenant_invitation.go`, `AddMember`, `UpdateRole` and `RemoveMember` in `internal/application/service/tenant_member.go`, `HasPermission` at `internal/types/tenant_member.go:59` | Invitation, acceptance and removal. Roles are `owner/admin/contributor/viewer` with multiple owners allowed | `Control::invite`, `Control::accept` and `Control::edit_member`. Keep owner/admin/member, a single owner, folder ACLs and fresh membership IDs on reinvitation. Exclude four-tier roles, invite links and email registration from F1.1 |
| Login protection | `internal/router/routes_auth_tenant.go:237` and `PublicAuthRateLimit` at `internal/middleware/auth_public_ratelimit.go:121` | Check route boundaries and 429 responses. This middleware covers invitation registration and lookup. The login route omits it | Apply B3 and D1 to account cooldown in enterprise HTTP and `Control::sign_in`. Keep password slots and add login audit. Omit invitation IP throttling |
| Tenant and platform audit | `ListTenantAuditLog` at `internal/handler/audit_log.go:54` and `ListSystemAuditLog` at line 216, `List` at `internal/application/repository/audit_log.go:43`, `LogDenied` at `internal/application/service/audit_log.go:83` | Separate authorization, action and result filters, descending ID cursors and denied events | WeKnora limits system view to `tenant_id=0`. Here platform rows use `tenant_id IS NULL` and system administrators may also query redacted cross-tenant events. Tenant views stay local. D2 and D3 define snapshots, retention, CSV and write failures |
| Concurrency and UI regression | `TestConcurrentAdminChangesKeepOneActiveAdmin` and `TestSetUserActiveRollsBackWhenRevocationFails` in `internal/application/repository/user_status_test.go`, `internal/application/repository/audit_log_scope_test.go`, `frontend/src/views/settings/TenantMembers.test.ts` and `frontend/src/views/system/SystemAuditLogRace.test.ts` | Concurrent admin changes, rollback, member operations, scope filters and out-of-order responses | Reproduce through local contract tests and real browsers. After tenant switch or demotion stale responses must never replace the current view. Never deliver partial exports |

Read `website-docs/03-features/01-tenant-auth.md`, `website-docs/03-features/20-platform-admin.md` and `website-docs/03-features/16-observability.md`. Preserve SQLite, folder grants and operation recovery. Exclude the reference JWT, ORM and asynchronous frameworks. F1.1 excludes organization sharing and quotas. The root `LICENSE` was checked. No code was reused. Before changing the pinned version record differences, update contracts and rerun the affected tests.

#### 12.3.1 P2 source index

Reviewed on 2026-12-23. Columns two and three refer to WeKnora at `91da83771`. Column four uses the P2-10 step 4 working tree based on Super-SAG Enterprise `6d91fc9`. Each language has 218 references to 209 source locations. [Section 5](#5-p2-respond-to-customer-needs-or-resource-risks) gives the workflows and acceptance criteria.

| Item | WeKnora files and entry points | Reference contract | Super-SAG implementation and differences |
| --- | --- | --- | --- |
| P2-1 Company and departments | `internal/types/organization.go:61` Organization, `internal/types/tenant.go:86` Tenant, `internal/types/organization.go:115` OrganizationTenantMember | The organization admits department tenants. The representative is for display and audit only. | The organization, department membership and request tables at `core/src/enterprise/control.sql:284`, `core/src/enterprise/control.sql:297` and `core/src/enterprise/control.sql:307` reuse tenant IDs. |
| P2-1 Employees and departments | `internal/types/user.go:109` User, `internal/types/tenant_member.go:86` TenantMember, `internal/types/tenant_member.go:59` HasPermission | Membership holds role and status for the employee in that department. | Switch identities at `core/src/enterprise/control.rs:838`. Tree::level at `core/src/enterprise/library.rs:620` evaluates department-local grants only. |
| P2-1 Invitation entry | `frontend/src/views/settings/TenantMembers.vue:1393`, `internal/router/routes_auth_tenant.go:137`, `internal/handler/tenant_invitation.go:265`, `internal/handler/tenant_invitation.go:304` | The web flow invites registered users by email and role. Its regular route requires Owner. `tenant.auto_accept_invitation` defaults to off. A separate direct-add route exists at `internal/router/routes_auth_tenant.go:120`. | Retain `src/components/TenantMembers.svelte:75`, `core/src/http_api/enterprise.rs:847` and `core/src/enterprise/control.rs:1013`. Owners or administrators invite ordinary members by login. Omit automatic acceptance, direct addition, invite links and email registration. |
| P2-1 Confirmation by the invitee | `frontend/src/components/MyInvitationsDialog.vue:159`, `internal/router/routes_auth_tenant.go:179`, `internal/application/service/tenant_invitation.go:143` Create, `internal/application/service/tenant_invitation.go:210` Accept, `internal/handler/tenant_invitation.go:554` | The default path stores invitations separately, checks the invitee, pending status and expiry, then calls AddMember after acceptance. It attempts to set a first default tenant if missing. | `src/WebApp.svelte:167`, `core/src/http_api/enterprise.rs:817`, `core/src/enterprise/control.rs:851`. Confirmation activates the same membership ID. Select the department separately at `core/src/enterprise/control.rs:838`. |
| P2-1 Repeated invitations and removal | `internal/application/service/tenant_invitation.go:164`, `internal/application/service/tenant_invitation.go:179`, `internal/application/service/tenant_invitation.go:326` Decline, `internal/application/service/tenant_invitation.go:371` Revoke | Existing members and duplicate pending invitations produce conflicts. An invitee may decline. Revocation applies only to pending invitations. | `core/src/enterprise/control.sql:28`, `core/src/enterprise/control.rs:1017`, `core/src/enterprise/control.rs:1066`. Return the original ID on repeat invitations. Retain removal without adding decline or expiry flows. |
| P2-1 Organization creation | `internal/router/routes_agent.go:107`, `internal/application/service/organization.go:79` CreateOrganization, `internal/application/service/organization.go:126` | Check department authority, pin the owner tenant and enroll it as admin. Attempt compensating deletion if enrollment fails. | Enter Organizations at `src/components/EnterpriseManagement.svelte:84` and create at `src/components/TenantOrganizations.svelte:76`. The route at `core/src/http_api/enterprise/organizations.rs:67` calls `core/src/enterprise/control/organizations.rs:271` through `core/src/enterprise/control.rs:900` to create the organization, lead membership and audit record atomically. |
| P2-1 Admission and roles | `internal/router/routes_agent.go:114`, `internal/handler/organization.go:1002` ReviewJoinRequest, `internal/application/service/organization.go:544` JoinByInviteCode, `internal/application/service/organization.go:703` ReviewJoinRequest, `internal/application/service/organization.go:442` UpdateTenantMemberRole | In addition to organization codes, searchable organizations allow joining or applying by ID at `internal/application/service/organization.go:293`. See `internal/application/service/organization.go:720` for role precedence. | Join or apply at `src/components/TenantOrganizations.svelte:86`. Review and edit roles at `src/components/TenantOrganizations.svelte:97`. The server checks visibility at `core/src/enterprise/control/organizations.rs:221` and rechecks identity and version at `core/src/enterprise/control/organizations.rs:310`. Employee invitations and folder grants remain independent. |
| P2-3 Single sign-on | `internal/handler/auth.go:432` OIDCRedirectCallback, `internal/application/service/user.go:547` LoginWithOIDC, `internal/application/service/user.go:1916` provisionOIDCUser | Separate callback validation from first login provisioning. Apply the account creation policy. | Reuse membership listing in `core/src/enterprise/control.rs:826` and switch checks in `core/src/enterprise/control.rs:838`. An external login grants no folder access. |
| P2-5 Storage quotas | `internal/application/service/tenant_storage_quota.go:22` ResolveDefaultTenantStorageQuota, `internal/application/service/tenant.go:58`, `internal/application/service/knowledge_create.go:138` | Set the quota on workspace creation and check usage on ingestion. | Review `core/src/enterprise/control.rs:514` and `core/src/enterprise/library.rs:2588`. Design concurrent reservations, reconciliation and scheduling locally. |
| P2-6 Provisioning | `internal/application/service/system_setting.go:147`, `internal/handler/auth.go:123` resolveDefaultTenantMode, `internal/application/service/user.go:167` Register | Ordinary accounts use `create_personal` or `tenantless`. Invite-link registration always uses `tenantless` at `internal/handler/auth_register_by_invite.go:189`. | Separate account creation at `core/src/enterprise/control/platform.rs:133` from department creation at `core/src/enterprise/control/platform.rs:215`. Accepting a department invitation never provisions a personal tenant. |
| P2-6 Personal tenant | `internal/application/service/user.go:176`, `internal/application/service/user.go:211`, `internal/application/service/user.go:227`, `internal/application/service/tenant_member.go:211` EnsureOwner | WeKnora creates a regular tenant and assigns the employee as owner. It attempts cleanup on failure to create the account or its owner membership. | Reuse `core/src/enterprise/control.rs:514` new_tenant, `core/src/enterprise/control.rs:527` provision and `core/src/enterprise/mode.rs:106` prepare_tenant. Exclusive personal use, unique binding and sealing are local rules. Resume by stable ID and account for governance at `core/src/enterprise/control.rs:337`. |
| P2-6 Asset ownership | `internal/types/knowledgebase.go:64` TenantID, `internal/types/knowledgebase.go:70` CreatorID, `internal/application/service/knowledgebase.go:144`, `internal/router/routes_knowledge.go:73` | Store the workspace on creation. Synthetic API key identities leave the creator empty. Some mutations check creator or administrator status. | Review `core/src/enterprise/control.sql:63`, initial registration at `core/src/enterprise/library.rs:2703` and replacement at `core/src/enterprise/library.rs:2791`. Check current grants on access. |
| P2-7 Handover | `frontend/src/views/settings/TenantMembers.vue:321`, `internal/application/service/tenant_member.go:309` UpdateRole, `internal/application/service/tenant_member.go:400` RemoveMember, `internal/application/service/tenant_member.go:432` cleanupRemovedMemberState | Ensure another owner remains before demotion or removal. Cleanup of workspace pointers and token revocation follows removal on a best-effort basis. | Preserve the single-owner transfer and removal transaction at `core/src/enterprise/control.rs:1027` and job shutdown at `core/src/enterprise/control/jobs.rs:26`. Use transactional protections from `internal/application/repository/tenant_member.go:203` and `internal/application/repository/tenant_member.go:244`. Keep a single owner per department and hand over one duty at a time. |
| P2-7 Exceptional access | `internal/application/repository/user.go:279` SetUserActive, `internal/middleware/auth.go:828` resolveTenantRole | Account suspension and token revocation share a transaction. Special access and recovery of empty spaces have separate conditions. | Check `core/src/enterprise/control/platform.rs:163` and `core/src/enterprise/control.rs:337`. Check suspension in `core/src/enterprise/control/recovery.rs:153`, preview in `core/src/enterprise/control/recovery.rs:190` and recovery in `core/src/enterprise/control/recovery.rs:209`. Enforce local folder governance without automatic promotion. |
| P2-7 read-only checklists | Same membership and suspension rules as above | Recheck membership and department scope. The checklist is a local extension of folder permissions. | `core/src/enterprise/control/handover.rs:93`, `core/src/enterprise/control/handover.rs:117`, `core/src/enterprise/library.rs:1187`, `src/components/Handover.svelte:24`. Only show names of folders the viewer manages. The platform view shows identities and counts only. |
| P2-7 normal handover | Reuse membership and account state workflows | Protect ownership within the transaction. Super-SAG also checks folder managers and form versions. | `core/src/enterprise/control.rs:1049`, `core/src/enterprise/library.rs:1228`, `core/src/enterprise/control/platform.rs:185`. Transfers, removals, sensitive folder changes and browser account changes use the version observed at review time. |
| P2-8 Explaining access | `frontend/src/views/organization/OrganizationSettingsModal.vue:572`, `frontend/src/views/organization/OrganizationSettingsModal.vue:623`, `internal/application/service/kbshare.go:481` CheckTenantKBPermission | Show the caller’s effective permission for a shared knowledge base and explain the calculation. | Use Tree::for_member at `core/src/enterprise/library.rs:574` for local access. `core/src/enterprise/library/folder_access.rs:5` explains access for the caller and members within the managed scope. Cross-department sharing follows P2-10. |
| P2-9 Original downloads | `internal/router/routes_knowledge.go:82` BatchDownloadKnowledge, `internal/router/routes_knowledge.go:150` DownloadKnowledgeFile, `internal/router/routes_knowledge.go:151` PreviewKnowledgeFile | User previews require Viewer and read access. Downloads require Contributor or higher and write access. API keys have separate capability checks. | `core/src/http_api/enterprise.rs:2357` retains text access. `core/src/http_api/enterprise.rs:2414` checks original downloads at `core/src/enterprise/library/download.rs:95`. See `src/lib/enterprise-connection.ts:617` for downloads and `src/lib/enterprise-connection.ts:1094` for standalone images. Preserve the intersection of member and key scopes. The department setting uses `src/components/TenantFolderAccess.svelte:20`, `core/src/http_api/enterprise.rs:2248` and `core/src/enterprise/library/download.rs:58`. |
| P2-9 Preview content | `internal/handler/knowledge.go:2125`, `internal/handler/knowledge.go:2168`, `internal/application/service/knowledge.go:845` | Preview and download can both read the original. Route permissions do not isolate original bytes. | Check text at `core/src/http_api/enterprise.rs:2357` and figures at `core/src/http_api/enterprise.rs:2141`. Distinguish converted assets and managed originals at `core/src/enterprise/library.rs:308` and check citation display at `core/src/http_api/enterprise/workspace.rs:137`. |
| P2-9 Expiry | `internal/types/tenant_api_key.go:34`, `internal/types/organization.go:196` KnowledgeBaseShare | Key expiry is checked at `internal/application/service/tenant_api_key.go:98`. Expiry at `internal/types/tenant_invitation.go:97` applies to the invitation only. No equivalent expiry for membership or knowledge base grants was found. | If commissioned, enforce expiry in `core/src/enterprise/control.rs:219` and folder checks. |
| P2-10 Publication and management | `internal/types/organization.go:196` KnowledgeBaseShare, `internal/router/routes_agent.go:194`, `internal/application/service/kbshare.go:79` ShareKnowledgeBase, `internal/application/service/kbshare.go:236` canManageShare | The route checks creator or administrator at `internal/router/rbac.go:449`. The source tenant must own the resource and hold at least organization editor. Republishing can update the grant at `internal/application/service/kbshare.go:125`. | Folder-level confirmation, retries that preserve grants and fresh confirmation of expansions are local rules. Setting independent permissions at `core/src/enterprise/library.rs:1209` also narrows the approved scope. See `core/src/http_api/enterprise.rs:2255` for preview, `core/src/enterprise/library/share_preview.rs:7` for inheritance and `core/src/enterprise/control/organizations.rs:479` for audience. See `core/src/enterprise/control.sql:323` for storage, `core/src/enterprise/library/shares.rs:125` for approval, `core/src/enterprise/library/shares.rs:338` and `core/src/enterprise/library/shares.rs:354` for new and independent folders. |
| P2-10 Sharing UI | `frontend/src/views/knowledge/settings/KBShareSettings.vue:243`, `frontend/src/views/knowledge/settings/KBShareSettings.vue:264`, `frontend/src/views/knowledge/settings/KBShareSettings.vue:306`, `frontend/src/views/organization/OrganizationSettingsModal.vue:1755` | Select an organization, list shares and refresh after submission. Both the source and the organization can withdraw. | `src/components/FolderSharing.svelte:76` handles applications, approvals and withdrawals in Folder access. `src/components/SharedFiles.svelte:24` previews text. `core/src/enterprise/library/shared.rs:230` exposes only authorized source labels. `src/lib/enterprise-connection.ts:300` and `src/App.svelte:591` respond to grant changes. `core/src/http_api/enterprise/workspace.rs:146` flags shared conversations. |
| P2-10 Access and retrieval | `internal/application/service/kbshare.go:481` CheckTenantKBPermission, `internal/application/service/kbshare.go:69` applyTenantRoleCap, `internal/application/service/knowledgebase_search_shared.go:35` fetchKnowledgeDataWithShared, `internal/application/service/knowledgebase_search_shared.go:74` listChunksByIDWithShared | Take the lesser of the share and recipient organization role, cap tenant Viewers at read-only and take the strongest eligible path. Authorize materials and chunks for the original caller. | Local filtering remains at `core/src/enterprise/library.rs:2192`. `core/src/enterprise/library/shared.rs:80` and `core/src/enterprise/library/shared.rs:135` check the caller, both memberships and source folder scope. `core/src/http_api/enterprise.rs:994` combines results from explicitly selected stores. |
| P2-10 Withdrawal and exit | `internal/application/service/kbshare.go:187` RemoveShare, `internal/application/service/organization.go:396` RemoveTenantMember, `internal/application/service/organization.go:432` revokeTenantShares | At the service layer, the original publisher with Contributor or higher in the source tenant, or a current source Admin or higher, may manage a share. Organization-side administrators meeting both role requirements may only lower or revoke. `internal/application/service/organization.go:421` removes membership before attempting cleanup. Reads still check both memberships. | Source departure and withdrawal commit together at `core/src/enterprise/library/shares.rs:381`. Restore review records each withdrawal at `scripts/enterprise_review.py:231`. Combine bump_acl at `core/src/enterprise/control.rs:324` with share versions. Revocation must work even if cache cleanup fails. |
| P2-10 Agent scope | `internal/application/service/agent_share.go:204` ShareAgent, `internal/application/service/agent_share_scope.go:29` checkAgentKBScopeShareable, `internal/application/access/knowledgebase.go:127` | Check the bound scope when sharing. Eligible shared agents offer an additional read-only path. | Exclude this extra path in this phase. Agents, citations and tools cannot grant department members additional access. |
| P2-10 Shared Q&A model | `internal/application/service/session_qa_helpers.go:139` resolveChatModelID, `internal/application/service/session_knowledge_qa.go:276` selectChatModelID | Check KB read access before resolving a KB model in its owning tenant. A valid request may specify a caller model. | `core/src/http_api/enterprise.rs:1371` uses the current department settings. `core/src/enterprise/library/shared.rs:341` and `core/src/enterprise/shared_model.rs:66` require every source to approve each request. See `core/src/enterprise/library/shared.rs:429` and `core/src/http_api/enterprise/notes.rs:111` for history and notes. |

**Reference tests and local acceptance cases.** WeKnora tests supply scenarios. Verify the expected local results separately.

| Scenario | WeKnora test | Expected Super-SAG result |
| --- | --- | --- |
| Account without a tenant | `internal/application/service/user_provisioning_test.go:69`, `internal/application/service/user_provisioning_test.go:91` | An account alone grants no department access. Acceptance activates only that membership and preserves any personal workspace and other memberships. |
| Personal provisioning | `internal/application/service/tenant_storage_quota_test.go:77`, `internal/application/service/tenant_member_test.go:454` | The references test quota and owner registration separately. Also test that concurrent requests and recovery produce only one personal tenant and owner membership, leaving department memberships intact. |
| OIDC callback | `internal/application/service/user_oidc_pkce_test.go:87` | With PKCE enabled, a missing verifier must fail before requesting a token. Independently verify no session or membership creation and test the four workspace combinations. |
| Storage quota | `internal/application/service/tenant_storage_quota_test.go:62` | Check each provisioning path. Meter departments independently and avoid charging twice for shared references. |
| Membership removal | `internal/application/service/tenant_member_test.go:331` | Invalidate the former membership, session scope and keys. Reinvitation and acceptance restore no previous personal grants. |
| Invitee confirmation | `internal/application/service/tenant_invitation_test.go:275`, `internal/application/service/tenant_invitation_test.go:287` | Retain `core/src/enterprise/tests.rs:107` for invitee confirmation, isolation and reinvitation. Pending IDs must survive upgrades unchanged. |
| Repeated invitations and removal | `internal/application/service/tenant_invitation_test.go:251`, `internal/application/service/tenant_invitation_test.go:263`, `internal/application/service/tenant_invitation_test.go:364` | Repeat invitations return the same ID. Repeat acceptance grants nothing extra. Check state and audit in commit order during concurrent removal. If acceptance commits first, a subsequent successful removal ends the active membership. Never reuse the old ID. |
| Ownership transfer | `internal/application/service/tenant_member_test.go:509` | Upstream allows multiple owners. Keep exactly one active owner in each active department here. |
| Read-only download | `internal/router/router_knowledge_download_test.go:81`, `internal/router/router_knowledge_download_test.go:97`, `internal/router/router_knowledge_download_test.go:113`, `internal/router/router_knowledge_download_test.go:134` | Use single and batch download denials as references. Verify no original stream or unauthorized image is delivered by restricted previews. Plain text may match the source. |
| Shared model selection | `internal/application/service/session_shared_chat_model_test.go:79`, `internal/application/service/session_shared_chat_model_test.go:126`, `internal/application/service/session_shared_chat_model_test.go:162` | Test model ownership, overrides and fallback. Withhold material unless every source allows delivery. |
| Share downgrade | `internal/application/service/share_management_test.go:87` | Organization administrators cannot increase permissions granted by a source department. |
| Department exit | `internal/application/service/share_management_test.go:136` | Leaving withdraws the source department’s shares without changing independent shares by other departments. |
| Lapsed sharing | `internal/application/service/share_management_test.go:161` | Stale records cannot confer access through an invalid organization or department relationship. |
| Expanded Agent scope | `internal/application/service/agent_share_scope_test.go:109` | Recheck the employee’s access after changing folder bindings. Keep ungranted material out of the model context. |

**Local P2 target contract.** Keep existing invitation, acceptance and removal endpoints and states. P2-1 checks the organization version on changes. P2-8 adds version checks for existing member and folder forms. Revalidate actor, tenant, target and version before changing access. Commit organization, share, membership or folder changes, affected authorization versions and audit records in one control database transaction. Roll back on failure. Preserve recovery records for file and index work. Apply Section 10 before subsequent reads, output or job publication. Use three department tenants in the same company, a dual member and an unauthorized control member in a real browser. Record grants before and after, denials, when in-flight work stopped and the answer and citation evidence from Section 9.

**Additional local checks.** Review configuration at `core/src/enterprise/library.rs:863` and `core/src/http_api/enterprise/settings.rs:280`, concurrent saves at `src/components/DirectoryAccess.svelte:67` and `core/src/enterprise/library.rs:1235`, and source identity at `core/src/enterprise/library.rs:206`. Verify model selection at `core/src/http_api/enterprise.rs:1371` and note restrictions at `core/src/http_api/enterprise/notes.rs:111`. Extend the recovery inventory at `scripts/enterprise_review.py:137` and release checks at `scripts/enterprise_review.py:611`.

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
