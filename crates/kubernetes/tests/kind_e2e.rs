//! Integration tests against a real kind cluster.
//!
//! Gated on `K8S_E2E=1` (set by `scripts/e2e-kind.sh` after creating the
//! cluster). Skipped silently otherwise so plain `cargo test` never requires
//! a cluster. Uses the ambient kubeconfig (`~/.kube/config` / `KUBECONFIG`)
//! exactly like the platform binary does.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use platform_core::{CoreState, MiddlewareConfig, kube_channel::KubeChannel};
use serde_json::{Value, json};
use std::time::Duration;
use tower::ServiceExt;

fn e2e_enabled() -> bool {
    std::env::var("K8S_E2E").as_deref() == Ok("1")
}

async fn app() -> Router {
    let channel = KubeChannel::connect().await;
    assert!(
        channel.client().is_some(),
        "K8S_E2E=1 but no kubeconfig available"
    );
    channel.spawn_monitor();
    // Lazy pool: the kubernetes extension never touches PostgreSQL.
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://postgres:postgres@127.0.0.1:1/unused")
        .expect("lazy pool");
    let state = CoreState::new(pool, platform_core::metrics::install())
        .with_kube(channel)
        .with_kube_writes(true);
    platform_core::build_router(
        state,
        &MiddlewareConfig {
            request_timeout: Duration::from_secs(30),
            body_limit_bytes: 4 * 1_048_576,
            cors_allowed_origins: Vec::new(),
            rate_limit_per_second: 10_000,
            rate_limit_window: Duration::from_secs(1),
        },
        vec![kubernetes::routes(true)],
        platform_core::openapi::build_openapi(Vec::new()),
    )
}

