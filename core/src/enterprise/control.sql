CREATE TABLE IF NOT EXISTS users (
    id TEXT PRIMARY KEY,
    login TEXT NOT NULL,
    login_key TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
    session_version INTEGER NOT NULL DEFAULT 1,
    is_system_admin INTEGER NOT NULL DEFAULT 0 CHECK(is_system_admin IN (0,1))
);
CREATE TABLE IF NOT EXISTS tenants (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('provisioning','active','paused')),
    acl_version INTEGER NOT NULL DEFAULT 1,
    restrict_original_downloads INTEGER NOT NULL DEFAULT 0 CHECK(restrict_original_downloads IN (0,1))
);
CREATE TABLE IF NOT EXISTS tenant_members (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    role TEXT NOT NULL CHECK(role IN ('owner','admin','member')),
    state TEXT NOT NULL CHECK(state IN ('invited','active','ended')),
    joined_at INTEGER,
    left_at INTEGER,
    UNIQUE (tenant_id, id),
    UNIQUE (tenant_id, id, user_id)
);
CREATE UNIQUE INDEX IF NOT EXISTS current_membership ON tenant_members(tenant_id,user_id)
    WHERE state IN ('invited','active');
CREATE UNIQUE INDEX IF NOT EXISTS current_owner ON tenant_members(tenant_id)
    WHERE state='active' AND role='owner';
CREATE TABLE IF NOT EXISTS member_preferences (
    tenant_id TEXT NOT NULL,
    member_id TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY(tenant_id,member_id),
    FOREIGN KEY(tenant_id,member_id) REFERENCES tenant_members(tenant_id,id)
);
CREATE TABLE IF NOT EXISTS bootstrap (
    id INTEGER PRIMARY KEY CHECK(id=1),
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    owner_user_id TEXT NOT NULL REFERENCES users(id)
);
CREATE TABLE IF NOT EXISTS sessions (
    digest TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id),
    user_version INTEGER NOT NULL,
    tenant_id TEXT,
    member_id TEXT,
    scope_version INTEGER NOT NULL DEFAULT 1,
    expires_at INTEGER NOT NULL,
    CHECK ((tenant_id IS NULL) = (member_id IS NULL)),
    FOREIGN KEY (tenant_id, member_id, user_id) REFERENCES tenant_members(tenant_id,id,user_id)
);
CREATE INDEX IF NOT EXISTS session_member ON sessions(member_id);
CREATE TABLE IF NOT EXISTS folders (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    parent_id TEXT,
    name TEXT NOT NULL,
    storage_name TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending','active','deleted')),
    created_by TEXT NOT NULL REFERENCES users(id),
    permission_mode TEXT NOT NULL CHECK(permission_mode IN ('inherit','custom')),
    UNIQUE(tenant_id,id),
    CHECK(parent_id IS NOT NULL OR permission_mode='custom'),
    FOREIGN KEY(tenant_id,parent_id) REFERENCES folders(tenant_id,id)
);
CREATE UNIQUE INDEX IF NOT EXISTS active_folder_name ON folders(tenant_id, COALESCE(parent_id,''), storage_name)
    WHERE state<>'deleted';
