# K3s Platform（M0：平台核心基线）

一个以 KubeSphere 4.x「core + extensions」思路构建的 Kubernetes 管理平台的
**核心基线**（M0）。当前包含：

- **platform-core**：HTTP 骨架（路由、中间件栈、探针、metrics、OpenAPI、优雅停机）。
- **platform-common**：统一错误 envelope、配置、分页契约、资源 metadata、幂等语义。
- **reservation（extension）**：CPU 逻辑容量账本（幂等创建/释放、并发不超卖），
  作为第一个平台 extension 存在，与平台核心模型完全隔离。

> 数据所有权（详见 [docs/adr/0003](docs/adr/0003-data-ownership.md)）：
> **Kubernetes API 是 Kubernetes 资源的唯一事实来源**；PostgreSQL 只保存用户、
> 租户、接入配置、审计索引、扩展元数据以及 extension 的私有业务数据。
> reservation 的表属于 extension 私产，不是平台核心资源模型。

## 技术栈

Rust stable · Axum 0.8 · Tokio · SQLx 0.8（PostgreSQL）· tower-http ·
metrics + metrics-exporter-prometheus · utoipa（OpenAPI）· tracing

## 仓库结构

```
crates/
├── platform-common/   # 错误 envelope / 配置 / 分页 / metadata / 幂等语义
├── platform-core/     # HTTP 骨架：中间件、探针、metrics、OpenAPI 聚合、serve
├── reservation/       # extension：领域 + handler/service/repository + migrations
└── k3s-platform/      # 根 binary：组装 core + extensions（唯一知道扩展清单的地方）
docs/adr/              # 架构决策记录（平台边界、core/extension、数据所有权…）
api/openapi.json       # 提交的 OpenAPI 规范（CI 校验与代码一致）
deploy/helm/k3s-platform/  # Helm chart
.github/workflows/     # CI：fmt/clippy/test/OpenAPI/audit/docker/helm/SBOM
```

依赖方向：`platform-common ← platform-core ← reservation ← k3s-platform`，
**core 不依赖任何 extension**（ADR 0002）。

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
| `RUST_LOG` / `LOG_FORMAT` | `info` / 文本 | 日志过滤 / `json` 结构化输出 |

## API 一览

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
ServiceAccount、PodDisruptionBudget、NetworkPolicy（egress 限制为
DNS/5432/443）。**默认 values 不渲染任何 Secret**；仅当显式传入
`secret.databaseUrl` 时才由 chart 渲染（模式选择见 values.yaml 注释）。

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
不依赖开发者机器）、OpenAPI 规范 diff 校验、cargo-audit 漏洞扫描、
镜像构建（并验证非 root）、helm lint/template（校验默认渲染无 Secret）、
CycloneDX SBOM 产物。

## 已知限制（M0 之后）

- 平台数据表（用户/租户/审计/扩展元数据）M0 仅占位，未建表。
- 认证鉴权未实现，方向已定（ADR 0005：OIDC + argon2 + jsonwebtoken，不自研）。
- 集群的启用/禁用/健康/draining 暂无管理 API（测试中直接写库模拟）。
- 限流为进程内固定窗口，多副本时不全局精确（后续可换 Redis 方案）。
- legacy 未加前缀路由仅作迁移期兼容，后续大版本移除。
