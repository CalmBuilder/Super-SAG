# P2-8 Effective access and save checks · Revision 1

Frozen on 2026-12-22 against sections 5 and 12 of the [plan](enterprise-evolution-plan.md) and [P2-7](enterprise-p2-7-baseline.md). Personal reference `6366f55f824da2800b996e45b1e98ea7fa764c06`. Access work resumes after the edition comparison. The Excel total including hidden rows still lacks complete citations. P2-7 step 4 answers, the formal concurrency criteria and the release hold remain open.

## Reference boundaries

WeKnora `91da837714736d80502eaf963d036bc5e89939a4` shows role editing and last-owner protection in `internal/application/service/tenant_member.go` (UpdateRole) and `frontend/src/views/settings/TenantMembers.vue`. Keep the local single owner and transfer flow. Reuse the department access version without new roles or tables. Refer to permission explanations in `frontend/src/views/organization/OrganizationSettingsModal.vue` and CheckTenantKBPermission in `internal/application/service/kbshare.go`. Tree::for_member remains authoritative within a department. Department administrators do not automatically gain folder access.

## Implementation and verification order

1. **Member roles.** Keep the array returned by `GET /enterprise/members`. Read member identity, role, state and department `acl_version` in one transaction. Only the owner may promote or demote. Save the version on the displayed row. Transfers and removals still use the confirmed checklist version. Invitations and acceptance stay unchanged. Revalidate actor, department, target and version in the write transaction. Reject missing or invalid versions with 400 and outdated versions with 409. On rejection keep the role, version, jobs and successful audit records unchanged. Refresh and ask the user to review a conflict without retrying. Use two independent owner sessions to verify that an old page cannot promote a member after promotion and demotion, then verify a fresh edit. Retain transfer and authorization tests.
2. **Ordinary folder grants.** Require the folder snapshot version in the same write transaction for ordinary grants and update callers. After one of two folder managers revokes access, the other manager's stale form must fail to restore it.
3. **Access explanations.** Use existing screens and authorization logic to explain effective actions, the nearest independent folder, inheritance, department-wide and direct grants for the current user and within the manager's scope. Keep other people, paths and names private. Test three departments, a dual-role employee and a member without access.
4. **Joint review.** Use a real browser for roles, folders, revocation, reopening and both interface languages. Record personal parity, real answers and release acceptance separately. Permission tests cannot establish answer quality or concurrency acceptance.

Leave Q&A, search, indexing, shared component installation and concurrency scheduling unchanged. Defer groups, bulk previews, download policy and cross-department sharing.
