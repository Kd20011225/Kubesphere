# ADR 0004: 同步与一致性模型

- 状态：已接受（Accepted）
- 日期：2026-07-17

## 背景

平台同时面对两种存储（Kubernetes API Server 与 PostgreSQL）以及将来多
个 extension，需要一份统一的一致性模型说明，避免各模块各自发明语义。

## 决定

### PostgreSQL 内：单事务强一致

- 一次业务写入涉及的**同一数据库内的多步变更必须在同一事务中完成**，
  不允许部分写入（reservation 的"插入预留 + 扣减 CPU"即范例）。
- 并发安全靠数据库原语（行级锁、唯一约束、条件 UPDATE、CHECK 约束），
  不靠应用层互斥锁。

### 跨 PostgreSQL 与 Kubernetes API：最终一致，不追求分布式事务

- 对 Kubernetes 资源的写：直达 API Server，成功后只在 PostgreSQL 记录
  索引/审计投影；投影失败不回流回滚 Kubernetes 操作，而是记录待补偿
  事项（后续里程碑实现重试/对账任务）。
- 读路径：Kubernetes 数据以 API Server 为准；平台缓存（若有）只做
  只读加速，并显式标注可能滞后。

### 幂等语义（对外 API 契约）

- 所有可安全重试的创建类接口必须接受幂等键（reservation 使用
  `request_id`）。
- 相同幂等键 + 相同请求体：返回首次创建的结果，副作用恰好发生一次。
- 相同幂等键 + **不同**请求体：**409 `IDEMPOTENCY_CONFLICT`**——
  客户端键复用是错误，必须显式失败，而不是静默返回旧资源。
- 该语义写入 OpenAPI 规范，作为平台统一约定。

### extension 之间

- 不共享数据库表，不做跨库事务；需要协同时通过显式 API 调用 + 上述
  最终一致模型完成。

## 后果

- reservation 现有的"单事务 + 条件 UPDATE + ON CONFLICT"实现与本模型
  完全一致，无需修改。
- 新增"幂等冲突 409"是本模型对 reservation 的唯一行为增量。
