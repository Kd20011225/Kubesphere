// Minimal, truthful Kubernetes object typings: only the fields the console
// actually renders. Everything else stays accessible via the index
// signature — the API passes API-server objects through verbatim.

export interface ObjectMeta {
  name: string;
  namespace?: string;
  uid?: string;
  resourceVersion?: string;
  creationTimestamp?: string;
  labels?: Record<string, string>;
  annotations?: Record<string, string>;
  ownerReferences?: Array<{ kind: string; name: string; uid: string }>;
  deletionTimestamp?: string;
}

export interface Condition {
  type: string;
  status: string;
  reason?: string;
  message?: string;
  lastTransitionTime?: string;
}

export interface KubeObject {
  apiVersion?: string;
  kind?: string;
  metadata: ObjectMeta;
  spec?: any;
  status?: any;
  data?: Record<string, any>;
  type?: string;
}

export interface ListEnvelope<T> {
  items: T[];
  continue_token?: string | null;
  remaining_item_count?: number | null;
}

export interface ErrorEnvelope {
  code: string;
  message: string;
  request_id?: string;
}

export interface ClusterStatus {
  connectivity:
    | { state: "connected"; version: string; platform: string }
    | { state: "connecting" }
    | { state: "disconnected"; reason: string }
    | { state: "disabled"; reason: string };
  version?: string | null;
  nodes?: number | null;
  namespaces?: number | null;
}

export interface SecretSummary {
  name: string;
  namespace: string;
  type?: string | null;
  keys: string[];
  immutable: boolean;
  created_at?: string | null;
}

export interface NamespaceDetail {
  namespace: KubeObject;
  usage: {
    pod_count: number;
    pods_running: number;
    cpu_requests_millicores: number;
    memory_requests_bytes: number;
    quotas: KubeObject[];
  };
}

export interface NodeDetail {
  node: KubeObject;
  pods: KubeObject[];
}

export interface ResourceKind {
  /** URL path segment under /api/v1/kubernetes/ */
  path: string;
  /** Display name */
  title: string;
  /** Grouping in the sidebar */
  group: "工作负载" | "网络" | "存储与配置";
  /** Whether objects are namespaced */
  namespaced: boolean;
  /** Columns for the list table */
  columns: Array<{ header: string; render: (obj: KubeObject) => string }>;
}

export function age(iso?: string): string {
  if (!iso) return "-";
  const secs = Math.max(0, (Date.now() - new Date(iso).getTime()) / 1000);
  if (secs < 60) return `${Math.floor(secs)}s`;
  if (secs < 3600) return `${Math.floor(secs / 60)}m`;
  if (secs < 86400) return `${Math.floor(secs / 3600)}h`;
  return `${Math.floor(secs / 86400)}d`;
}

export function podPhase(pod: KubeObject): string {
  if (pod.metadata.deletionTimestamp) return "Terminating";
  return pod.status?.phase ?? "Unknown";
}

export function podReady(pod: KubeObject): string {
  const statuses = pod.status?.containerStatuses ?? [];
  const ready = statuses.filter((s: any) => s.ready).length;
  return `${ready}/${statuses.length}`;
}

export function deploymentReady(d: KubeObject): string {
  const s = d.status ?? {};
  return `${s.readyReplicas ?? 0}/${s.replicas ?? d.spec?.replicas ?? 0}`;
}

export const KINDS: ResourceKind[] = [
  {
    path: "deployments",
    title: "Deployments",
    group: "工作负载",
    namespaced: true,
    columns: [
      { header: "就绪", render: deploymentReady },
      { header: "更新策略", render: (d) => d.spec?.strategy?.type ?? "-" },
      { header: "创建时间", render: (d) => age(d.metadata.creationTimestamp) },
    ],
  },
  {
    path: "statefulsets",
    title: "StatefulSets",
    group: "工作负载",
    namespaced: true,
    columns: [
      { header: "就绪", render: (s) => `${s.status?.readyReplicas ?? 0}/${s.spec?.replicas ?? 0}` },
      { header: "创建时间", render: (s) => age(s.metadata.creationTimestamp) },
    ],
  },
  {
    path: "daemonsets",
    title: "DaemonSets",
    group: "工作负载",
    namespaced: true,
    columns: [
      { header: "就绪", render: (d) => `${d.status?.numberReady ?? 0}/${d.status?.desiredNumberScheduled ?? 0}` },
      { header: "创建时间", render: (d) => age(d.metadata.creationTimestamp) },
    ],
  },
  {
    path: "pods",
    title: "Pods",
    group: "工作负载",
    namespaced: true,
    columns: [
      { header: "就绪", render: podReady },
      { header: "状态", render: podPhase },
      { header: "节点", render: (p) => p.spec?.nodeName ?? "-" },
      { header: "创建时间", render: (p) => age(p.metadata.creationTimestamp) },
    ],
  },
  {
    path: "jobs",
    title: "Jobs",
    group: "工作负载",
    namespaced: true,
    columns: [
      { header: "完成", render: (j) => `${j.status?.succeeded ?? 0}/${j.spec?.completions ?? 1}` },
      { header: "创建时间", render: (j) => age(j.metadata.creationTimestamp) },
    ],
  },
  {
    path: "cronjobs",
    title: "CronJobs",
    group: "工作负载",
    namespaced: true,
    columns: [
      { header: "调度", render: (c) => c.spec?.schedule ?? "-" },
      { header: "暂停", render: (c) => (c.spec?.suspend ? "是" : "否") },
      { header: "创建时间", render: (c) => age(c.metadata.creationTimestamp) },
    ],
  },
  {
    path: "services",
    title: "Services",
    group: "网络",
    namespaced: true,
    columns: [
      { header: "类型", render: (s) => s.spec?.type ?? "-" },
      { header: "ClusterIP", render: (s) => s.spec?.clusterIP ?? "-" },
      {
        header: "端口",
        render: (s) =>
          (s.spec?.ports ?? [])
            .map((p: any) => `${p.port}${p.nodePort ? `→${p.nodePort}` : ""}/${p.protocol ?? "TCP"}`)
            .join(", ") || "-",
      },
      { header: "创建时间", render: (s) => age(s.metadata.creationTimestamp) },
    ],
  },
  {
    path: "ingresses",
    title: "Ingresses",
    group: "网络",
    namespaced: true,
    columns: [
      { header: "Class", render: (i) => i.spec?.ingressClassName ?? "-" },
      {
        header: "Hosts",
        render: (i) => (i.spec?.rules ?? []).map((r: any) => r.host ?? "*").join(", ") || "-",
      },
      { header: "创建时间", render: (i) => age(i.metadata.creationTimestamp) },
    ],
  },
  {
    path: "configmaps",
    title: "ConfigMaps",
    group: "存储与配置",
    namespaced: true,
    columns: [
      { header: "键数", render: (c) => String(Object.keys(c.data ?? {}).length) },
      { header: "创建时间", render: (c) => age(c.metadata.creationTimestamp) },
    ],
  },
  {
    path: "persistentvolumeclaims",
    title: "PVCs",
    group: "存储与配置",
    namespaced: true,
    columns: [
      { header: "状态", render: (p) => p.status?.phase ?? "-" },
      { header: "容量", render: (p) => p.status?.capacity?.storage ?? p.spec?.resources?.requests?.storage ?? "-" },
      { header: "创建时间", render: (p) => age(p.metadata.creationTimestamp) },
    ],
  },
];
