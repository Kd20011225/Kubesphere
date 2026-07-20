# ADR 0001: 平台边界（Platform Boundary）

- 状态：已接受（Accepted）
- 日期：2026-07-17

## 背景

本仓库从一个单体 CPU reservation 微服务演进为一个 Kubernetes 管理平台
（思路参考 KubeSphere 4.x 的 core + extensions 架构）。在写下第一行平台
代码之前，必须明确"平台做什么、不做什么"，避免把 reservation 这类具体
业务模型沉淀进平台核心，导致核心模型被单一业务绑架。

## 决定

平台（platform）的职责边界限定为：

1. **身份与租户**：用户、组、角色、租户（workspace/namespace 抽象）及
   其生命周期。
2. **接入配置**：被纳管 Kubernetes 集群的连接配置（kubeconfig 引用、
   凭据索引——凭据本体存放于 Secret 管理设施，不内嵌于业务表）。
3. **扩展（extension）治理**：扩展的注册、启停、版本与元数据。
4. **审计索引**：平台级操作审计的索引与查询（审计事件本体可外置）。
5. **平台 API 骨架**：统一的路由版本前缀、错误 envelope、鉴权中间件、
   OpenAPI 规范、探针与指标。

平台**不做**：

- 不复制、不缓存 Kubernetes 资源模型（见 ADR 0002）。
- 不自研调度器、不实现控制面循环（见 ADR 0006）。
- 不承载任何具体业务领域的资源模型——业务领域一律以 extension/
  service 形式接入（reservation 即第一个例子，见 ADR 0003）。

## 后果

- 平台核心可以独立发布、独立扩缩容；业务域故障不扩散到核心。
- 新增业务域只需新增 extension，不需要修改核心的资源模型与数据库
  schema。
- 代价：跨域查询需要显式的服务间调用，不能靠 JOIN 解决。
