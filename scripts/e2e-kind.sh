#!/usr/bin/env bash
# M1 end-to-end: one command creates a kind cluster, installs test workloads,
# builds and starts the platform (API + console), then verifies the full
# UI-facing API flow: create Deployment+Service -> rollout -> pods/events/logs
# -> image update -> rollback -> delete.
#
# Usage:
#   scripts/e2e-kind.sh             # create (or reuse) env and run all checks
#   scripts/e2e-kind.sh --teardown  # also delete the kind cluster at the end
#
# Requirements: docker, kind, kubectl, cargo, node/npm (for the console build).
set -euo pipefail

CLUSTER_NAME="${E2E_CLUSTER:-k3s-platform-m1}"
BIND_ADDR="${BIND_ADDR:-127.0.0.1:8080}"
PG_CONTAINER="${E2E_PG_CONTAINER:-k3s-platform-pg}"
# Dedicated host port for the e2e database so a dev Postgres on 5432 never
# collides with the e2e container (stale containers keep their original port
# bindings; sharing a port produced silent PoolTimedOut failures).
PG_PORT="${E2E_PG_PORT:-54329}"
DATABASE_URL="${DATABASE_URL:-postgres://postgres:postgres@127.0.0.1:${PG_PORT}/task_reservation}"
# Registry mirror for the kind node's containerd: the node pulls images
# directly (not through the host Docker daemon), which fails in networks
# where docker.io is unreachable. Set E2E_REGISTRY_MIRROR="" to disable.
E2E_REGISTRY_MIRROR="${E2E_REGISTRY_MIRROR-docker.m.daocloud.io}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LOG_FILE="${E2E_LOG:-/tmp/k3s-platform-e2e.log}"
TEARDOWN=0
[[ "${1:-}" == "--teardown" ]] && TEARDOWN=1

