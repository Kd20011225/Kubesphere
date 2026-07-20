# ADR 0003: 数据所有权 —— Kubernetes API vs PostgreSQL

- 状态：已接受（Accepted）
- 日期：2026-07-17

## 背景

管理平台最常见的架构错误是"双事实来源"：把 Kubernetes 资源复制进自己的
数据库，然后两边都写，最终无法收敛。本 ADR 明确每类数据的唯一事实来源
（source of truth）。

## 决定

### Kubernetes API 是唯一事实来源的数据

- 一切 Kubernetes 资源：Namespace、Deployment、Pod、Service、
  ConfigMap/Secret、CRD 及其实例、Node 等。
- 一切"集群运行态"信息：容量、就绪状态、事件。
- 查询走 Kubernetes API（可配 informer/cache 做只读加速，缓存永不回写）。

### PostgreSQL 拥有（平台数据）

- 用户、组、角色、权限绑定（平台侧授权决策的持久化）。
- 租户抽象（workspace）及其与 Kubernetes Namespace 的映射索引。
- 集群接入配置的元数据（集群标识、API Server 地址、凭据引用）。
- 审计索引（who/when/what 的可检索投影）。
- 扩展元数据（安装了哪些扩展、版本、配置）。
- **extension 的私有业务数据**——前提是这类数据不是 Kubernetes 资源。
  reservation 的 clusters/reservations 表即属此类：它是 reservation
  extension 自己的账本，不是 Kubernetes 资源的事实来源。

### 禁止事项

- 禁止在 PostgreSQL 中保存 Kubernetes 资源的可写副本。
- 禁止把 reservation 的表当作平台核心资源模型复用；它是 extension 私产。
- 禁止"先写 PG 再同步 K8s"的双写路径；对 Kubernetes 资源的写操作必须
  直达 API Server。

## 回答验收问题

- **哪些数据属于 Kubernetes**：一切 Kubernetes 资源与集群运行态。
- **哪些数据属于 PostgreSQL**：用户、租户、接入配置、审计索引、扩展
  元数据，以及 extension 的私有业务账本。
- **reservation 在平台中的位置**：一个 extension/service，其数据是
  PostgreSQL 中的私有账本，与平台核心模型隔离；未来若需要纳管真实
  Kubernetes 集群容量，应改为操作/聚合 Kubernetes API 数据，而不是把
  K8s 容量复制进本表。

## 后果

- 故障域清晰：PostgreSQL 宕机不影响 Kubernetes 资源的正确性，只影响
  平台数据与 extension 账本。
- reservation 当前实现保持不变是**符合本 ADR 的**：它不冒充 Kubernetes
  数据，只是一个独立的 CPU 账本服务。
