# ADR 0006: 为什么平台不自研调度器

- 状态：已接受（Accepted）
- 日期：2026-07-17

## 背景

reservation 服务包含一个"按 CPU 余量分配集群"的轻量逻辑，外观上与
调度相似。必须明确：它不是、也永远不会演化为一个工作负载调度器。

## 决定

平台**不自研调度器**，理由：

1. **Kubernetes 调度器已是事实标准**：kube-scheduler 覆盖了资源感知、
   亲和/反亲和、污点和容忍、拓扑分布、优先级与抢占等数十年积累的
   语义；重写的成本与正确性风险极高。
2. **双事实来源风险**：自研调度必然要求平台维护一份与 API Server
   同步的容量视图，违反 ADR 0003（Kubernetes API 是唯一事实来源）。
3. **正确的扩展姿势是使用调度框架**：特殊调度需求通过 Kubernetes
   Scheduling Framework 的插件（Reserve/Permit/PreBind 等扩展点）实现，
   由 kube-scheduler 调用，而不是另起炉灶。
4. **reservation 的定位**：它是"逻辑容量账本"extension——为上层任务
   系统提供幂等的容量预扣与释放语义，解决的是"配额/占坑"问题，不是
   "Pod 放到哪个 Node"的问题。它永不驱逐、永不绑定、永不感知 Node。

## 后果

- reservation 保留现有单机数据库事务实现；如需纳管真实集群容量，
  数据来源切换为 Kubernetes API 的聚合视图（见 ADR 0003）。
- 平台路线图中不出现"调度器"条目；调度增强一律走 Scheduling
  Framework 插件。
