# P2-10 Read-only folder sharing within a company · Revision 1

2026-12-23. See the [plan](enterprise-evolution-plan.md) and [acceptance record](../acceptance/2026-12-23-enterprise-p2-10-review.md). The record tracks implementation separately from this design.

## 1. Preview before publication

Follow WeKnora’s organization membership and role caps. Select one organization, source department and folder. Eligible departments joining later can also receive read access. Do not use organization sharing for project-only material.

- Use a current department web session for `GET /enterprise/folder/share-preview?folder_id=…&organization_id=…`. Require exactly one UUID per parameter. Malformed or extra fields return 400. Out-of-scope folders and unrelated organizations return 404. The source department must have at least `editor` in the organization or the request returns 403. Only a manager of the selected folder may preview it.
- Return `folder_id`, `folder_ids`, `organization_id`, `organization_version`, `acl_version`, `permission` and `can_confirm`. Return the selected folder and continuously inheriting descendants in ID order. Stop at each independently authorized subtree even when the actor manages it too. Cap permission at `viewer`. Omit files, paths, notes, individuals and credentials.
- Confirmation requires both department `owner` or `admin` and folder management. Only confirmers see `recipients`, containing only `tenant_id` and `name` of currently active recipient departments sorted by name and ID. Other folder managers see only the local scope. Preview changes no grants, shares or access versions. A preview confers no authority.

## 2. Publish, withdraw and restore

Use a separate control schema migration with stopped backup, explicit migration, rejection by older software and matching rollback. Start with zero shares. Keep write endpoints closed until migration and restore pass.

A folder manager applies. An eligible confirmer reviews recipients and scope and may confirm their own application. Recheck both actors, folder and organization versions, source membership, scope and audience in the transaction. Identical retries apply once. Reused operation IDs with different parameters or stale versions return 409. Pending applications give no access. Enforce one active share per organization, source department and folder. Record actors, source membership ID, share ID, version, state and model consent. Preserve withdrawal history. Republish under a new ID. Commit state, authorization versions and audit together.

New inheriting children follow their parent. Independent grants immediately exclude a subtree. Reverting to inheritance or moving existing content into scope requires confirmation. Source folder managers or department administrators can withdraw. Organization-side withdrawal or reduction requires department management and organization `admin`. Withdrawal never grants text access. Revoke within the source departure or removal transaction. Losing source eligibility invalidates old grants. Recipient departure ends access. Rejoin under a new relationship without reviving prior references. On restore reconcile independent revocation records and keep sharing disabled if proof is missing.

## 3. Read, model and history

Verify active recipient membership, both departments, organization memberships, current share and scope. Intersect each grant with the recipient role and permitted employee actions. Combine valid paths. Bind both departments and memberships, organization and share IDs and versions, both access versions, folder, file, revision and digests. Never merge identities by filename or file ID alone. Ignore personal grants in other departments. Resolve legacy history only within its original department.

Allow text preview, search and authorized questions only. Exclude originals, managed original images, edits, administration, re-sharing, machine and Agent access. Always exclude source notes. Keep data and indexes at source. Reuse personal edition parsing, indexing, retrieval and answers. Limit adaptation to scope, identity mapping, redaction and revalidation. No separate scoring, prompting, citation or answer correction.

Default to no external transmission. Each source must allow the effective endpoint, model and proxy for scoring, answering and fallbacks. Intersect permissions for mixed sources. Recheck before every send, further output, history reopen and citation. When uncertain, preserve permitted local reading and withhold restricted data. Reject note saving for shared, mixed or unknown provenance. Check all material actually used including uncited evidence and history on the server. Prevent file and index writes. Keep local note rules unchanged.

## 4. Web and joint acceptance

Use existing enterprise management and folder access pages. Show audience including future members, scope, read-only limits and model permission before confirmation. Verify three departments, multiple appointments, roles, independent folders, retries, withdrawal, departure and rejoin, restore, colliding IDs, in-flight revocation, controlled model traffic, history and notes. Record real browser and model checks separately. Step 1 does not establish later steps or release readiness.
