# K3s Platform（M1：单集群 Kubernetes 管理平台 MVP）

一个以 KubeSphere 4.x「core + extensions」思路构建的 Kubernetes 管理平台。
当前包含：

- **platform-core**：HTTP 骨架（路由、中间件栈、探针、metrics、OpenAPI、优雅停机）
  + **Kubernetes 访问通道**（in-cluster / kubeconfig 自动接入，watch 监控连通性）。
- **platform-common**：统一错误 envelope、配置、分页契约、资源 metadata、幂等语义。
- **kubernetes（extension，M1）**：单集群管理 API——节点、命名空间、工作负载、
  网络、存储配置的列表/详情/CRUD，YAML server-side apply，Pod 日志与事件，
  Secret 值守读取。写操作直达 API Server。
- **reservation（extension）**：CPU 逻辑容量账本（幂等创建/释放、并发不超卖）。
- **web/（M1）**：React + TypeScript + Vite + TanStack Query 控制台，由平台
  二进制直接托管（`WEB_ROOT`）。

> 数据所有权（详见 [docs/adr/0003](docs/adr/0003-data-ownership.md)）：
> **Kubernetes API 是 Kubernetes 资源的唯一事实来源**；PostgreSQL 只保存用户、
> 租户、接入配置、审计索引、扩展元数据以及 extension 的私有业务数据。
> reservation 的表属于 extension 私产，不是平台核心资源模型。

## 技术栈

Rust stable · Axum 0.8 · Tokio · SQLx 0.8（PostgreSQL）· kube-rs 4 / k8s-openapi ·
tower-http · metrics + metrics-exporter-prometheus · utoipa（OpenAPI）· tracing ·
React 19 + TypeScript + Vite + TanStack Query

## 仓库结构

```
crates/
├── platform-common/   # 错误 envelope / 配置 / 分页 / metadata / 幂等语义
├── platform-core/     # HTTP 骨架 + Kubernetes 访问通道（kube_channel）+ 静态控制台托管
├── kubernetes/        # extension：单集群管理 API（M1）
├── reservation/       # extension：领域 + handler/service/repository + migrations
└── k3s-platform/      # 根 binary：组装 core + extensions（唯一知道扩展清单的地方）
web/                   # 控制台（React + TS + Vite + TanStack Query）
docs/adr/              # 架构决策记录（平台边界、core/extension、数据所有权…）
docs/screenshots/m1/   # 控制台桌面/移动视口截图
api/openapi.json       # 提交的 OpenAPI 规范（CI 校验与代码一致）
deploy/helm/k3s-platform/  # Helm chart（含 API Server 只读 RBAC）
deploy/e2e/            # kind e2e 测试工作负载
scripts/e2e-kind.sh    # 一条命令的 kind 端到端验证
.github/workflows/     # CI：fmt/clippy/test/OpenAPI/audit/docker/helm/SBOM/frontend/e2e
```

依赖方向：`platform-common ← platform-core ← kubernetes / reservation ← k3s-platform`，
**core 不依赖任何 extension**（ADR 0002）；Kubernetes 对象是 API Server 的事实，
平台不把它们复制进 PostgreSQL（ADR 0003）。

## 一条命令的 kind 端到端环境（M1）

前置：Docker、kind、kubectl、Rust、Node。

```bash
scripts/e2e-kind.sh
```

脚本会：创建（或复用）kind 集群 → 安装测试工作负载 → 启动本地 PostgreSQL
（独立端口 54329，不与开发库冲突）→ 构建控制台与平台二进制 → 启动平台
（API + 控制台同在 http://127.0.0.1:8080，e2e 期间显式 `KUBE_WRITES_ENABLED=true`）
→ 验证完整链路：curl 创建 Deployment+Service → rollout → Pod/事件/日志 →
更新镜像 → 回滚 → 删除 → Secret 守卫 → 409 乐观并发 → dry-run →
kind 集成测试 → **Playwright 真实 UI 全流程**（创建/rollout/日志/更新/回滚/删除）
→ 控制台冒烟 → **只读默认回归**（无 `KUBE_WRITES_ENABLED` 的实例对所有写返回 403）。
`scripts/e2e-kind.sh --teardown` 会额外删除 kind 集群。

网络受限环境下，`E2E_REGISTRY_MIRROR`（默认 docker.m.daocloud.io）为 kind
节点配置 containerd mirror；`E2E_REGISTRY_MIRROR=""` 可关闭。

## 本地启动

前置：Rust stable、Docker（用于本地 PostgreSQL）。

