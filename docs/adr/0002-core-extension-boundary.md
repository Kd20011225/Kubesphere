# ADR 0002: Core / Extension 边界

- 状态：已接受（Accepted）
- 日期：2026-07-17

## 背景

KubeSphere 4.x 把系统拆成一个极薄的 core 与一组可插拔的 extensions，
通过扩展点（API 注册、UI 扩展、CRD）组合成功能整体。我们需要一份对应
到本仓库代码结构（Rust workspace）的边界定义。

## 决定

### platform-core 拥有

- HTTP 服务器骨架：路由组装、中间件栈（request id、tracing、timeout、
  body limit、CORS、限流）、优雅停机。
- 探针与可观测性：`/livez`、`/readyz`、`/metrics`。
- OpenAPI 规范的聚合与导出。
- 平台数据的 PostgreSQL schema（用户、租户、接入配置、审计索引、扩展
  元数据——M0 阶段仅预留命名空间，不建表）。
- 对 Kubernetes API 的访问通道（后续里程碑接入 `kube` client）。
- 旧版 API 的兼容/迁移层（见 ADR 0005）。

### extension（本仓库内为 reservation）拥有

- 自己的领域模型、业务规则、事务边界与数据库表。
- 自己的 handler / service / repository 分层。
- 通过"向 core 注册路由"的方式接入平台，而不是被 core 反向依赖。

### 依赖方向

```
platform-common  <-  platform-core  <-  reservation (extension)
                       ^                  |
                       +---- 根 binary 组装二者 ----+
```

- extension 可以依赖 core 与 common；**core 不得依赖任何 extension**。
- extension 之间不得互相依赖；跨域协作通过 core 定义的 SPI 或事件完成
  （后续里程碑）。
- extension 的数据库表必须带自己的 schema 前缀（如 `reservation_`）或
  独立 migration 目录，禁止修改 core 的表。

## 后果

- core 可以编译为不含任何业务的空壳并独立部署。
- 删除一个 extension 只需移除 crate 与路由注册，core 不受影响。
- 当前 monorepo 内以 crate 边界模拟进程边界；未来拆分独立服务时，crate
  依赖方向保证了拆分的可行性。
