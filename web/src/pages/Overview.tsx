import { Link } from "react-router-dom";
import { useCluster, useEvents, useNamespaces, useNodes, useResources } from "../api/hooks";
import { age, podPhase } from "../types";
import { Empty, ErrorBox, Loading, StatusPill } from "../components/Feedback";

export default function Overview() {
  const cluster = useCluster();
  const nodes = useNodes();
  const namespaces = useNamespaces();
  const deployments = useResources("deployments", {}, true);
  const pods = useResources("pods", {}, true);
  const events = useEvents(undefined);

  if (cluster.isLoading) return <Loading />;

  const conn = cluster.data?.connectivity;
  const connected = conn?.state === "connected";
  const readyNodes = (nodes.data?.items ?? []).filter((n) =>
    (n.status?.conditions ?? []).some((c: any) => c.type === "Ready" && c.status === "True"),
  ).length;
  const allPods = pods.data?.items ?? [];
  const runningPods = allPods.filter((p) => podPhase(p) === "Running").length;
  const allDeployments = deployments.data?.items ?? [];
  const healthyDeployments = allDeployments.filter((d) => {
    const want = d.spec?.replicas ?? 1;
    return (d.status?.readyReplicas ?? 0) >= want;
  }).length;

  return (
    <div>
      <h2 style={{ marginTop: 0 }}>集群概览</h2>
      <ErrorBox error={cluster.error} />
      {!connected && (
        <div className="error-box">
          集群当前未连接
          {conn?.state === "disconnected" || conn?.state === "disabled"
            ? `: ${(conn as any).reason}`
            : "…"}
          (后台 watch 会以指数退避自动重连)
        </div>
      )}
      <div className="cards">
        <div className="card">
          <div className="label">Kubernetes 版本</div>
          <div className="value">{cluster.data?.version ?? "-"}</div>
          <div className="sub">
            连接状态: {conn?.state === "connected" ? `已连接 (${(conn as any).platform})` : conn?.state}
          </div>
        </div>
        <div className="card">
          <div className="label">节点</div>
          <div className="value">
            {readyNodes}/{nodes.data?.items.length ?? "-"}
          </div>
          <div className="sub">
            <Link to="/nodes">就绪 / 总数 →</Link>
          </div>
        </div>
        <div className="card">
          <div className="label">命名空间</div>
          <div className="value">{namespaces.data?.items.length ?? "-"}</div>
          <div className="sub">
            <Link to="/namespaces">查看 →</Link>
          </div>
        </div>
        <div className="card">
          <div className="label">Deployments</div>
          <div className="value">
            {healthyDeployments}/{allDeployments.length || "-"}
          </div>
          <div className="sub">
            <Link to="/r/deployments">健康 / 总数 →</Link>
          </div>
        </div>
        <div className="card">
          <div className="label">Pods</div>
          <div className="value">
            {runningPods}/{allPods.length || "-"}
          </div>
          <div className="sub">
            <Link to="/r/pods">Running / 总数 →</Link>
          </div>
        </div>
      </div>

      <div className="panel">
        <h2>最近事件</h2>
        {(events.data?.items ?? []).length === 0 ? (
          <Empty>暂无事件</Empty>
        ) : (
          <table className="data">
            <thead>
              <tr>
                <th>类型</th>
                <th>对象</th>
                <th>原因</th>
                <th>消息</th>
                <th>时间</th>
              </tr>
            </thead>
            <tbody>
              {((events.data?.items ?? []) as any[]).slice(0, 12).map((e) => (
                <tr key={e.metadata.uid}>
                  <td>
                    <StatusPill status={e.type === "Normal" ? "Ready" : "Warning"} /> {e.type}
                  </td>
                  <td className="muted">
                    {e.involvedObject?.kind}/{e.involvedObject?.name}
                  </td>
                  <td>{e.reason}</td>
                  <td style={{ whiteSpace: "normal" }}>{e.message}</td>
                  <td>{age(e.lastTimestamp ?? e.metadata.creationTimestamp)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
