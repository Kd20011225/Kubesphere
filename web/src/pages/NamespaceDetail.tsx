import { Link, useParams } from "react-router-dom";
import { useNamespace, useResources } from "../api/hooks";
import { deploymentReady } from "../types";
import { Empty, ErrorBox, Loading, StatusPill } from "../components/Feedback";

function formatBytes(bytes: number): string {
  if (bytes >= 1 << 30) return `${(bytes / (1 << 30)).toFixed(1)} GiB`;
  if (bytes >= 1 << 20) return `${(bytes / (1 << 20)).toFixed(0)} MiB`;
  return `${bytes} B`;
}

export default function NamespaceDetail() {
  const { name } = useParams<{ name: string }>();
  const query = useNamespace(name!);
  const workloads = useResources("deployments", { namespace: name });

  if (query.isLoading) return <Loading />;
  if (query.isError) return <ErrorBox error={query.error} />;
  const { namespace, usage } = query.data!;

  return (
    <div>
      <h2 style={{ marginTop: 0 }}>
        命名空间 / {namespace.metadata.name}{" "}
        <StatusPill status={namespace.status?.phase ?? "Unknown"} />
      </h2>

      <div className="cards">
        <div className="card">
          <div className="label">Pods</div>
          <div className="value">
            {usage.pods_running}/{usage.pod_count}
          </div>
          <div className="sub">Running / 总数</div>
        </div>
        <div className="card">
          <div className="label">CPU 请求合计</div>
          <div className="value">{usage.cpu_requests_millicores}m</div>
          <div className="sub">来自 Pod spec(实时聚合,非 metrics)</div>
        </div>
        <div className="card">
          <div className="label">内存请求合计</div>
          <div className="value">{formatBytes(usage.memory_requests_bytes)}</div>
          <div className="sub">来自 Pod spec(实时聚合,非 metrics)</div>
        </div>
      </div>

      {usage.quotas.length > 0 && (
        <div className="panel">
          <h2>ResourceQuota</h2>
          <table className="data">
            <thead>
              <tr>
                <th>名称</th>
                <th>硬限制</th>
                <th>已用</th>
              </tr>
            </thead>
            <tbody>
              {usage.quotas.map((q) => (
                <tr key={q.metadata.uid}>
                  <td>{q.metadata.name}</td>
                  <td>
                    {Object.entries(q.status?.hard ?? {})
                      .map(([k, v]) => `${k}=${v}`)
                      .join(", ")}
                  </td>
                  <td>
                    {Object.entries(q.status?.used ?? {})
                      .map(([k, v]) => `${k}=${v}`)
                      .join(", ")}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      <div className="panel">
        <h2>Deployments</h2>
        {(workloads.data?.items ?? []).length === 0 ? (
          <Empty>
            此命名空间没有 Deployment —{" "}
            <Link to={`/r/deployments?ns=${name}`}>查看全部</Link>
          </Empty>
        ) : (
          <table className="data">
            <thead>
              <tr>
                <th>名称</th>
                <th>就绪</th>
              </tr>
            </thead>
            <tbody>
              {(workloads.data?.items ?? []).map((d) => (
                <tr key={d.metadata.uid}>
                  <td>
                    <Link to={`/r/deployments/${name}/${d.metadata.name}`}>
                      {d.metadata.name}
                    </Link>
                  </td>
                  <td>{deploymentReady(d)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
