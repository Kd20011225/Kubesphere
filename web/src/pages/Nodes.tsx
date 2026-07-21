import { useNavigate } from "react-router-dom";
import { useNodes } from "../api/hooks";
import { age, type KubeObject } from "../types";
import { Empty, ErrorBox, Loading, StatusPill } from "../components/Feedback";

export function nodeReady(node: KubeObject): string {
  const cond = (node.status?.conditions ?? []).find((c: any) => c.type === "Ready");
  return cond?.status === "True" ? "Ready" : "NotReady";
}

export default function Nodes() {
  const query = useNodes();
  const navigate = useNavigate();
  if (query.isLoading) return <Loading />;
  const items = query.data?.items ?? [];
  return (
    <div>
      <h2 style={{ marginTop: 0 }}>节点</h2>
      <ErrorBox error={query.error} />
      {items.length === 0 ? (
        <Empty>没有节点</Empty>
      ) : (
        <div className="panel" style={{ padding: 0, overflowX: "auto" }}>
          <table className="data">
            <thead>
              <tr>
                <th>名称</th>
                <th>状态</th>
                <th>角色</th>
                <th>Kubelet</th>
                <th>容器运行时</th>
                <th>CPU</th>
                <th>内存</th>
                <th>创建时间</th>
              </tr>
            </thead>
            <tbody>
              {items.map((node) => (
                <tr
                  key={node.metadata.uid}
                  style={{ cursor: "pointer" }}
                  onClick={() => navigate(`/nodes/${node.metadata.name}`)}
                >
                  <td>{node.metadata.name}</td>
                  <td>
                    <StatusPill status={nodeReady(node)} />
                  </td>
                  <td className="muted">
                    {Object.keys(node.metadata.labels ?? {})
                      .filter((l) => l.startsWith("node-role.kubernetes.io/"))
                      .map((l) => l.split("/")[1])
                      .join(", ") || "worker"}
                  </td>
                  <td>{node.status?.nodeInfo?.kubeletVersion ?? "-"}</td>
                  <td>{node.status?.nodeInfo?.containerRuntimeVersion ?? "-"}</td>
                  <td>{node.status?.capacity?.cpu ?? "-"}</td>
                  <td>{node.status?.capacity?.memory ?? "-"}</td>
                  <td>{age(node.metadata.creationTimestamp)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
