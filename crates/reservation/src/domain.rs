//! Domain model: database entities and service-layer inputs.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// A compute cluster whose CPU capacity can be reserved.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Cluster {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub draining: bool,
    pub healthy: bool,
    pub total_cpu: i32,
    pub reserved_cpu: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Cluster {
    /// CPU that can still be reserved. Never negative thanks to DB invariants.
    pub fn available_cpu(&self) -> i32 {
        self.total_cpu - self.reserved_cpu
    }

    /// Only enabled, healthy, non-draining clusters accept new reservations.
    pub fn is_reservable(&self) -> bool {
        self.enabled && self.healthy && !self.draining
    }
}

/// Lifecycle of a reservation, backed by the `reservation_status` PG enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, ToSchema)]
#[sqlx(type_name = "reservation_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum ReservationStatus {
    Active,
    Released,
}

/// A CPU reservation against a cluster.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Reservation {
    pub id: Uuid,
    pub request_id: String,
    pub cluster_id: Uuid,
    pub task_id: String,
    pub cpu: i32,
    pub status: ReservationStatus,
    pub created_at: DateTime<Utc>,
    pub released_at: Option<DateTime<Utc>>,
}

/// Input for creating a cluster.
#[derive(Debug, Clone)]
pub struct CreateClusterInput {
    pub name: String,
    pub total_cpu: i32,
}

/// Input for creating a reservation.
#[derive(Debug, Clone)]
pub struct CreateReservationInput {
    /// Client-chosen idempotency key (ADR 0004).
    pub request_id: String,
    pub task_id: String,
    pub cluster_id: Uuid,
    pub cpu: i32,
}

impl CreateReservationInput {
    /// True when `existing` is the same logical request as this input, i.e.
    /// the replay is identical and may return the stored reservation (ADR 0004).
    pub fn matches(&self, existing: &Reservation) -> bool {
        self.task_id == existing.task_id
            && self.cluster_id == existing.cluster_id
            && self.cpu == existing.cpu
    }
}
