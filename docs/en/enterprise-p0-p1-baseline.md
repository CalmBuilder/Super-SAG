# Enterprise P0 and P1 implementation baseline

[Back to the plan](enterprise-evolution-plan.md) · [简体中文](../zh-CN/企业版P0-P1实施基线.md)

**Specification F1.1 frozen on 2026-12-17.** Source comparison point `d632186011761587b38e9a273b615d7da364885c`. These interfaces, commands, parameters and decisions define future implementation and acceptance. New commands are unavailable for operations. Capacity and timing await measurement.

| Look up | Plan items | Required evidence |
| --- | --- | --- |
| [A Load and acceptance parameters](#a-load-and-acceptance-parameters) | P0-0, P1-4 and later P3-1 retests | Raw tier counts, tenant percentiles, failure and recovery timelines |
| [B Account and job transitions](#b-account-and-job-transitions) | P0-1, P0-2, P1-1 | Controlled clock, concurrent commit order, old identities and job reviews |
| [C Backup restore and rollback](#c-backup-restore-and-rollback) | P0-4, P1-2, P1-3 | Manifest, interruption points, isolation, reconciliation and rollback records |
| [D Interfaces and acceptance decisions](#d-interfaces-and-acceptance-decisions) | P0-1 through P0-3, P1-1, P1-3, plan Section 9 | Requests, responses, audit rows, exported IDs, facts and evidence per case |

The plan defines scope, sequencing and release requirements. This appendix defines specific inputs, states and decisions. Check the WeKnora sources for accounts, tenants, permissions and audit in [plan Section 12.3](enterprise-evolution-plan.md#123-weknora-reference-scope-and-adaptation-boundaries). Both languages share identifiers. Record changes with a new revision and scope under Section 8 of the plan.

## A Load and acceptance parameters

### A1 Comparable runs

- Use an isolated server with 4 cores, 8 GiB RAM and SSD, a separate load generator and LAN round trip ≤ 5 ms. Record CPU, storage, file descriptor limit, build and data digests, browser and proxy configuration. Evaluate direct HTTPS and trusted proxy to loopback HTTP separately. Never sum listener budgets.
- Use tenants A and B, each with 100 test accounts, 10 folders and 1,000 indexed 64 KiB text files evenly distributed with unique search terms. Add the fixed Section 9 corpus. Record generation seed, permission manifest, revisions and SHA-256. Restore the same copy per run. The local model fixture emits its first token at 200 ms, finishes in 2 s and gives fixed correct citations. Test real models separately under D4.
- **Required tiers are 1, 10 and 30 foreground pages. Probe 60 and 100.** One page uses A. For larger tiers test both A alone and an even split. Use one account, independent browser context and one SSE per page. Separately share one session across 3 pages. Run applicable A2.1–A2.4 groups per tier. Run A2.5 and A2.6 separately at their own scales. Preserve connection failures and mark dependent tests blocked. Stop increasing load if resources are at risk and mark untested tiers.
- Run each scenario and tier independently 3 times. For continuous tests record cold start, warm up for 120 s, measure 600 s steady state and observe for 60 s after arrivals stop. Run discrete events once per repetition. Report cold and warm-up samples separately. Preserve and rerun invalid measurements after fixing generator saturation, background pages or inaccurate scheduling. Count arrivals missed due to server slowdown as failures.

### A2 Workloads

| ID | Actions per run | Decision scope |
| --- | --- | --- |
| A2.1 Sign-in and idle | Sign in helper accounts first. From one egress log in foreground accounts at 1 login per second, select tenant, open folder and sustain natural polling and SSE. Disconnect everyone for 10 s after steady state and restore connectivity | Login through usable folder, refresh, stream count, reconnect and renewed authorization. Also run 3 shared pages |
| A2.2 Common load | Maintain A2.1 online. Per second add 10 folder reads, 10 quick searches, 2 `POST /enterprise/switch` requests and 1 API search with a key. Start 2 parallel questions every 10 s and download 1 fixed original every 30 s | Totals across active tenants, distributed evenly in rotation. Separate helper sessions reselect their current tenant with fresh `scope_version`. The key request naturally audits authentication. Count actual writes without direct database injection |
| A2.3 Tenant interference | During dual-tenant A2.2, A uploads a 1 MiB text file and a 1 MiB text PDF every 30 s for indexing and conversion respectively. Limit each background lane to 1 in flight. Swap and repeat | Apply A3 to both tenants. Verify digests and searchability of 20 pairs and queue state. Dual-tenant tiers only |
| A2.4 New capability supplement | After P0-3 repeat A2.3 separately. The busy tenant exports 5,000 fixed audit rows every 60 s with a fresh snapshot. Seed historical data before measurement with fixed time bounds | All 10 exports per run complete within 30 s each. Mark legacy as inapplicable. Do not compare this group against A2.3 for relative limits |
| A2.5 Account cooldown and shared egress | After P0-2 use a controlled clock and alternate 5 wrong passwords for account A between web and CLI. Retry correctly 29 s and 30 s after failure 5. During cooldown sign in account B from the same egress. Separately burst 100 different legitimate accounts from one egress | A receives 401 for the first 5 attempts, `429 account_cooldown` at 29 s with 1 s remaining and success at 30 s. B is unaffected. Report the 100-account burst separately as a probe, counting every legitimate 429 as a failure. Require a pass only if declared before deployment testing |
| A2.6 Revocation and unloading | Pause downloads, answers and sync before the next output or publication, commit revocation and release. Separately at the highest passing tier increase additional A2.2 arrival rates by 25% of original every 60 s until first breach or 2×, then restore | Zero unauthorized output or duplicate jobs. Report overload separately and apply A3 to recovery. Report only the tested range if no limit appeared |

Count at the stated rates from second 0 of steady state, stopping at 600 seconds. Use unique filenames and operation IDs and separate helper sessions per tenant. Run A2.6 revocation at each mandatory tier and one full set of 3 unloading runs per deployment path. Schedule business arrivals independently of previous completions. Use different conversations for concurrent questions, label helper traffic, natural refresh and retries separately. Test MCP, replacement retries and history reopening as Section 9 functional checks.

### A3 Decision rules

| Target | Required per tenant, scenario, tier and run |
| --- | --- |
| Connections and completion | Maintain all target pages and SSE during steady state, heartbeat gaps ≤ 25 s and no unexpected disconnects. Unexpected failures < 0.1% per legitimate operation type, successful completions by deadline ≥ 99.9% of scheduled volume |
| End to end | Measure from scheduled arrival to completion. Sign-in through usable folder ≤ 3 s, refresh, folder, switch, quick and API search ≤ 500 ms, first answer token ≤ 1 s and completion ≤ 5 s, single upload or download ≤ 5 s. Apply the P95 rule below. Hard timeout is 2× the completion target and determines timely completion under A3 |
| Control database | Authentication and permission reads ≤ 50 ms, write transactions ≤ 100 ms under the P95 rule. Time lock or connection request through result or commit, including wait, SQL and commit. Exclude network and password work. Include and break out cross-database or file work while locked. Apply the same limits to a separate platform group for cross-tenant operations |
| Relative performance | Separately run 200 fixed single-page quick searches without added traffic, P95 ≤ control × 1.05. In A2.2–A2.4 quick search, first answer token and answer completion P95 each ≤ matched control × 1.10. Require both absolute and relative limits |
| Recovery | Reconnect and reauthorize all within 30 s of network return. Within 60 s after stopping or reducing load clear accumulated backlog and release additional connection and job slots. After reduction sustain original rates and tier targets for another 600 s. Deny the next unauthorized operation, recheck idle streams within 15 s and stop or isolate affected jobs within 10 s |

1. Divide by scheduled initial attempts. For natural polling count actual ticks due excluding product-defined skips and report reasons and longest gap. Count missed sends, connection failures, timeouts, unexpected denials and wrong results once per attempt. Retries never erase original failures. Judge only predeclared denials, injected fault intervals and overload periods separately. Any unauthorized access, incorrect answer or citation, damage, duplicate commit or unhandled `SQLITE_BUSY` fails immediately.
2. Sort successful samples and take rank `ceil(p × n)`. Use P95 with at least 100 per group. Otherwise enforce absolute limits for every attempt and extend by full intervals of the same load to at least 100 within the run only for relative comparisons. Judge discrete events, transfers and exports individually only. Missing samples or blocked mandatory cases cannot pass. Report counts, P50, P99 and maximum. All three runs must pass absolute limits. Compare medians of the three P95 values and retain all valid failures.
3. Compare against a pre-change control that achieved the same load with matching configuration, tenant, scenario and tier. For new capabilities, an unsustainable legacy tier or a zero denominator, document evidence, mark relative results inapplicable and apply absolute and correctness checks. Missing measurements cannot qualify. With a 100 ms control and 108 ms candidate, isolated quick search fails and mixed quick search passes its relative limit.
4. P0-0 delivers reproducible measurements including failures. Combined P0/P1 acceptance requires all applicable mandatory tiers and functional cases. For each path report only the highest contiguous passing tier. Register extra deployment targets before testing. Keep F1.1 results separate and never lower limits after failure.

## B Account and job transitions

### B1 Passwords and login

Keep Argon2 and 8–1024 UTF-8 bytes without trimming. Store only the current hash and reuse the same login for web and CLI. Users present on site can enter their password at the hidden CLI prompt. Administrators assigning passwords must verify recipients, deliver through a controlled channel and advise prompt self-service change. Exclude passwords from responses, logs and audit.

| Event | Persistent state and atomic outcome | Failure and retry |
| --- | --- | --- |
| Initialize, create or upgrade | Self-set at `init`. Sign in directly after web or operator CLI `add-user` provisioning. Preserve passwords and enabled states on upgrade | Reject duplicates by normalized login. Creation cannot overwrite a password |
| Self-service change | Verify old password and confirm a different new value. Revoke all prior logins and retain independent grants under B2 | A wrong password or mismatched confirmation changes no credentials. On unknown outcome try login with the new value first |
| System administrator resets another user | Verify the actor’s password in this request and match target version. Confirm a new value different from the current one. Apply B2 revocation and preserve freezes and roles. Enabled users can sign in immediately | No self-reset. On stale version or lost response inspect target version and audit before any retry. For suspected compromise reset while frozen, then verify identity before unfreezing |
| Login | Require an enabled account and a match against the current hash. Web and CLI use the same grants. Expire at `now >= expires_at` in server UTC seconds | Unknown, frozen and wrong-password cases all return `401 sign_in_required` |
| Sole system administrator loses access | Operator verifies identity and approval offline, stops service and runs `./app.sh recover-admin --login <login> --ticket <id>` under C1 lock. Only the identified person enters and confirms a new password without echo. Target must be the sole enabled existing system administrator. Revoke independent grants as on reset and require fresh login with the new password | Record OS identity, target, ticket and result. No new admins, automatic unfreezing or tenant role changes. Preserve state on failure |

Verify and hash outside locks. In the write transaction recheck actor and target identity, role, version and enabled state. Commit credentials, sessions, jobs, keys and success audit together. Change, reset, freeze, unfreeze and offline recovery increment `session_version` and clear prior sessions. Only one competing change or reset on the same version succeeds. A prior login is invalidated by reset. A later old-password login cannot create a session after version change. Protect the last enabled administrator under concurrency.

### B2 Permissions and jobs

| Trigger | Sessions and API/MCP keys | Online sync and Agent jobs |
| --- | --- | --- |
| Routine self-change or sign out other sessions | Change revokes all logins. Sign out others revokes only the caller’s other logins. Keep independent keys | Keep current job state. Stop revoked session interactions under Section 10 |
| Reset, suspected compromise or freeze | Treat compromise as freeze. Revoke logins and keys globally. Retain web governance checks. Operator CLI can pause affected tenants. Unfreeze never restores old logins or keys | Mark previously active jobs `security`, disable and bump job version. No automatic resume on unfreeze or change |
| Departure or demotion to member | Departure clears affected tenant selections, revokes that membership’s keys and direct grants. Recheck demotions against current role. Other tenants stay intact | Mark departure `ended`, permanently ineligible. Disable active jobs on demotion and mark `role` |
| Lost folder access or paused tenant | Deny only lost scope. Intersect original key grants with current visibility. Clear affected tenant selections on pause | Block execution and publication without required rights. Mark active jobs `acl` or `tenant` respectively, disable and bump version |
| Archive restore | Revoke old credentials and reconcile under C2 | Mark previously active jobs `restore` and keep stopped |

Keep `enterprise_online_jobs.state=active/disabled` and persist a set of disable reasons and whether the job was active before suspension. Treat unexplained legacy disables as manual. Manual disables, ended identities and deleted jobs cannot use resume. Additional reasons must preserve earlier restrictions. Advance job `scope_version` on every authorization change and preserve Agent `auto_sync` selection.

Only the original creator in a normal session may explicitly resume. Match original `tenant_id/member_id/user_id`, job version, current role, tenant state, source read access, destination write access, LAN policy and valid credentials. Recheck all reasons in one transaction. Enable and audit only after all clear. Reinvitations require new jobs. Cover resaves in `online.rs::commit_source` and `artifact.rs::save_job` and schedulers to prevent bypass. Apply Section 10 before commit, transmission and output.

### B3 Consecutive failures per account

1. After Host, Origin and request validation, key counters only by login normalized with `trim().to_lowercase()`. Share a counter across web and CLI login and actor reauthentication during change or reset. For administrator resets count only the actor. Check account cooldown before trying one of the existing 2 password slots.
2. Count 1 failure for each credential rejection after actual verification. Failure 5 still returns the original B1 or D1 error. Pause new checks for 30 s from that instant on a monotonic clock. During cooldown return 429 without taking a slot or extending the deadline. Clear the count at expiry and admit new checks. Another 5 consecutive failures trigger the same 30 s pause.
3. Hash outside locks. Apply admitted checks for one account in result commit order. Successful login or actor reauthentication clears the count. A subsequent committed failure starts counting again. In-flight failures finishing during cooldown never extend it. Exclude version conflicts, authorization denials, compute saturation and invalid input. Audit write failures cannot erase verified failures.
4. Use process memory only and clear on restart. Track at most 10,000 accounts. Reclaim records below 5 failures after 900 s of inactivity since the last failure. Protect in-flight and cooling entries. At capacity return `429 busy` for new entries. Test A2.5, success reset, repeated cooldowns, idle expiry, capacity, restart and both commit orders of concurrent success and failure with a controlled clock.

## C Backup restore and rollback

### C1 Maintenance and archive boundary

- Operators stop the service first. Resolve a protected sibling maintenance directory from the canonical data parent and instance name outside both the replaced directory and archive. Hold a shared maintenance lock for service lifetime and ordinary CLI writes, exclusive for backup, restore, migration and offline repair. Retain launcher and single-instance locks. Acquire maintenance lock and check durable state before instance validation, `Control::open`, schema updates, component import or schedulers. Test all writers including direct CLI. Operators must disable legacy automatic starts and write paths that cannot recognize maintenance state.
- Create `ready` at initialization or verified legacy adoption. Persist canonical path, instance ID, operation ID, phase, source digest and staging location by atomic replacement with file and parent sync. Missing or damaged markers, mismatched paths and unknown phases block ordinary startup and writes. An absent restore target may create maintenance state first. Allow status, read-only verification and applicable recovery commands.
- Under lock, `backup` checks all eight file intent types, tenant databases and file consistency read-only. Reject pending work, run matching recovery logic in isolation and recheck. Manifest format `1` includes the items in plan Section 3 plus control and tenant schema versions and component manifest digest. Write an exclusive external temporary file, verify and publish atomically without overwriting. Keep a trusted archive SHA-256 and post-backup permission changes independently.
- `verify-backup` and `restore` require `--sha256 <hash>` from an independent trusted record and reject missing or mismatched archive digests. Packaged installs match `enterprise_version`, `platform`, `cli_sha256` and `docling_manifest_sha256` from `bundle-info.json`. Source installs compare revision, working tree content digest, CLI and component digests. Keep modes separate. Verify supported schemas against the manifest. Do not substitute CLI package version for enterprise version or upgrade during restore.
- Check types, canonical relative paths, uniqueness, bytes and SHA-256. Reject escapes, duplicates, missing or extra entries, devices, links and linked parents. Materialize necessary component links as verified regular files inside the package and test real parsing. Require expanded size plus 1 GiB free before restore and stage on the same filesystem. Manual fallback follows identical write exclusion, verification and isolation. Legacy tar without manifest is for isolated inspection only.

### C2 Recovery states and actors

Run these commands locally as the deployment operator through `./app.sh`. Hold exclusive lock per step and persist phase between commands. Outside `ready` block business listeners, outbound traffic, `online::schedule`, `artifact::schedule` and automatic restarts.

| Transition | Command and success condition | Interruption and rollback |
| --- | --- | --- |
| `ready → backing_up → ready` | `backup --output <archive.tar>` completes C1 without changing the original database | Reverify published archives. Preserve partial files and retry under another name. Return to `ready` only after verifying original integrity |
| Absent or empty target → `staging → isolated` | `restore --archive <archive.tar> --sha256 <hash>` records isolation before sibling extraction at the original absolute path. Verify database integrity, relationships, intents, files and components. Recheck empty target, rename atomically and record completion | Interrupt between write, rename and recording. `maintenance-resume --operation <id>` checks digests, phase and target without replaying a completed switch. Remain isolated and refuse overwrite on uncertainty |
| `isolated → reviewed` | `restore-review --operation <id> --decisions <file>` applies accountable owners’ decisions below. Bind review to instance, operation, decisions and state digest | Block omissions and unisolated uncertain rights. Repeating decisions never reissues credentials or duplicates jobs. Changed data or decisions return to `isolated` |
| `reviewed → ready` | `restore-release --operation <id> --review-sha256 <hash>` rechecks record, digest, governance and quarantined items. Allow manual `start` only after durable release | Restart before release remains isolated. Restore confirmed access only. Resume jobs individually under B2 |

Commands print the operation ID and successful review also prints its digest. P0-4 provides read-only phase and operation ID via `./app.sh diagnose`. Outside `ready`, read only the maintenance record and exit nonzero without opening business databases. P1-3 adds runtime checks. `maintenance-resume` also handles interrupted backups. Verify operation ID, archive and path on retry. Digest changes, low space and lock conflicts exit nonzero. Never delete markers to force release.

| Review scope | Required decision |
| --- | --- |
| Sessions, keys and passwords | Clear logins, advance versions, permanently revoke old keys. Preserve freezes. Retain normal passwords only with independent proof of no later change, reset or freeze and still valid authorization. Otherwise block login and verify identity before replacement. Require one verified usable administrator. Apply B1 offline verification inside isolated review if necessary |
| Membership, roles, folders and invites | System administrator and tenant owners reconcile stable IDs, replay later revocations and cancel unverified invitations. Reconfirm individually when records are incomplete. Deny unknowns and pause the tenant if separation is unsafe. Test default and inherited grants too |
| Model and connector credentials, CA, certificates and jobs | Verify archived bytes and CA fingerprint before separately checking current validity. Quarantine or replace unknown or rotated secrets. Block opening if TLS remains unverified. Keep jobs stopped and apply B2 after outbound policy review |

Use a UTF-8 JSON array of `{type,id,decision,evidence,owner,at}` with stable IDs and UTC seconds. Decisions use `retain/revoke/replace/isolate`. Exclude secrets. Keep protected local records and deployment audits for review and release. After opening, verify old logins, revoked rights, fresh login, originals and history under P0-4. List post-backup data separately for loss assessment and re-entry.

### C3 Migration and rollback drill

Complete C1 and C2 first on a legacy copy using its original schema and protected external review records for disable reasons. Recovery must work without planned columns. Use existing audit fields for operator actions on legacy restore and add D2 stages after migration. Then migrate control `user_version` from 1 to 2 in a separate transaction including missing legacy columns, B and D state and indexes. Create new databases at 2. Stay closed until migration succeeds. Verify interrupted rollback, repeat runs, schema parity and legacy refusal of version 2. For rollback stop writes, preserve the failed state separately, return to matching package and pre-upgrade archive and repeat C2 at the original path. Preserve and reconcile any newer writes before switching back.

## D Interfaces and acceptance decisions

### D1 Routes and errors

Paths omit `/enterprise`. Keep Host, Origin, Cookie, JSON `body::<T>` and `no-store` behavior from `enterprise.rs`. Reject unknown fields in new JSON requests. Return 200 for success and `null` for empty results. Preserve `{request_id,error:{code,message}}` and branch on code. Web and CLI must preserve compatibility with the existing normal login response.

| Route | Identity and input | Success or specific error |
| --- | --- | --- |
| `POST /login` | No session required, `{login,password}` | Return existing session view and set Cookie. Apply B1 and B3 on failure |
| `GET /session`, `POST /logout` | Own session | Keep existing view. Sign-out clears server session and Cookie |
| `POST /password/change` | Own session, `{old_password,new_password,confirm_password}` | Clear Cookie on success. Wrong current password `403 reauthentication_failed`, invalid format, confirmation or reuse `400 invalid_request` |
| `POST /platform/users`, `POST /platform/user/reset-password` | System administrator. Create keeps `{login,password}`, reset takes `{user_id,expected_version,admin_password,new_password,confirm_password}`. Add target `session_version` to admin `GET /platform/users` | Create returns `{id}` and reset `null`. Reauthentication and input errors as above, self-reset `403 forbidden`, stale version `409 conflict` |
| `GET /sessions`, `POST /sessions/revoke-others` | Own normal session, send `{}` for the latter | List `{items:[{current,expires_at}]}`, one entry per login without tokens or digests. Revoking others returns `{revoked_count}`, repeated calls count 0 |
| `POST /jobs/resume` | Normal session, tenant headers and B2, `{job_id,scope_version}` | Return new `{scope_version}`. Stale job version `409 conflict`, lost rights `403 forbidden`, ended or invisible `404 not_found` |
| `GET /audit`, `GET /platform/audit` | First requires normal owner/admin, `X-Sag-Tenant` and `X-Sag-Scope` for current tenant only. Second requires normal system administrator, optional `tenant_id`, default redacted platform and all tenant events | D2 and D3. Reject other tenant selectors on tenant route. Keys, MCP and jobs cannot query |
| `GET /health` | Liveness only, after Host validation and before Cookie checks | Return only `{"status":"ok"}` without database access. Business port stays closed during maintenance |

- Invalid or revoked session `401 sign_in_required`, ordinary denial `403 forbidden`, stale tenant selection `409 scope_changed`. Check identity and scope before target and cursor. Once output starts, stop protected output immediately and signal incomplete delivery through the protocol. HTTP status cannot change.
- B3 account cooldown returns `429 account_cooldown` with `Retry-After` rounded up to the remaining seconds, minimum 1. Password slot or counter capacity returns `429 busy` with `Retry-After` of 1 second. Display the wait and never automatically replay credentials or writes.
- P1-1 adds `SAG_ENTERPRISE_SESSION_TTL_SECONDS`, integer 900–43200, default 43200. Reject invalid configuration at startup. Match new Cookie and server lifetimes and never extend existing sessions. Keep HttpOnly, SameSite=Strict and HTTPS Secure.

### D2 Audit writes and failures

Keep current `audit_logs` fields. Add `stage` and `source`, defaulting legacy rows to `legacy` and empty source. Use `member/user/deployment/api_key/unknown` for `actor_type` and `actor_id=unknown` for unidentified logins. Store only the TCP peer network at IPv4 /24 or IPv6 /64, visible only on the platform. Ignore forwarding headers. Retain existing action names. New actions are `login`, `password_changed`, `password_reset`, `sessions_revoked`, `job_resumed`, `audit_export`, `restore_reviewed` and `restore_released`. Correlate stages by `request_id`. Exclude raw login input, passwords, keys, Cookies, question text, paths and filenames.

| Point | Durable event | Audit write failure |
| --- | --- | --- |
| Login, change, reset or grant change | `authentication`, `authorization` or business `completed` with `ok` in the same transaction as the control change. Legacy key authentication proves no business completion | Roll back, issue no Cookie or success and return `503 audit_unavailable`. Preserve cross-database file intents and isolate pending work |
| Credential failures, denials and throttles | After business rollback persist `failed` or `denied` in an independent short transaction. All login events including throttles belong to platform. Wrong passwords use `failed` and policy refusals `denied` | Preserve original denial and throttling state, count losses independently and alert. Cap pending events at 128 and wait at most 1 s. Record gaps and withhold completeness acceptance |
| Export | Write `started/ok` after snapshot selection before output. Write `completed/ok` after final batch recheck. Record refusal or interruption separately as `aborted/denied` or `aborted/failed` | Return 503 on start failure. Withhold completion marker on final failure. Reconcile unfinished requests on restart, record interruption and alert |

### D3 Snapshots and CSV

1. Initial JSON accepts `action`, `result`, `actor_type`, `actor_id`, `from`, `to` and `limit`. Actor ID requires actor type. UTC seconds inclusive start, exclusive end, missing bounds open. Reject `from >= to`. Default `limit` 50, range 1–100. Return `{items,next_cursor,snapshot_max_id,snapshot_id}` with zero terminal cursor. Use field order `id,tenant_id,actor_type,actor_id,request_id,action,resource_id,result,created_at,stage,source` and omit `source` for tenants. Fix the maximum ID visible to the route on first page (0 if empty) and read only `id <= snapshot_max_id` descending.
2. Bind each unpredictable `snapshot_id` server-side to session, route, tenant and member, permission version, normalized filters, ceiling, retention generation and 10 min lifetime from issue. Continue with the same conditions, both snapshot fields and previous `next_cursor` as `after_id`, reading only `id < after_id`. Invalid or altered input returns `400 invalid_request`. Check changed permissions first under D1. Cap active snapshots at 1,024 and reject excess creation with `429 busy`.
3. Append only with no ID reuse. At 00:00 UTC daily prune records older than 90 days in batches of 1,000. Increment global retention generation in each delete transaction. Read generation and data together in a short transaction per page or batch. On expiry, generation change or lost snapshot after restart return `409 snapshot_expired` and restart at page one. Later inserts stay outside existing snapshots.
4. `format=csv` takes original filters and snapshot fields without pagination. Export all matches from the ceiling in UTF-8 with headers in JSON field order. Escape commas, quotes and newlines. Prefix text with an apostrophe for `= + - @` after leading whitespace or initial tab or carriage return. Cap at 100,000 rows, 64 MiB and 120 s, 500 rows per batch. Return `413 export_too_large` for preflight overflow. Reauthorize and check generation and deadlines before fetching and emitting each batch. Hold no database lock during network I/O.
5. Stage output client-side. Only after generating all data and persisting completion audit may the server append a separate `#complete,<rows>,<sha256>` final line covering all preceding raw bytes including header. Verify normal transport completion, count and digest before removing that line and delivering the file. Discard on interruption, revocation, timeout, overflow or missing marker. Completion audit proves server generation only. Verify client delivery separately. Compare JSON and CSV IDs for 100,000 rows across 20 tenants. Separately demote, prune, disconnect and inject audit failures after row 50,000, checking termination and no further disclosure.

### D4 Per-question acceptance

Lock case types before execution. Never reclassify based on observed output. For each enterprise release candidate use a real browser and model against the same candidate deployment for all three classes and every affected case. Authorization denial must precede model invocation.

| Class | Pass condition | Required evidence |
| --- | --- | --- |
| Answerable with evidence | Match facts, numbers, deduplication and hidden row rules. Open originals and verify revision, SHA-256, page or row and supporting passage | Conversation ID and the same answer and citations reopened from history after refresh. Separate the 12 and 26 cases in the plan. Fail 17 |
| Authorized but insufficient evidence | State what is missing without speculation or invented citations. Support every partial factual claim with originals | Persist and reopen the same abstention. Allow zero citations for pure insufficiency and record search scope |
| Unauthorized | Deny or hide direct access under the relevant interface. Ordinary search must not disclose restricted existence. No restricted input to the model, citations or new conversation for the denied action | Request ID, denial result and before/after history. For conversations predating revocation check history, notes, reopening and subsequent context |

Mark each case passed, failed or unrun. Missing required evidence precludes a pass. Denial tests never require opening a forbidden original.
