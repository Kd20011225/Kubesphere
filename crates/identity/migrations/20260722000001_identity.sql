-- M2 identity & RBAC (ADR 0001, 0005). Platform-owned data: users, groups,
-- roles (built-in + custom), permissions, role bindings, and session
-- revocation. The platform's RBAC engine (service/authorize.rs) resolves a
-- decision by unioning the caller's bindings across the containing scopes
-- (platform > cluster > workspace > project).

CREATE TYPE identity_source AS ENUM ('oidc', 'local_breakglass');
CREATE TYPE role_scope_level AS ENUM ('platform', 'cluster', 'workspace', 'project');

CREATE TABLE users (
    id            UUID PRIMARY KEY,
    subject       TEXT NOT NULL UNIQUE,          -- OIDC sub or local username
    display_name  TEXT NOT NULL,
    email         TEXT,
    source        identity_source NOT NULL,
    -- argon2 hash, required ONLY for local_breakglass; NULL for oidc users.
    password_hash TEXT,
    is_active     BOOLEAN NOT NULL DEFAULT TRUE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (
        (source = 'local_breakglass' AND password_hash IS NOT NULL)
        OR source = 'oidc'
    )
);

CREATE TABLE groups (
    id         UUID PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE user_groups (
    user_id  UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    group_id UUID NOT NULL REFERENCES groups (id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, group_id)
);

-- Built-in + custom roles. Built-ins are seeded once (see service/seed.rs);
-- custom roles are operator-created with a chosen set of permissions.
CREATE TABLE roles (
    id          UUID PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,            -- e.g. platform-admin
    scope_level role_scope_level NOT NULL,
    is_builtin  BOOLEAN NOT NULL DEFAULT FALSE,
    description TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE permissions (
    id          UUID PRIMARY KEY,
    code        TEXT NOT NULL UNIQUE,            -- e.g. k8s.secrets.reveal
    resource    TEXT NOT NULL,                   -- secrets | pods | * | nodes ...
    verb        TEXT NOT NULL,                   -- get|list|create|update|patch|delete|reveal|*
    description TEXT,
    -- The (resource, verb) pair is the natural key the engine matches on; it
    -- must be unique so two permissions can't both claim the same grant.
    UNIQUE (resource, verb)
);

CREATE TABLE role_permissions (
    role_id       UUID NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    permission_id UUID NOT NULL REFERENCES permissions (id) ON DELETE CASCADE,
    PRIMARY KEY (role_id, permission_id)
);

-- A binding grants a role to a subject (a user OR a group) within a scope.
-- Scope narrowing columns are progressively set: a platform-scoped binding
-- has all three NULL; a project-scoped binding has cluster+workspace+project
-- all set. The engine unions all bindings whose scope CONTAINS the target.
CREATE TABLE role_bindings (
    id           UUID PRIMARY KEY,
    role_id      UUID NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    user_id      UUID REFERENCES users (id) ON DELETE CASCADE,
    group_id     UUID REFERENCES groups (id) ON DELETE CASCADE,
    -- Scope narrowing. cluster_id NULL => applies to every cluster (platform
    -- scope). workspace_id/project_id narrow further (see scope_level).
    cluster_id   UUID,
    workspace_id UUID,
    project_id   UUID,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Exactly one subject per binding.
    CHECK ((user_id IS NOT NULL) <> (group_id IS NOT NULL)),
    -- Scope narrowing must be monotonic: narrowing workspace requires a
    -- cluster; narrowing a project requires a workspace.
    CHECK (
        (workspace_id IS NULL OR cluster_id IS NOT NULL)
        AND (project_id IS NULL OR workspace_id IS NOT NULL)
    )
);
CREATE INDEX idx_role_bindings_user ON role_bindings (user_id);
CREATE INDEX idx_role_bindings_group ON role_bindings (group_id);
CREATE INDEX idx_role_bindings_scope ON role_bindings (cluster_id, workspace_id, project_id);

-- Session revocation (JWT jti). GC'd by expires_at.
CREATE TABLE revoked_sessions (
    jti        TEXT PRIMARY KEY,
    revoked_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX idx_revoked_sessions_expires ON revoked_sessions (expires_at);
