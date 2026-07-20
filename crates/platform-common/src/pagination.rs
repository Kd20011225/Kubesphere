//! Uniform pagination contract for all list endpoints.
//!
//! Query: `?page=1&page_size=20` (1-based; page_size clamped to
//! `1..=MAX_PAGE_SIZE`). Response: `Page<T>` envelope.

use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

pub const DEFAULT_PAGE_SIZE: u32 = 20;
pub const MAX_PAGE_SIZE: u32 = 100;

/// Standard pagination query parameters.
#[derive(Debug, Clone, Copy, Deserialize, IntoParams)]
pub struct PageQuery {
    /// 1-based page number. Defaults to 1.
    #[serde(default = "default_page")]
    #[param(minimum = 1, default = 1)]
    pub page: u32,
    /// Items per page, clamped to 1..=100. Defaults to 20.
    #[serde(default = "default_page_size")]
    #[param(minimum = 1, maximum = 100, default = 20)]
    pub page_size: u32,
}

const fn default_page() -> u32 {
    1
}

const fn default_page_size() -> u32 {
    DEFAULT_PAGE_SIZE
}

impl Default for PageQuery {
    fn default() -> Self {
        Self {
            page: default_page(),
            page_size: default_page_size(),
        }
    }
}

impl PageQuery {
    /// Normalized values within bounds.
    pub fn normalized(self) -> Self {
        Self {
            page: self.page.max(1),
            page_size: self.page_size.clamp(1, MAX_PAGE_SIZE),
        }
    }

    /// SQL OFFSET for the normalized page.
    pub fn offset(self) -> i64 {
        let page = self.normalized();
        i64::from(page.page - 1) * i64::from(page.page_size)
    }

    /// SQL LIMIT for the normalized page.
    pub fn limit(self) -> i64 {
        i64::from(self.normalized().page_size)
    }
}

/// Standard paginated list envelope.
#[derive(Debug, Serialize, ToSchema)]
pub struct Page<T: Serialize> {
    /// Items of the current page.
    pub items: Vec<T>,
    /// 1-based current page.
    pub page: u32,
    /// Requested (normalized) page size.
    pub page_size: u32,
    /// Total number of items across all pages.
    pub total: u64,
}

impl<T: Serialize> Page<T> {
    pub fn new(items: Vec<T>, query: PageQuery, total: u64) -> Self {
        let query = query.normalized();
        Self {
            items,
            page: query.page,
            page_size: query.page_size,
            total,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_query_is_clamped() {
        let q = PageQuery {
            page: 0,
            page_size: 10_000,
        }
        .normalized();
        assert_eq!(q.page, 1);
        assert_eq!(q.page_size, MAX_PAGE_SIZE);
    }

    #[test]
    fn offset_limit_math() {
        let q = PageQuery {
            page: 3,
            page_size: 25,
        };
        assert_eq!(q.offset(), 50);
        assert_eq!(q.limit(), 25);
    }
}