CREATE TABLE IF NOT EXISTS folder_creations (
    tenant_id TEXT NOT NULL,
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    folder_id TEXT NOT NULL,
    signature TEXT NOT NULL,
    PRIMARY KEY(tenant_id,member_id,operation_id),
    FOREIGN KEY(tenant_id,member_id) REFERENCES tenant_members(tenant_id,id),
    FOREIGN KEY(tenant_id,folder_id) REFERENCES folders(tenant_id,id)
);
CREATE TABLE IF NOT EXISTS folder_permissions (
    tenant_id TEXT NOT NULL,
    folder_id TEXT NOT NULL,
    principal TEXT NOT NULL CHECK(principal IN ('user','tenant_all')),
    member_id TEXT,
    level INTEGER NOT NULL CHECK(level BETWEEN 1 AND 3),
    CHECK ((principal='user') = (member_id IS NOT NULL)),
    CHECK (principal='user' OR level<3),
    FOREIGN KEY (tenant_id,folder_id) REFERENCES folders(tenant_id,id),
    FOREIGN KEY (tenant_id,member_id) REFERENCES tenant_members(tenant_id,id)
);
CREATE UNIQUE INDEX IF NOT EXISTS unique_folder_grant ON folder_permissions(folder_id,principal,COALESCE(member_id,''));
CREATE TABLE IF NOT EXISTS enterprise_network_policy (
    id INTEGER PRIMARY KEY CHECK(id=1),
    allow_lan_api INTEGER NOT NULL DEFAULT 0 CHECK(allow_lan_api IN (0,1))
);
INSERT OR IGNORE INTO enterprise_network_policy(id,allow_lan_api) VALUES(1,0);
CREATE TABLE IF NOT EXISTS enterprise_online_jobs (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    member_id TEXT NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    folder_id TEXT NOT NULL,
    requires_lan INTEGER NOT NULL DEFAULT 0 CHECK(requires_lan IN (0,1)),
    scope_version INTEGER NOT NULL DEFAULT 1,
    state TEXT NOT NULL CHECK(state IN ('active','disabled')),
    FOREIGN KEY(tenant_id,member_id,user_id) REFERENCES tenant_members(tenant_id,id,user_id),
    FOREIGN KEY(tenant_id,folder_id) REFERENCES folders(tenant_id,id)
);
CREATE TABLE IF NOT EXISTS enterprise_artifact_jobs (
    job_id TEXT PRIMARY KEY REFERENCES enterprise_online_jobs(id) ON DELETE CASCADE,
    tenant_id TEXT NOT NULL,
    member_id TEXT NOT NULL,
    agent TEXT NOT NULL,
    source_folder_id TEXT NOT NULL,
    formats TEXT NOT NULL,
    auto_sync INTEGER NOT NULL DEFAULT 0 CHECK(auto_sync IN (0,1)),
    report TEXT NOT NULL DEFAULT '{"changed":0,"failed":0,"errors":[]}',
    UNIQUE(tenant_id,member_id,agent),
    FOREIGN KEY(tenant_id,source_folder_id) REFERENCES folders(tenant_id,id),
    FOREIGN KEY(tenant_id,member_id) REFERENCES tenant_members(tenant_id,id)
);
CREATE TABLE IF NOT EXISTS enterprise_api_keys (
    id TEXT PRIMARY KEY,
    tenant_id TEXT NOT NULL,
    member_id TEXT NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    name TEXT NOT NULL,
    digest TEXT NOT NULL UNIQUE,
    prefix TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER,
    last_used_at INTEGER,
    revoked_at INTEGER,
    scope_version INTEGER NOT NULL DEFAULT 1,
    FOREIGN KEY(tenant_id,member_id,user_id) REFERENCES tenant_members(tenant_id,id,user_id)
);
CREATE TABLE IF NOT EXISTS enterprise_api_key_folders (
    key_id TEXT NOT NULL REFERENCES enterprise_api_keys(id),
    tenant_id TEXT NOT NULL,
    folder_id TEXT NOT NULL,
    PRIMARY KEY(key_id,folder_id),
    FOREIGN KEY(tenant_id,folder_id) REFERENCES folders(tenant_id,id)
);
CREATE TABLE IF NOT EXISTS enterprise_job_suspensions (
    job_id TEXT PRIMARY KEY REFERENCES enterprise_online_jobs(id) ON DELETE CASCADE,
    was_active INTEGER NOT NULL CHECK(was_active IN (0,1)),
    previous_auto_sync INTEGER CHECK(previous_auto_sync IN (0,1))
);
CREATE TABLE IF NOT EXISTS enterprise_job_stop_reasons (
    job_id TEXT NOT NULL REFERENCES enterprise_job_suspensions(job_id) ON DELETE CASCADE,
    reason TEXT NOT NULL CHECK(reason IN ('manual','security','ended','role','acl','tenant','restore')),
    PRIMARY KEY(job_id,reason)
);
CREATE INDEX IF NOT EXISTS jobs_by_member ON enterprise_online_jobs(tenant_id,member_id,state);
CREATE INDEX IF NOT EXISTS sessions_by_user ON sessions(user_id,expires_at);
CREATE INDEX IF NOT EXISTS keys_by_user ON enterprise_api_keys(user_id,revoked_at);
CREATE TABLE IF NOT EXISTS tenant_concurrency (
    tenant_id TEXT PRIMARY KEY NOT NULL REFERENCES tenants(id),
    request_limit INTEGER NOT NULL DEFAULT 0 CHECK(request_limit BETWEEN 0 AND 65535),
    version INTEGER NOT NULL DEFAULT 0 CHECK(version>=0),
    history TEXT
);
CREATE TABLE IF NOT EXISTS audit_retention (
    id INTEGER PRIMARY KEY CHECK(id=1),
    generation INTEGER NOT NULL CHECK(generation>=0)
);
INSERT OR IGNORE INTO audit_retention(id,generation) VALUES(1,0);
CREATE TABLE IF NOT EXISTS audit_logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tenant_id TEXT REFERENCES tenants(id),
    actor_type TEXT NOT NULL,
    actor_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    action TEXT NOT NULL,
    resource_id TEXT NOT NULL,
    result TEXT NOT NULL DEFAULT 'ok',
    created_at INTEGER NOT NULL,
    stage TEXT NOT NULL DEFAULT 'completed' CHECK(stage IN ('legacy','authentication','authorization','started','completed','aborted')),
    source TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS audit_tenant_page ON audit_logs(tenant_id);
