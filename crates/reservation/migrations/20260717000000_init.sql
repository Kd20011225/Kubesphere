-- Reservation lifecycle status.
CREATE TYPE reservation_status AS ENUM ('active', 'released');

CREATE TABLE clusters (
    id          UUID PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    enabled     BOOLEAN NOT NULL DEFAULT TRUE,
    draining    BOOLEAN NOT NULL DEFAULT FALSE,
    healthy     BOOLEAN NOT NULL DEFAULT TRUE,
    total_cpu   INTEGER NOT NULL CHECK (total_cpu > 0),
    reserved_cpu INTEGER NOT NULL DEFAULT 0,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Invariants guarding against oversell / negative balance at the DB level.
    CHECK (reserved_cpu >= 0),
    CHECK (reserved_cpu <= total_cpu)
);

CREATE TABLE reservations (
    id          UUID PRIMARY KEY,
    request_id  TEXT NOT NULL UNIQUE,  -- idempotency key
    cluster_id  UUID NOT NULL REFERENCES clusters (id),
    task_id     TEXT NOT NULL,
    cpu         INTEGER NOT NULL CHECK (cpu > 0),
    status      reservation_status NOT NULL DEFAULT 'active',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    released_at TIMESTAMPTZ
);

CREATE INDEX idx_reservations_cluster_id ON reservations (cluster_id);