```bash
# 1. 启动一个本地 PostgreSQL（任意方式均可）
docker run -d --name task-reservation-pg \
  -e POSTGRES_PASSWORD=postgres -e POSTGRES_DB=task_reservation \
  -p 5432:5432 postgres:16-alpine

# 2. 配置（.env 为本地专用，已被 git 忽略）
cp .env.example .env   # 按需修改 DATABASE_URL

# 3. 常用命令
cargo fmt --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test            # 需要 DATABASE_URL（环境变量或 .env）指向可建库的 PG
cargo run             # 启动时自动执行 migrations，监听 :8080
```

环境变量（全部见 `.env.example`）：

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `DATABASE_URL` | （必填） | PostgreSQL 连接串 |
| `BIND_ADDR` | `0.0.0.0:8080` | 监听地址 |
| `DB_MAX_CONNECTIONS` | `10` | 连接池大小 |
| `REQUEST_TIMEOUT_MS` | `30000` | 单请求超时（超时返回 503 `TIMEOUT`） |
| `BODY_LIMIT_BYTES` | `1048576` | 请求体上限（超限返回 413 `PAYLOAD_TOO_LARGE`） |
| `RATE_LIMIT_PER_SECOND` | `100` | 每源 IP 固定窗口限流（超限返回 429 `RATE_LIMITED`） |
| `RATE_LIMIT_WINDOW_SECS` | `1` | 限流固定窗口长度（秒，最小 1） |
| `CORS_ALLOWED_ORIGINS` | 空（禁用） | 逗号分隔 CORS 白名单 |
| `WEB_ROOT` | 空（API-only） | 控制台静态目录（如 `web/dist`），设置后由平台二进制托管 UI |
| `KUBE_WRITES_ENABLED` | `false`（**只读默认**） | 是否允许写操作（create/update/delete/apply/secret reveal）。无认证（ADR 0005）期间默认只读，写操作返回 403 `KUBE_WRITES_DISABLED`；仅在本地开发或认证+受限 ingress 之后显式开启。Helm chart 的单一 `kubeWritesEnabled` 开关同时驱动此环境变量与 writer RBAC |
| `KUBECONFIG` | `~/.kube/config` | 开发环境集群接入（集群内自动使用 ServiceAccount） |
| `RUST_LOG` / `LOG_FORMAT` | `info` / 文本 | 日志过滤 / `json` 结构化输出 |

## API 一览（M1：kubernetes extension）

所有 Kubernetes 读写直达 API Server（ADR 0003）；Kubernetes `Status` 错误映射为
稳定错误模型：400 `K8S_INVALID`、403 `K8S_FORBIDDEN`、404 `K8S_NOT_FOUND`、
409 `K8S_CONFLICT`（含乐观并发）、429 `K8S_THROTTLED`、5xx/传输错误 502
`K8S_UPSTREAM_ERROR`、无集群通道 503 `CLUSTER_DISCONNECTED`。

> **只读默认**：无认证期间（ADR 0005），`KUBE_WRITES_ENABLED` 默认关闭，所有写
> 方法（POST/PUT/PATCH/DELETE、apply、secret reveal）返回 403
> `KUBE_WRITES_DISABLED`，Helm chart 默认也只绑定只读 ClusterRole。开启写操作
> 必须显式设置 `kubeWritesEnabled=true`（Helm chart 的单一开关，同时驱动
> writer RBAC 与 `KUBE_WRITES_ENABLED` 环境变量，二者不会漂移）。

列表统一支持 `namespace` / `label_selector` / `field_selector` / `limit` /
`continue`（API Server 原生分页）；所有写接口支持 `?dry_run=All`；
`PUT`（replace）必须携带 `metadata.resourceVersion`，过期即 409。OpenAPI 规范
覆盖全部 37 条路径，并由 CI 中的 **路由 ↔ 规范双向覆盖测试**
（`crates/kubernetes/tests/openapi_coverage.rs`）守护——每条真实路由都有文档，
文档里的每条路径都真实存在。

`/apply` 多文档语义：先严格解析全部文档（任一畸形 → 整请求 400，绝不部分落盘），
再对全部文档做一次 `dry_run=All` 校验（任一不合法 → 整请求失败、零落盘），
最后才按序真实 apply（此阶段非事务：中途失败会明确指出第几个文档失败、并提示
前面可能已落盘）。Secret 写路径（POST/PUT/PATCH/DELETE）只回 metadata-only
`SecretSummary`，**唯一读取 value 的路径是审计过的 `/reveal`**。