CREATE INDEX IF NOT EXISTS audit_cleanup ON audit_logs(created_at);
CREATE INDEX IF NOT EXISTS audit_actor_page ON audit_logs(actor_type,actor_id);
CREATE INDEX IF NOT EXISTS audit_action_page ON audit_logs(action);
CREATE TABLE IF NOT EXISTS enterprise_file_intents (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    file_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    request_id TEXT NOT NULL,
    PRIMARY KEY(tenant_id,member_id,operation_id)
);
CREATE TABLE IF NOT EXISTS enterprise_conversion_intents (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    file_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    source_sha256 TEXT NOT NULL,
    output TEXT NOT NULL,
    output_sha256 TEXT NOT NULL,
    new_sha256 TEXT NOT NULL,
    request_id TEXT NOT NULL,
    PRIMARY KEY(tenant_id,member_id,operation_id)
);
CREATE TABLE IF NOT EXISTS enterprise_folder_intents (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    folder_id TEXT NOT NULL,
    directory TEXT NOT NULL,
    old_sha256 TEXT,
    new_sha256 TEXT NOT NULL,
    request_id TEXT NOT NULL,
    PRIMARY KEY(tenant_id,member_id,operation_id)
);
CREATE TABLE IF NOT EXISTS enterprise_action_intents (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    file_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    path TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    action TEXT NOT NULL,
    audit_action TEXT NOT NULL,
    request_id TEXT NOT NULL,
    PRIMARY KEY(tenant_id,member_id,operation_id)
);
CREATE TABLE IF NOT EXISTS enterprise_maintenance_intents (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    action TEXT NOT NULL,
    request_id TEXT NOT NULL,
    PRIMARY KEY(tenant_id,member_id,operation_id)
);
CREATE TABLE IF NOT EXISTS enterprise_folder_delete_intents (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    folder_id TEXT NOT NULL,
    path TEXT NOT NULL,
    identity TEXT NOT NULL,
    PRIMARY KEY(tenant_id,member_id,operation_id)
);
CREATE TABLE IF NOT EXISTS enterprise_folder_rename_intents (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    folder_id TEXT NOT NULL,
    old_path TEXT NOT NULL,
    name TEXT NOT NULL,
    identity TEXT NOT NULL,
    request_id TEXT NOT NULL,
    PRIMARY KEY(tenant_id,member_id,operation_id)
);
CREATE TABLE IF NOT EXISTS enterprise_folder_action_intents (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    folder_id TEXT NOT NULL,
    path TEXT NOT NULL,
    identity TEXT NOT NULL,
    action TEXT NOT NULL,
    audit_action TEXT NOT NULL,
    request_id TEXT NOT NULL,
    rules_used INTEGER NOT NULL CHECK(rules_used IN (0,1)),
    old_rules_sha256 TEXT,
    new_rules_sha256 TEXT,
    PRIMARY KEY(tenant_id,member_id,operation_id)
);
CREATE TABLE IF NOT EXISTS enterprise_cli_registration_intents (
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    member_id TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    path TEXT NOT NULL,
    identity TEXT NOT NULL,
    root TEXT NOT NULL,
    rules_used INTEGER NOT NULL CHECK(rules_used IN (0,1)),
    old_rules_sha256 TEXT,
    new_rules_sha256 TEXT,
    PRIMARY KEY(tenant_id,member_id,operation_id)
);

