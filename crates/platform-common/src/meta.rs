//! Canonical representation of a single API resource: identity + timestamps.
//!
//! Every API object embeds this shape (inline or flattened) so clients can
//! rely on uniform metadata across all extensions. Time format is always
//! RFC 3339 / ISO 8601 UTC (`DateTime<Utc>` with serde).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// Uniform resource metadata.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ResourceMeta {
    /// Server-assigned unique identifier.
    pub id: Uuid,
    /// Creation time, RFC 3339 UTC.
    pub created_at: DateTime<Utc>,
    /// Last modification time, RFC 3339 UTC.
    pub updated_at: Option<DateTime<Utc>>,
}
