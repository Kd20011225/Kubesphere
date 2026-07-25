//! Route <-> OpenAPI coverage, in both directions:
//!
//! 1. every served route (the manifest derived from the same route table that
//!    builds the axum router) has a documented path + operation in the
//!    OpenAPI document;
//! 2. every path in the OpenAPI document is actually served.
//!
//! This replaces "spec matches the generator" with "spec matches the API".

use std::collections::HashSet;

use utoipa::openapi::path::PathItem;

fn has_operation(item: &PathItem, method: &str) -> bool {
    match method {
        "GET" => item.get.is_some(),
        "POST" => item.post.is_some(),
        "PUT" => item.put.is_some(),
        "PATCH" => item.patch.is_some(),
        "DELETE" => item.delete.is_some(),
        other => panic!("manifest contains unknown method {other}"),
    }
}

#[test]
fn openapi_covers_every_served_route_and_nothing_more() {
    let doc = kubernetes::openapi::openapi();
    let manifest = kubernetes::route_manifest();
    assert!(
        manifest.len() > 30,
        "manifest looks truncated: {manifest:?}"
    );

    // No duplicate (method, path) pairs in the table.
    let mut seen = HashSet::new();
    for entry in &manifest {
        assert!(seen.insert(entry), "duplicate route in manifest: {entry:?}");
    }

    // Direction 1: routes -> spec.
    for (path, method) in &manifest {
        let full = format!("/api/v1{path}");
        let item = doc
            .paths
            .paths
            .get(&full)
            .unwrap_or_else(|| panic!("OpenAPI is missing path {full} ({method})"));
        assert!(
            has_operation(item, method),
            "OpenAPI is missing {method} {full}"
        );
    }

    // Direction 2: spec -> routes (catches stale documentation).
    let served: HashSet<String> = manifest
        .iter()
        .map(|(path, _)| format!("/api/v1{path}"))
        .collect();
    for documented in doc.paths.paths.keys() {
        assert!(
            served.contains(documented),
            "OpenAPI documents {documented}, but no route serves it"
        );
    }
}