| 端点 | 说明 |
| --- | --- |
| `GET /api/v1/kubernetes/cluster` | 连通状态（watch 监控）、版本、节点/命名空间计数 |
| `GET /api/v1/kubernetes/nodes[/{name}]` | 节点列表/详情（容量、conditions、taints、labels、在节点上的 Pod） |
| `GET/POST /api/v1/kubernetes/namespaces`，`GET/DELETE .../{name}` | 命名空间；详情含资源用量视图（实时聚合 Pod requests/limits 与 ResourceQuota） |
| `GET/POST /api/v1/kubernetes/{deployments,statefulsets,daemonsets,jobs,cronjobs,services,ingresses,configmaps,persistentvolumeclaims}` + `GET/PUT/PATCH/DELETE .../{ns}/{name}` |  typed CRUD |
| `GET/DELETE /api/v1/kubernetes/pods[/{ns}/{name}]` | Pod 列表/详情/删除 |
| `GET /api/v1/kubernetes/pods/{ns}/{name}/log` | Pod 日志（container/tail_lines/previous/timestamps） |
| `GET /api/v1/kubernetes/events` | 事件（`involved_object=` 快捷过滤） |
| `POST /api/v1/kubernetes/apply` | 多文档 YAML server-side apply（幂等写路径，field manager `k3s-platform`） |
| `PATCH /api/v1/kubernetes/deployments/{ns}/{name}/image` | 更新镜像（strategic-merge） |
| `POST /api/v1/kubernetes/deployments/{ns}/{name}/rollback` | 回滚到上一 ReplicaSet 修订（等同 `kubectl rollout undo`） |
| `GET /api/v1/kubernetes/secrets[/{ns}/{name}]` | **只返回 key 列表，永不回显 value** |
| `POST /api/v1/kubernetes/secrets/{ns}/{name}/reveal` | 显式读取：`SelfSubjectAccessReview` 权限检查 + `platform_audit` 审计事件（拒绝同样留痕） |

平台写操作的重试边界：仅幂等读（GET/list）在传输错误/429/5xx 时做有界
指数退避重试（3 次）；写不重试——幂等写走 server-side apply。
平台对 API Server 的连通性由 core 的 watcher 监控（resourceVersion 过期
自动 relist、错误退避重连），状态即 `/kubernetes/cluster` 的 `connectivity`。

## API 一览（平台约定与 reservation extension）

平台约定：统一错误 envelope `{code, message, request_id?}`；时间一律
RFC 3339 UTC；列表分页 `?page=&page_size=`；创建类接口幂等——**同幂等键 +
同请求体重放返回原资源，同幂等键 + 不同请求体返回 409
`IDEMPOTENCY_CONFLICT`**（ADR 0004）。

| 端点 | 说明 |
| --- | --- |
| `POST /api/v1/clusters` | 创建集群（reservation extension） |
| `GET /api/v1/clusters/{id}` | 查询集群（含 available_cpu） |
| `POST /api/v1/reservations` | 幂等创建预留 |
| `POST /api/v1/reservations/{id}/release` | 幂等释放 |
| `GET /livez` / `GET /readyz` | 存活 / 就绪探针（readyz 真实执行 `SELECT 1`） |
| `GET /metrics` | Prometheus 文本格式（HTTP 计数/延迟 + 连接池 gauge） |
| `GET /api-docs/openapi.json` | OpenAPI 规范 |

**旧 API 兼容**：未加版本前缀的旧路径（`/clusters`、`/reservations`…）继续可用，
响应带 `Deprecation: true` 头；新客户端请一律使用 `/api/v1`。

每个请求都有 `x-request-id`：客户端提供则透传，缺失则服务端生成 UUID，
非法值会被替换（不回显），并进入结构化日志。

示例：

```bash
curl -X POST localhost:8080/api/v1/clusters \
  -H 'content-type: application/json' \
  -d '{"name":"cluster-a","total_cpu":32}'

curl -X POST localhost:8080/api/v1/reservations \
  -H 'content-type: application/json' \
  -d '{"request_id":"req-001","task_id":"task-001","cluster_id":"<id>","cpu":4}'

curl localhost:8080/readyz && curl localhost:8080/metrics
```

## Docker

```bash
docker build -t k3s-platform:0.1.0 .
docker run --rm -e DATABASE_URL=postgres://postgres:postgres@host.docker.internal:5432/task_reservation \
  -p 8080:8080 k3s-platform:0.1.0
```

镜像为多阶段构建，运行时以**非 root 用户（uid 10001）**运行，
migrations 已编译进二进制，启动自动执行。

## Helm / Kubernetes 部署

```bash
helm lint deploy/helm/k3s-platform
helm template deploy/helm/k3s-platform

# 推荐：Secret 由外部设施管理（External Secrets / Sealed Secrets…）
kubectl create secret generic k3s-platform-db --from-literal=DATABASE_URL=...
helm install k3s deploy/helm/k3s-platform \
  --set secret.existingSecret=k3s-platform-db \
  --set image.repository=<registry>/k3s-platform --set image.tag=0.1.0
```

