-- M2 tenancy hierarchy (ADR 0001). The tenant model:
--   registered_clusters  the Kubernetes clusters the platform manages.
--   workspaces           a tenant unit within a cluster.
--   projects             a project == a Kubernetes namespace in a cluster.
--   project_quotas       soft quotas enforced via ResourceQuota/LimitRange (L5).
--
-- `Project = (cluster_id, namespace)` is the tenancy primitive that ties a
-- Kubernetes namespace to a workspace; L4's tenant filtering resolves a
-- principal's visible projects to the namespace set they may query.

CREATE TYPE cluster_conn_mode AS ENUM ('direct_kubeconfig', 'agent');
CREATE TYPE cluster_health AS ENUM ('healthy', 'degraded', 'disconnected', 'unknown');

CREATE TABLE registered_clusters (
    id                  UUID PRIMARY KEY,
    name                TEXT NOT NULL UNIQUE,
    conn_mode           cluster_conn_mode NOT NULL,
    -- Encrypted credential envelope (L5: AES-GCM). BYTEA, never plaintext;
    -- for direct_kubeconfig this holds the encrypted kubeconfig; for agent it
    -- holds the enrollment secret.
    credential_envelope BYTEA,
    kek_id              TEXT,
    api_endpoint        TEXT,
    health_status       cluster_health NOT NULL DEFAULT 'unknown',
    health_checked_at   TIMESTAMPTZ,
    -- Revoked clusters refuse new connections (L5); deletion is soft.
    revoked             BOOLEAN NOT NULL DEFAULT FALSE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE workspaces (
    id         UUID PRIMARY KEY,
    name       TEXT NOT NULL,
    cluster_id UUID NOT NULL REFERENCES registered_clusters (id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (cluster_id, name)
);

CREATE TABLE projects (
    id           UUID PRIMARY KEY,
    name         TEXT NOT NULL,
    workspace_id UUID NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
    -- Denormalized cluster_id for fast tenant-scope resolution (avoids a join
    -- through workspaces on every request).
    cluster_id   UUID NOT NULL REFERENCES registered_clusters (id),
    namespace    TEXT NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, name),
    -- One project per (cluster, namespace): the tenancy invariant.
    UNIQUE (cluster_id, namespace)
);

CREATE TABLE project_quotas (
    project_id    UUID PRIMARY KEY REFERENCES projects (id) ON DELETE CASCADE,
    cpu_requests  TEXT,
    cpu_limits    TEXT,
    mem_requests  TEXT,
    mem_limits    TEXT,
    pod_count     INTEGER,
    pvc_count     INTEGER,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- Fast tenant-scope lookups: a principal's visible projects by cluster.
CREATE INDEX idx_projects_cluster ON projects (cluster_id);
CREATE INDEX idx_projects_workspace ON projects (workspace_id);