CREATE TABLE IF NOT EXISTS organizations (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 255),
    owner_tenant_id TEXT NOT NULL REFERENCES tenants(id),
    owner_id TEXT NOT NULL REFERENCES users(id),
    require_approval INTEGER NOT NULL DEFAULT 0 CHECK(require_approval IN (0,1)),
    invite_code_digest TEXT UNIQUE,
    invite_code_expires_at INTEGER,
    version INTEGER NOT NULL DEFAULT 1 CHECK(version >= 1),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK ((invite_code_digest IS NULL) = (invite_code_expires_at IS NULL))
);
CREATE TABLE IF NOT EXISTS organization_tenant_members (
    id TEXT PRIMARY KEY NOT NULL,
    organization_id TEXT NOT NULL REFERENCES organizations(id),
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    role TEXT NOT NULL CHECK(role IN ('viewer','editor','admin')),
    representative_user_id TEXT NOT NULL REFERENCES users(id),
    joined_at INTEGER NOT NULL,
    UNIQUE(organization_id,tenant_id)
);
CREATE INDEX IF NOT EXISTS organization_members_by_tenant ON organization_tenant_members(tenant_id,organization_id);
CREATE TABLE IF NOT EXISTS organization_join_requests (
    id TEXT PRIMARY KEY NOT NULL,
    organization_id TEXT NOT NULL REFERENCES organizations(id),
    tenant_id TEXT NOT NULL REFERENCES tenants(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    requested_role TEXT NOT NULL CHECK(requested_role IN ('viewer','editor','admin')),
    status TEXT NOT NULL CHECK(status IN ('pending','approved','rejected')),
    reviewed_by TEXT REFERENCES users(id),
    reviewed_at INTEGER,
    created_at INTEGER NOT NULL,
    CHECK ((status='pending') = (reviewed_at IS NULL)),
    CHECK (status!='pending' OR reviewed_by IS NULL),
    CHECK (status!='approved' OR reviewed_by IS NOT NULL)
);
CREATE UNIQUE INDEX IF NOT EXISTS organization_pending ON organization_join_requests(organization_id,tenant_id)
    WHERE status='pending';
CREATE TABLE IF NOT EXISTS folder_shares (
    id TEXT PRIMARY KEY NOT NULL,
    organization_id TEXT NOT NULL REFERENCES organizations(id),
    source_tenant_id TEXT NOT NULL,
    source_membership_id TEXT NOT NULL,
    folder_id TEXT NOT NULL,
    requested_by TEXT NOT NULL,
    confirmed_by TEXT,
    state TEXT NOT NULL CHECK(state IN ('pending','active','revoked')),
    version INTEGER NOT NULL CHECK(version>=1),
    permission TEXT NOT NULL DEFAULT 'viewer' CHECK(permission='viewer'),
    model_policy TEXT NOT NULL DEFAULT '[]',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE(id,source_tenant_id),
    FOREIGN KEY(source_tenant_id,folder_id) REFERENCES folders(tenant_id,id),
    FOREIGN KEY(source_tenant_id,requested_by) REFERENCES tenant_members(tenant_id,id),
    FOREIGN KEY(source_tenant_id,confirmed_by) REFERENCES tenant_members(tenant_id,id),
    CHECK(state!='pending' OR confirmed_by IS NULL),
    CHECK(state!='active' OR confirmed_by IS NOT NULL)
);
CREATE UNIQUE INDEX IF NOT EXISTS folder_share_current ON folder_shares(organization_id,source_tenant_id,folder_id)
    WHERE state!='revoked';
CREATE TABLE IF NOT EXISTS folder_share_scope (
    share_id TEXT NOT NULL,
    source_tenant_id TEXT NOT NULL,
    folder_id TEXT NOT NULL,
    PRIMARY KEY(share_id,folder_id),
    FOREIGN KEY(share_id,source_tenant_id) REFERENCES folder_shares(id,source_tenant_id),
    FOREIGN KEY(source_tenant_id,folder_id) REFERENCES folders(tenant_id,id)
);
CREATE INDEX IF NOT EXISTS folder_share_by_folder ON folder_share_scope(source_tenant_id,folder_id);
CREATE TABLE IF NOT EXISTS folder_share_operations (
    operation_id TEXT PRIMARY KEY NOT NULL,
    tenant_id TEXT NOT NULL,
    member_id TEXT NOT NULL,
    signature TEXT NOT NULL,
    share_id TEXT NOT NULL REFERENCES folder_shares(id),
    result_version INTEGER NOT NULL CHECK(result_version>=1),
    FOREIGN KEY(tenant_id,member_id) REFERENCES tenant_members(tenant_id,id)
);
CREATE TABLE IF NOT EXISTS access_bindings (
    issuer TEXT NOT NULL, subject TEXT NOT NULL,
    user_id TEXT NOT NULL UNIQUE REFERENCES users(id),
    binding_id TEXT NOT NULL UNIQUE, PRIMARY KEY(issuer,subject)
);
CREATE TABLE IF NOT EXISTS access_apps (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL UNIQUE, purpose TEXT NOT NULL,
    callback TEXT NOT NULL, digest TEXT UNIQUE, version INTEGER NOT NULL DEFAULT 1,
    minute INTEGER NOT NULL DEFAULT 0, calls INTEGER NOT NULL DEFAULT 0, chars INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS access_enables (
    id TEXT PRIMARY KEY NOT NULL, app TEXT NOT NULL REFERENCES access_apps(id),
    tenant TEXT NOT NULL REFERENCES tenants(id), UNIQUE(app,tenant)
);
CREATE TABLE IF NOT EXISTS access_permits (
    id TEXT PRIMARY KEY NOT NULL, enabled TEXT NOT NULL REFERENCES access_enables(id) ON DELETE CASCADE,
    source TEXT NOT NULL, folder TEXT NOT NULL, share TEXT NOT NULL, receiver TEXT NOT NULL,
    share_version INTEGER NOT NULL, evidence INTEGER NOT NULL CHECK(evidence IN (0,1)),
    save INTEGER NOT NULL CHECK(save IN (0,1) AND save<=evidence),
    target TEXT NOT NULL CHECK(target='' OR evidence=1),
    FOREIGN KEY(source,folder) REFERENCES folders(tenant_id,id),
    UNIQUE(enabled,source,folder,share)
);
CREATE TABLE IF NOT EXISTS access_flows (
    id TEXT PRIMARY KEY NOT NULL, enabled TEXT NOT NULL REFERENCES access_enables(id) ON DELETE CASCADE,
    member TEXT NOT NULL REFERENCES tenant_members(id), audience TEXT NOT NULL CHECK(audience IN ('rest','mcp')),
    callback_state TEXT NOT NULL, challenge TEXT NOT NULL, snapshot TEXT NOT NULL,
    expires INTEGER NOT NULL, permit TEXT REFERENCES access_permits(id) ON DELETE CASCADE,
    session TEXT REFERENCES sessions(digest) ON DELETE CASCADE, scope_version INTEGER,
    code TEXT UNIQUE, token TEXT UNIQUE, calls INTEGER NOT NULL DEFAULT 0, chars INTEGER NOT NULL DEFAULT 0,
    CHECK((permit IS NULL AND session IS NULL AND code IS NULL AND token IS NULL) OR
        (permit IS NOT NULL AND session IS NOT NULL AND scope_version IS NOT NULL AND ((code IS NULL)!=(token IS NULL))))
);
CREATE INDEX IF NOT EXISTS access_expiry ON access_flows(expires);
CREATE TABLE IF NOT EXISTS access_evidence (
    id TEXT PRIMARY KEY NOT NULL, flow TEXT NOT NULL REFERENCES access_flows(id) ON DELETE CASCADE,
    proof TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS access_evidence_flow ON access_evidence(flow);
CREATE TABLE IF NOT EXISTS identity_settings (
    id INTEGER PRIMARY KEY CHECK(id=1),
    version INTEGER NOT NULL CHECK(typeof(version)='integer' AND version>=1),
    cipher BLOB NOT NULL CHECK(typeof(cipher)='blob' AND length(cipher)>=28)
);
CREATE TABLE IF NOT EXISTS access_mapping_mode (
    enabled TEXT PRIMARY KEY NOT NULL REFERENCES access_enables(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS access_mappings (
    id TEXT PRIMARY KEY NOT NULL,
    enabled TEXT NOT NULL REFERENCES access_mapping_mode(enabled) ON DELETE CASCADE,
    external_id TEXT NOT NULL CHECK(length(external_id) BETWEEN 1 AND 128 AND trim(external_id)=external_id),
    member TEXT NOT NULL REFERENCES tenant_members(id),
    UNIQUE(enabled,external_id), UNIQUE(enabled,member)
);

CREATE TABLE IF NOT EXISTS access_policies (
    app TEXT PRIMARY KEY NOT NULL REFERENCES access_apps(id) ON DELETE CASCADE,
    rate_limit_per_minute INTEGER NOT NULL CHECK(typeof(rate_limit_per_minute)='integer' AND rate_limit_per_minute BETWEEN 0 AND 4294967295),
    token_minutes INTEGER NOT NULL CHECK(typeof(token_minutes)='integer' AND token_minutes BETWEEN 1 AND 720)
);