chart 包含：Deployment（非 root、只读根文件系统、drop ALL capabilities、
resources requests/limits、readiness/liveness 探针）、Service、ConfigMap、
ServiceAccount、PodDisruptionBudget、NetworkPolicy（默认拒绝全部 ingress、
egress 限制为 DNS/5432/443）。**默认 values 不渲染任何 Secret**，且只绑定
**只读 ClusterRole**（`kubeWritesEnabled=true` 才追加 writer 角色 + 绑定）。

## 并发安全方案（reservation extension）

核心是把「检查 + 扣减」下沉为单条原子 SQL，消除应用层先读后写的竞态：

1. **防超卖**：单条条件 UPDATE
   `SET reserved_cpu = reserved_cpu + $2 WHERE id=$1 AND enabled AND healthy
   AND NOT draining AND reserved_cpu + $2 <= total_cpu` —— PG 行级锁串行化
   并发更新，另有 `CHECK (0 <= reserved_cpu <= total_cpu)` 双保险。
2. **幂等创建**：`request_id` 唯一约束 + `INSERT ... ON CONFLICT DO NOTHING`；
   冲突时读取原行，**请求体一致则重放，不一致则 409 `IDEMPOTENCY_CONFLICT`**。
3. **事务原子性**：「插入预留 + 扣减 CPU」同事务，失败整体回滚。
4. **幂等释放**：`UPDATE ... SET status='released' WHERE id=$1 AND
   status='active'` 是唯一状态转换点，CPU 恰好归还一次。

## 故障排查

| 症状 | 排查 |
| --- | --- |
| Pod 一直 NotReady | `GET /readyz` 失败多为数据库不可达：检查 `DATABASE_URL`、NetworkPolicy egress 5432、Secret 是否存在 |
| 启动即退出 | 日志中 `missing required environment variable: DATABASE_URL` → Secret 未配置或 key 名错误 |
| 大量 429 | `RATE_LIMIT_PER_SECOND` 过低或客户端未带真实源 IP（限流按源 IP） |
| 大量 503 TIMEOUT | 下游数据库慢；先看 `platform_db_pool_*` 指标与 PG 负载 |
| 413 | 请求体超过 `BODY_LIMIT_BYTES` |
| 409 IDEMPOTENCY_CONFLICT | 客户端复用了幂等键但请求体不同——这是客户端 bug，需换新键 |
| metrics 无数据 | 指标按请求懒生成，先产生流量再抓取；连接池 gauge 每 15s 刷新 |

关键指标：`platform_http_requests_total`、`platform_http_request_duration_seconds`
（method/route 模板/status 标签，基数受控）、`platform_db_pool_connections`、
`platform_db_pool_idle_connections`。

## CI

`.github/workflows/ci.yaml`：fmt、严格 clippy、全量测试（PostgreSQL **服务容器**，
不依赖开发者机器）、OpenAPI 规范 diff 校验、**路由↔规范双向覆盖测试**、
cargo-audit 漏洞扫描、镜像构建（验证非 root）+ **Trivy 镜像扫描**（HIGH/CRITICAL）、
helm lint/template（校验默认渲染无 Secret、**默认只读 RBAC 无写动词**、
`kubeWritesEnabled=true` 才出 writer 角色）、CycloneDX Rust SBOM、
前端 typecheck + build + **npm audit** + **前端 CycloneDX SBOM**、
kind 端到端（curl 全链路 + **Playwright 真实 UI 全流程** + 只读默认回归 18 步）。

## 已知限制（M1 之后）

- **认证鉴权未实现**（ADR 0005 方向已定：OIDC + argon2 + jsonwebtoken）。
  - 因此平台**默认以只读模式运行**（`KUBE_WRITES_ENABLED=false`）：所有写操作
    返回 403 `KUBE_WRITES_DISABLED`，Helm chart 默认也只绑定只读 ClusterRole；
    开启写操作需显式配置（生产应叠加认证 + 受限 ingress）。
  - Secret reveal 的 `SelfSubjectAccessReview` 目前评估的是**平台自身身份**；
    用户认证落地后同一检查将带用户 impersonation，审计事件也会增加用户主体。
- **单集群**：接入配置即 in-cluster / 当前 kubeconfig context，无多集群纳管。
- 审计事件目前是结构化日志（`platform_audit` target），尚未落 PostgreSQL
  审计索引（ADR 0001 预留）。
- 资源用量视图聚合自 Pod spec requests/limits（真实数据），未接 metrics-server
  的实际使用率。
- 平台数据表（用户/租户/审计/扩展元数据）仍未建表。
- 限流为进程内固定窗口，多副本时不全局精确。
- `/apply` 真实 apply 阶段非事务（中途失败会明确报第几个文档失败、提示前面
  可能已落盘）；若需强一致，应按文档逐个调用。
- legacy 未加前缀路由仅作迁移期兼容，后续大版本移除。