PLATFORM_PID=""
RO_PID=""
cleanup() {
  [[ -n "$RO_PID" ]] && kill "$RO_PID" 2>/dev/null || true
  [[ -n "$PLATFORM_PID" ]] && kill "$PLATFORM_PID" 2>/dev/null || true
  if [[ "$TEARDOWN" == "1" ]]; then
    kind delete cluster --name "$CLUSTER_NAME" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT

step() { printf '\n\033[1;34m== %s ==\033[0m\n' "$*"; }
fail() { printf '\033[1;31mFAIL: %s\033[0m\n' "$*" >&2; exit 1; }
ok() { printf '\033[1;32mok: %s\033[0m\n' "$*"; }

step "0. prerequisites"
for cmd in docker kind kubectl cargo curl; do
  command -v "$cmd" >/dev/null || fail "missing $cmd"
done
docker info >/dev/null 2>&1 || fail "docker daemon not running"

step "1. kind cluster '$CLUSTER_NAME'"
if ! kind get clusters 2>/dev/null | grep -qx "$CLUSTER_NAME"; then
  KIND_CONFIG=$(mktemp "${TMPDIR:-/tmp}/kind-config-XXXXXX.yaml")
  {
    echo "kind: Cluster"
    echo "apiVersion: kind.x-k8s.io/v1alpha4"
    if [[ -n "$E2E_REGISTRY_MIRROR" ]]; then
      cat <<EOF
containerdConfigPatches:
- |
  [plugins."io.containerd.grpc.v1.cri".registry.mirrors."docker.io"]
    endpoint = ["https://$E2E_REGISTRY_MIRROR", "https://registry-1.docker.io"]
EOF
    fi
  } > "$KIND_CONFIG"
  # kind propagates host proxy env vars into the node containers; a
  # localhost proxy (127.0.0.1:7897) is meaningless inside a node and breaks
  # containerd image pulls. Strip proxy vars for cluster creation — the
  # node reaches the registry mirror directly.
  env -u HTTP_PROXY -u HTTPS_PROXY -u http_proxy -u https_proxy -u ALL_PROXY -u all_proxy \
    kind create cluster --name "$CLUSTER_NAME" --config "$KIND_CONFIG" --wait 120s
fi
kubectl config use-context "kind-$CLUSTER_NAME" >/dev/null
kubectl wait --for=condition=Ready node --all --timeout=120s >/dev/null
kubectl version --short 2>/dev/null | grep -i server || kubectl version | grep -i server || true

step "2. test workloads"
kubectl apply -f "$REPO_ROOT/deploy/e2e/workloads.yaml" >/dev/null
kubectl rollout status deployment/e2e-fixture --timeout=180s >/dev/null
ok "fixture deployment rolled out"

step "3. postgres (platform data)"
# A stale container keeps its original port binding; recreate it when it
# does not match the configured port.
if docker ps -a --format '{{.Names}}' | grep -qx "$PG_CONTAINER" \
  && ! docker port "$PG_CONTAINER" 2>/dev/null | grep -q ":${PG_PORT}$"; then
  docker rm -f "$PG_CONTAINER" >/dev/null
fi
if ! docker ps -a --format '{{.Names}}' | grep -qx "$PG_CONTAINER"; then
  docker run -d --name "$PG_CONTAINER" \
    -e POSTGRES_USER=postgres -e POSTGRES_PASSWORD=postgres \
    -e POSTGRES_DB=task_reservation -p "${PG_PORT}:5432" \
    postgres:16-alpine >/dev/null
fi
docker start "$PG_CONTAINER" >/dev/null 2>&1 || true
for i in $(seq 1 30); do
  docker exec "$PG_CONTAINER" pg_isready -U postgres >/dev/null 2>&1 && break
  sleep 1
done
ok "postgres ready"

step "4. console build"
(cd "$REPO_ROOT/web" && npm ci --silent && npm run build --silent)
ok "console built to web/dist"

step "5. platform binary"
cargo build --manifest-path "$REPO_ROOT/Cargo.toml" -p k3s-platform 2>&1 | tail -1
# Strip proxy env vars for the platform process: kind's API server is a
# localhost endpoint and must never be routed through a corporate/dev proxy.
# KUBE_WRITES_ENABLED=true: this script performs the full create/rollout/
# update/rollback/delete flow, so the read-only default must be explicitly
# lifted here (in production the operator opts in behind auth + ingress).
DATABASE_URL="$DATABASE_URL" BIND_ADDR="$BIND_ADDR" WEB_ROOT="$REPO_ROOT/web/dist" \
  KUBE_WRITES_ENABLED=true \
  RUST_LOG="info,platform_audit=info" \
  env -u HTTP_PROXY -u HTTPS_PROXY -u http_proxy -u https_proxy -u ALL_PROXY -u all_proxy \
  "$REPO_ROOT/target/debug/k3s-platform" >"$LOG_FILE" 2>&1 &
PLATFORM_PID=$!
for i in $(seq 1 60); do
  curl -sf "http://$BIND_ADDR/readyz" >/dev/null 2>&1 && break
  sleep 1
  [[ "$i" == "60" ]] && { tail -30 "$LOG_FILE"; fail "platform did not become ready"; }
done
ok "platform ready at http://$BIND_ADDR (writes ENABLED for e2e; logs: $LOG_FILE)"

API="http://$BIND_ADDR/api/v1/kubernetes"

step "6. cluster status"
BODY=$(curl -sf "$API/cluster")
echo "$BODY" | grep -q '"state":"connected"' || fail "cluster not connected: $BODY"
echo "$BODY" | python3 -c 'import sys,json; d=json.load(sys.stdin); print("connected:", d["version"])'
echo "$BODY" | grep -q '"write_enabled":true' \
  || fail "cluster status must report write_enabled=true for this run: $BODY"

step "7. create Deployment + Service through the platform API (server-side apply)"
cat > /tmp/e2e-app.yaml <<'EOF'
apiVersion: apps/v1
kind: Deployment
metadata:
  name: e2e-flow
  namespace: default
spec:
  replicas: 2
  selector:
    matchLabels: { app: e2e-flow }
  template:
    metadata:
      labels: { app: e2e-flow }
    spec:
      containers:
        - name: web
          image: nginx:1.26
          ports: [{ containerPort: 80 }]
---
apiVersion: v1
kind: Service
metadata:
  name: e2e-flow
  namespace: default
spec:
  selector: { app: e2e-flow }
  ports: [{ port: 80, targetPort: 80 }]
EOF
curl -sf -X POST "$API/apply" -H 'content-type: application/yaml' --data-binary @/tmp/e2e-app.yaml
echo
# Idempotency: applying the same manifest again must succeed (server-side apply).
curl -sf -X POST "$API/apply" -H 'content-type: application/yaml' --data-binary @/tmp/e2e-app.yaml >/dev/null
ok "apply is idempotent"

step "8. observe rollout via platform API"
for i in $(seq 1 60); do
  READY=$(curl -sf "$API/deployments/default/e2e-flow" | python3 -c \
    'import sys,json; d=json.load(sys.stdin); print(d.get("status",{}).get("readyReplicas",0))')
  [[ "$READY" == "2" ]] && break
  sleep 2
  [[ "$i" == "60" ]] && fail "rollout did not complete"
done
ok "rollout complete (2/2 ready)"

step "9. pods / events / logs"
POD=$(curl -sf "$API/pods?label_selector=app%3De2e-flow" | python3 -c \
  'import sys,json; print(json.load(sys.stdin)["items"][0]["metadata"]["name"])')
echo "pod: $POD"
curl -sf "$API/events?namespace=default&involved_object=e2e-flow" | grep -q '"items"' \
  || fail "events endpoint failed"
LOG=$(curl -sf "$API/pods/default/$POD/log?tail_lines=5")
echo "$LOG" | head -2
ok "pods, events and logs reachable"

step "10. optimistic concurrency: stale resourceVersion -> 409"
kubectl -n default create configmap e2e-fixture-cm --from-literal=k=v1 --dry-run=client -o yaml \
  | kubectl apply -f - >/dev/null
CM=$(curl -sf "$API/configmaps/default/e2e-fixture-cm")
STALE=$(echo "$CM" | python3 -c \
  'import sys,json; d=json.load(sys.stdin); d["metadata"]["resourceVersion"]="1"; d["data"]["k"]="v2"; print(json.dumps(d))')
CODE=$(curl -s -o /tmp/e2e-409.json -w '%{http_code}' -X PUT "$API/configmaps/default/e2e-fixture-cm" \
  -H 'content-type: application/json' -d "$STALE")
[[ "$CODE" == "409" ]] || fail "expected 409, got $CODE"
grep -q '"code":"K8S_CONFLICT"' /tmp/e2e-409.json || fail "wrong envelope: $(cat /tmp/e2e-409.json)"
ok "stale resourceVersion -> 409 K8S_CONFLICT"

step "11. dry-run does not persist"
CODE=$(curl -s -o /dev/null -w '%{http_code}' -X POST "$API/configmaps?dry_run=All" \
  -H 'content-type: application/json' \
  -d '{"apiVersion":"v1","kind":"ConfigMap","metadata":{"name":"e2e-dry","namespace":"default"}}')
[[ "$CODE" == "201" ]] || fail "dry-run create returned $CODE"
CODE=$(curl -s -o /dev/null -w '%{http_code}' "$API/configmaps/default/e2e-dry")
[[ "$CODE" == "404" ]] || fail "dry-run object persisted!"
ok "dry-run validated without persisting"

step "12. secret guard"
kubectl -n default create secret generic e2e-secret --from-literal=password=topsecret \
  --dry-run=client -o yaml | kubectl apply -f - >/dev/null
LIST=$(curl -sf "$API/secrets?namespace=default")
echo "$LIST" | grep -q topsecret && fail "secret value leaked in list!"
CODE=$(curl -s -o /tmp/e2e-reveal.json -w '%{http_code}' \
  -X POST "$API/secrets/default/e2e-secret/reveal" \
  -H 'content-type: application/json' -d '{"keys":["password"]}')
[[ "$CODE" == "200" ]] || fail "reveal returned $CODE: $(cat /tmp/e2e-reveal.json)"
grep -q topsecret /tmp/e2e-reveal.json || fail "reveal did not return the value"
grep -q "secret.reveal" "$LOG_FILE" || fail "no audit event for secret reveal"
ok "list hides values; reveal is access-checked and audited"

step "13. image update -> rollout -> rollback"
curl -sf -X PATCH "$API/deployments/default/e2e-flow/image" \
  -H 'content-type: application/json' -d '{"image":"nginx:1.27"}' >/dev/null
for i in $(seq 1 60); do
  IMG_READY=$(curl -sf "$API/deployments/default/e2e-flow" | python3 -c \
    'import sys,json; d=json.load(sys.stdin); s=d.get("status",{}); print(s.get("updatedReplicas",0), s.get("readyReplicas",0))')
  [[ "$IMG_READY" == "2 2" ]] && break
  sleep 2
  [[ "$i" == "60" ]] && fail "image update rollout did not complete"
done
IMAGE=$(kubectl -n default get deploy e2e-flow -o jsonpath='{.spec.template.spec.containers[0].image}')
[[ "$IMAGE" == "nginx:1.27" ]] || fail "image not updated: $IMAGE"
ok "image updated to nginx:1.27 and rolled out"

curl -sf -X POST "$API/deployments/default/e2e-flow/rollback" >/dev/null
for i in $(seq 1 60); do
  IMAGE=$(kubectl -n default get deploy e2e-flow -o jsonpath='{.spec.template.spec.containers[0].image}' 2>/dev/null || true)
  [[ "$IMAGE" == "nginx:1.26" ]] && break
  sleep 2
  [[ "$i" == "60" ]] && fail "rollback did not restore nginx:1.26 (got $IMAGE)"
done
kubectl rollout status deployment/e2e-flow --timeout=120s >/dev/null
ok "rollback restored nginx:1.26"

step "14. delete through the platform API"
curl -sf -X DELETE "$API/services/default/e2e-flow" >/dev/null
curl -sf -X DELETE "$API/deployments/default/e2e-flow" >/dev/null
for i in $(seq 1 30); do
  CODE=$(curl -s -o /dev/null -w '%{http_code}' "$API/deployments/default/e2e-flow")
  [[ "$CODE" == "404" ]] && break
  sleep 2
done
[[ "$CODE" == "404" ]] || fail "deployment still exists after delete"
ok "resources deleted"

step "15. kubernetes extension integration tests (K8S_E2E=1)"
env -u HTTP_PROXY -u HTTPS_PROXY -u http_proxy -u https_proxy -u ALL_PROXY -u all_proxy \
  K8S_E2E=1 cargo test --manifest-path "$REPO_ROOT/Cargo.toml" -p kubernetes --test kind_e2e \
  -- --test-threads=1 2>&1 | tail -5

step "16. UI e2e (Playwright: create -> rollout -> logs -> update -> rollback -> delete)"
# The acceptance flow is driven through the REAL UI, not curl: Playwright
# clicks the Create form, watches the rollout poll, updates the image, rolls
# back, and deletes — proving UI -> API -> Kubernetes -> watch end to end.
(cd "$REPO_ROOT/web" && E2E_BASE_URL="http://$BIND_ADDR" npx playwright test)
ok "Playwright UI e2e passed"

# The spec deletes BOTH the Deployment and the Service through the UI. Assert
# each is gone SEPARATELY: a combined `kubectl get deploy,svc` can return
# nonzero for one NotFound while the other still exists, which the old
# `&& fail || ok` would falsely report as success.
if kubectl -n default get deploy ui-e2e-flow >/dev/null 2>&1; then
  fail "Playwright left a ui-e2e-flow Deployment behind"
fi
if kubectl -n default get svc ui-e2e-flow >/dev/null 2>&1; then
  fail "Playwright left a ui-e2e-flow Service behind"
fi
ok "Playwright cleaned up ui-e2e-flow (deploy + service)"

step "17. console smoke (served by the platform binary)"
curl -sf "http://$BIND_ADDR/" | grep -q '<div id="root">' || fail "console index not served"
CODE=$(curl -s -o /dev/null -w '%{http_code}' "http://$BIND_ADDR/api/v1/kubernetes/does-not-exist")
[[ "$CODE" == "404" ]] || fail "unknown API route must 404, got $CODE"
ok "console served; API 404 envelope intact"

step "18. read-only default (a fresh platform with writes DISABLED rejects writes)"
# Spin a second platform on :8081 WITHOUT KUBE_WRITES_ENABLED and prove every
# write method is 403 KUBE_WRITES_DISABLED while reads still pass the guard.
RO_PORT=8081
RO_PID=""
DATABASE_URL="$DATABASE_URL" BIND_ADDR="127.0.0.1:$RO_PORT" WEB_ROOT="$REPO_ROOT/web/dist" \
  RUST_LOG="warn" \
  env -u HTTP_PROXY -u HTTPS_PROXY -u http_proxy -u https_proxy -u ALL_PROXY -u all_proxy \
  "$REPO_ROOT/target/debug/k3s-platform" >/tmp/k3s-readonly.log 2>&1 &
RO_PID=$!
for i in $(seq 1 60); do
  curl -sf "http://127.0.0.1:$RO_PORT/readyz" >/dev/null 2>&1 && break
  sleep 1
  [[ "$i" == "60" ]] && { tail -20 /tmp/k3s-readonly.log; fail "read-only platform did not become ready"; }
done
for method_path in "POST /api/v1/kubernetes/apply" \
  "POST /api/v1/kubernetes/configmaps" \
  "DELETE /api/v1/kubernetes/namespaces/default" \
  "POST /api/v1/kubernetes/secrets/default/nope/reveal"; do
  M="${method_path%% *}"; P="${method_path#* }"
  CODE=$(curl -s -o /tmp/ro.json -w '%{http_code}' -X "$M" "http://127.0.0.1:$RO_PORT$P" \
    -H 'content-type: application/json' -d '{}' 2>/dev/null)
  [[ "$CODE" == "403" ]] || fail "read-only instance must 403 on $M $P, got $CODE: $(cat /tmp/ro.json)"
  grep -q '"code":"KUBE_WRITES_DISABLED"' /tmp/ro.json \
    || fail "wrong envelope on $M $P: $(cat /tmp/ro.json)"
done
# Reads pass the guard (503 here: no need for it to be connected — the point
# is it is NOT 403).
CODE=$(curl -s -o /dev/null -w '%{http_code}' "http://127.0.0.1:$RO_PORT/api/v1/kubernetes/cluster")
[[ "$CODE" == "503" || "$CODE" == "200" ]] || fail "read-only instance must still serve reads, got $CODE"
kill "$RO_PID" 2>/dev/null || true
ok "read-only default: every write is 403 KUBE_WRITES_DISABLED, reads pass"

printf '\n\033[1;32m== M1 e2e PASSED (UI -> API -> Kubernetes -> watch) ==\033[0m\n'
echo "cluster: kind-$CLUSTER_NAME (delete with: kind delete cluster --name $CLUSTER_NAME)"
echo "console: run 'WEB_ROOT=web/dist DATABASE_URL=$DATABASE_URL cargo run -p k3s-platform'"
