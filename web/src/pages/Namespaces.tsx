import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { useCreateNamespace, useNamespaces } from "../api/hooks";
import { age } from "../types";
import { Empty, ErrorBox, Loading, StatusPill } from "../components/Feedback";

export default function Namespaces() {
  const query = useNamespaces();
  const create = useCreateNamespace();
  const [name, setName] = useState("");
  const navigate = useNavigate();
  if (query.isLoading) return <Loading />;
  const items = query.data?.items ?? [];

  return (
    <div>
      <h2 style={{ marginTop: 0 }}>命名空间</h2>
      <div className="toolbar">
        <input
          placeholder="新命名空间名称"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <button
          className="btn primary"
          disabled={!name || create.isPending}
          onClick={() =>
            create.mutate(name, {
              onSuccess: () => setName(""),
            })
          }
        >
          + 创建
        </button>
      </div>
      <ErrorBox error={query.error ?? create.error} />
      {items.length === 0 ? (
        <Empty>没有命名空间</Empty>
      ) : (
        <div className="panel" style={{ padding: 0 }}>
          <table className="data">
            <thead>
              <tr>
                <th>名称</th>
                <th>状态</th>
                <th>创建时间</th>
              </tr>
            </thead>
            <tbody>
              {items.map((ns) => (
                <tr
                  key={ns.metadata.uid}
                  style={{ cursor: "pointer" }}
                  onClick={() => navigate(`/namespaces/${ns.metadata.name}`)}
                >
                  <td>{ns.metadata.name}</td>
                  <td>
                    <StatusPill status={ns.status?.phase ?? "Unknown"} />
                  </td>
                  <td>{age(ns.metadata.creationTimestamp)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