async fn request(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let payload = match body {
        Some(json) => {
            builder = builder.header("content-type", "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(builder.body(payload).expect("request build"))
        .await
        .expect("router oneshot");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body collect")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// POST a YAML body to the apply endpoint and return (status, json body).
async fn post_yaml(app: &Router, yaml: String, suffix: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/kubernetes/apply{suffix}"))
                .header("content-type", "application/yaml")
                .body(Body::from(yaml))
                .expect("request build"),
        )
        .await
        .expect("router oneshot");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body collect")
        .to_bytes();
    (
        status,
        serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
    )
}

/// Full object lifecycle through the platform API against the kind cluster:
/// cluster status -> namespace -> configmap create/get/replace(stale RV =
/// 409)/delete -> dry-run -> secret guard -> apply -> cleanup.
#[tokio::test]
async fn object_lifecycle_against_kind() {
    if !e2e_enabled() {
        eprintln!("skipped: set K8S_E2E=1 (scripts/e2e-kind.sh does this)");
        return;
    }
    let app = app().await;

    // 1. Cluster connectivity + version. The monitor task flips the state to
    //    `connected` after its first apiserver_version() round-trip, so wait
    //    for it instead of racing it.
    let mut body = Value::Null;
    for _ in 0..40 {
        let (status, b) = request(&app, "GET", "/api/v1/kubernetes/cluster", None).await;
        assert_eq!(status, StatusCode::OK, "{b}");
        body = b;
        if body["connectivity"]["state"] == "connected" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(body["connectivity"]["state"], "connected", "{body}");
    assert!(body["version"].as_str().expect("version").starts_with('v'));

    // 2. Namespace create -> list -> detail (usage view) -> delete.
    let ns = "e2e-platform-test";
    let (status, body) = request(
        &app,
        "POST",
        "/api/v1/kubernetes/namespaces",
        Some(json!({ "name": ns, "labels": { "e2e": "true" } })),
    )
    .await;
    assert!(
        status == StatusCode::CREATED || status == StatusCode::CONFLICT,
        "{status} {body}"
    );

    let (status, body) = request(
        &app,
        "GET",
        "/api/v1/kubernetes/namespaces?label_selector=e2e%3Dtrue",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|n| n["metadata"]["name"] == ns)
    );

    let (status, body) = request(
        &app,
        "GET",
        &format!("/api/v1/kubernetes/namespaces/{ns}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["usage"]["pod_count"], 0);

    // 3. ConfigMap create -> get -> replace with stale resourceVersion (409)
    //    -> replace with fresh RV (200) -> delete.
    let cm = json!({
        "apiVersion": "v1",
        "kind": "ConfigMap",
        "metadata": { "name": "e2e-cm", "namespace": ns },
        "data": { "key": "v1" },
    });
    let (status, body) = request(&app, "POST", "/api/v1/kubernetes/configmaps", Some(cm)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let rv1 = body["metadata"]["resourceVersion"]
        .as_str()
        .expect("rv")
        .to_string();

    let (status, body) = request(
        &app,
        "GET",
        &format!("/api/v1/kubernetes/configmaps/{ns}/e2e-cm"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["key"], "v1");

    let mut stale = json!({
        "apiVersion": "v1",
        "kind": "ConfigMap",
        "metadata": { "name": "e2e-cm", "namespace": ns },
        "data": { "key": "v2" },
    });
    // Missing RV is rejected client-side with 400.
    let (status, body) = request(
        &app,
        "PUT",
        &format!("/api/v1/kubernetes/configmaps/{ns}/e2e-cm"),
        Some(stale.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // A made-up (stale) RV hits the API server's optimistic concurrency: 409.
    stale["metadata"]["resourceVersion"] = json!("1");
    let (status, body) = request(
        &app,
        "PUT",
        &format!("/api/v1/kubernetes/configmaps/{ns}/e2e-cm"),
        Some(stale),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "K8S_CONFLICT");

    // Fresh RV replaces cleanly.
    let fresh = json!({
        "apiVersion": "v1",
        "kind": "ConfigMap",
        "metadata": { "name": "e2e-cm", "namespace": ns, "resourceVersion": rv1 },
        "data": { "key": "v2" },
    });
    let (status, body) = request(
        &app,
        "PUT",
        &format!("/api/v1/kubernetes/configmaps/{ns}/e2e-cm"),
        Some(fresh),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["key"], "v2");

    // 4. Dry-run create validates without persisting.
    let dry = json!({
        "apiVersion": "v1",
        "kind": "ConfigMap",
        "metadata": { "name": "e2e-dry", "namespace": ns },
        "data": { "k": "v" },
    });
    let (status, body) = request(
        &app,
        "POST",
        "/api/v1/kubernetes/configmaps?dry_run=All",
        Some(dry),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, _) = request(
        &app,
        "GET",
        &format!("/api/v1/kubernetes/configmaps/{ns}/e2e-dry"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "dry-run must not persist");

    // 5. Secret guard: list/detail expose keys only; reveal returns values.
    let secret = json!({
        "apiVersion": "v1",
        "kind": "Secret",
        "metadata": { "name": "e2e-secret", "namespace": ns },
        "stringData": { "password": "s3cr3t-e2e" },
    });
    let (status, body) = request(&app, "POST", "/api/v1/kubernetes/secrets", Some(secret)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(
        !body.to_string().contains("s3cr3t-e2e") && !body.to_string().contains("czNjcjN0"),
        "create response must not echo secret values: {body}"
    );

    let (status, body) = request(
        &app,
        "GET",
        &format!("/api/v1/kubernetes/secrets?namespace={ns}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed = &body["items"][0];
    assert_eq!(listed["keys"], json!(["password"]));
    assert!(
        !listed.to_string().contains("s3cr3t-e2e"),
        "list must not leak values: {listed}"
    );

    let (status, body) = request(
        &app,
        "GET",
        &format!("/api/v1/kubernetes/secrets/{ns}/e2e-secret"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("s3cr3t-e2e"), "{body}");
    let secret_rv = body["resource_version"]
        .as_str()
        .expect("summary carries resourceVersion for replace")
        .to_string();

    // 5b. Write paths must not be value backdoors: PATCH {} used to return
    //     the full object (base64 data included) with no access check and no
    //     audit event. Every write response is now a metadata-only summary.
    for (method, payload) in [
        ("PATCH", json!({})),
        (
            "PUT",
            json!({
                "apiVersion": "v1",
                "kind": "Secret",
                "metadata": {
                    "name": "e2e-secret",
                    "namespace": ns,
                    "resourceVersion": secret_rv,
                },
                "stringData": { "password": "s3cr3t-e2e" },
            }),
        ),
    ] {
        let (status, body) = request(
            &app,
            method,
            &format!("/api/v1/kubernetes/secrets/{ns}/e2e-secret"),
            Some(payload),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{method}: {body}");
        let text = body.to_string();
        assert!(
            !text.contains("s3cr3t-e2e") && !text.contains("czNjcjN0"),
            "{method} response leaked a secret value: {text}"
        );
        assert!(
            body["keys"].is_array(),
            "{method} must return a metadata summary: {text}"
        );
    }

    let (status, body) = request(
        &app,
        "POST",
        &format!("/api/v1/kubernetes/secrets/{ns}/e2e-secret/reveal"),
        Some(json!({ "keys": ["password"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["password"], "s3cr3t-e2e");

    // 6. YAML apply (server-side) — idempotent: apply twice, both succeed.
    let manifest = format!(
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: e2e-applied\n  namespace: {ns}\ndata:\n  applied: \"yes\"\n"
    );
    for round in 0..2 {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/kubernetes/apply")
                    .header("content-type", "application/yaml")
                    .body(Body::from(manifest.clone()))
                    .expect("request build"),
            )
            .await
            .expect("router oneshot");
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "apply round {round} must be idempotent"
        );
    }

    // 6b. Multi-document apply: one bad document fails the WHOLE request and
    //     nothing is persisted — no partial application.
    // Malformed YAML in document #2.
    let mixed = format!(
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: e2e-mixed-ok\n  namespace: {ns}\n---\n  broken: [unclosed\n"
    );
    let (status, body) = post_yaml(&app, mixed, "").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or("")
            .contains("document #2"),
        "{body}"
    );
    let (status, _) = request(
        &app,
        "GET",
        &format!("/api/v1/kubernetes/configmaps/{ns}/e2e-mixed-ok"),
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "document #1 must not be persisted when #2 is malformed"
    );

    // Well-formed YAML but server-side invalid (uppercase object name) in
    // document #2 — caught by the validate phase before any real apply.
    let mixed = format!(
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: e2e-mixed-ok2\n  namespace: {ns}\n---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: INVALID_Name\n  namespace: {ns}\n"
    );
    let (status, body) = post_yaml(&app, mixed, "").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "K8S_INVALID", "{body}");
    let (status, _) = request(
        &app,
        "GET",
        &format!("/api/v1/kubernetes/configmaps/{ns}/e2e-mixed-ok2"),
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "document #1 must not be persisted when #2 fails validation"
    );

    // Whole-request dry run: validates without persisting anything.
    let dry = format!(
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: e2e-apply-dry\n  namespace: {ns}\n"
    );
    let (status, body) = post_yaml(&app, dry, "?dry_run=All").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = request(
        &app,
        "GET",
        &format!("/api/v1/kubernetes/configmaps/{ns}/e2e-apply-dry"),
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "dry-run apply must not persist"
    );

    // 7. Unknown resource -> 404 K8S_NOT_FOUND.
    let (status, body) = request(
        &app,
        "GET",
        &format!("/api/v1/kubernetes/configmaps/{ns}/does-not-exist"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["code"], "K8S_NOT_FOUND");

    // 8. Cleanup.
    let (status, _) = request(
        &app,
        "DELETE",
        &format!("/api/v1/kubernetes/configmaps/{ns}/e2e-cm"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = request(
        &app,
        "DELETE",
        &format!("/api/v1/kubernetes/namespaces/{ns}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

/// Pod logs flow: run a tiny logging pod, fetch its log through the API.
#[tokio::test]
async fn pod_logs_against_kind() {
    if !e2e_enabled() {
        eprintln!("skipped: set K8S_E2E=1");
        return;
    }
    let app = app().await;
    let ns = "default";
    let name = "e2e-log-pod";

    let manifest = "apiVersion: v1\nkind: Pod\nmetadata:\n  name: e2e-log-pod\n  namespace: default\nspec:\n  restartPolicy: Never\n  containers:\n    - name: main\n      image: busybox:1.36\n      command: [\"sh\", \"-c\", \"echo platform-e2e-log-line; sleep 30\"]\n";
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/kubernetes/apply")
                .header("content-type", "application/yaml")
                .body(Body::from(manifest))
                .expect("request build"),
        )
        .await
        .expect("router oneshot");
    let apply_status = response.status();
    let apply_body = response
        .into_body()
        .collect()
        .await
        .expect("body collect")
        .to_bytes();
    assert_eq!(
        apply_status,
        StatusCode::OK,
        "apply failed: {}",
        String::from_utf8_lossy(&apply_body)
    );

    // Wait for the container to start producing logs (max 60s).
    let mut log_text = String::new();
    for _ in 0..30 {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/kubernetes/pods/{ns}/{name}/log?tail_lines=10"
                    ))
                    .body(Body::empty())
                    .expect("request build"),
            )
            .await
            .expect("router oneshot");
        if response.status() == StatusCode::OK {
            let bytes = response
                .into_body()
                .collect()
                .await
                .expect("body collect")
                .to_bytes();
            log_text = String::from_utf8_lossy(&bytes).into_owned();
            if log_text.contains("platform-e2e-log-line") {
                break;
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    assert!(
        log_text.contains("platform-e2e-log-line"),
        "log endpoint must return the pod's output, got: {log_text:?}"
    );

    let (status, _) = request(
        &app,
        "DELETE",
        &format!("/api/v1/kubernetes/pods/{ns}/{name}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}
