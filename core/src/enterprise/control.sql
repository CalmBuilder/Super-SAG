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
    acl_version INTEGER NOT NULL DEFAULT 1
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
CREATE INDEX IF NOT EXISTS audit_tenant_page ON audit_logs(tenant_id,id DESC);
CREATE INDEX IF NOT EXISTS audit_cleanup ON audit_logs(created_at,id);
CREATE INDEX IF NOT EXISTS audit_actor_page ON audit_logs(actor_type,actor_id,id DESC);
CREATE INDEX IF NOT EXISTS audit_action_page ON audit_logs(action,id DESC);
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
