// TanStack Query hooks for every platform endpoint. Poll intervals are
// deliberate: detail pages poll so rollouts are visible live.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, type ListParams } from "./client";
import type {
  ClusterStatus,
  KubeObject,
  ListEnvelope,
  NamespaceDetail,
  NodeDetail,
  SecretSummary,
} from "../types";

const K8S = "/api/v1/kubernetes";

export function useCluster() {
  return useQuery({
    queryKey: ["cluster"],
    queryFn: () => api.get<ClusterStatus>(`${K8S}/cluster`),
    refetchInterval: 5000,
    retry: 1,
  });
}

export function useNodes(params: ListParams = {}) {
  return useQuery({
    queryKey: ["nodes", params],
    queryFn: () => api.list<KubeObject>("nodes", params),
  });
}

export function useNode(name: string) {
  return useQuery({
    queryKey: ["node", name],
    queryFn: () => api.get<NodeDetail>(`${K8S}/nodes/${name}`),
    refetchInterval: 5000,
  });
}

export function useNamespaces(params: ListParams = {}) {
  return useQuery({
    queryKey: ["namespaces", params],
    queryFn: () => api.list<KubeObject>("namespaces", params),
    refetchInterval: 10000,
  });
}

export function useNamespace(name: string) {
  return useQuery({
    queryKey: ["namespace", name],
    queryFn: () => api.get<NamespaceDetail>(`${K8S}/namespaces/${name}`),
    refetchInterval: 5000,
  });
}

export function useResources(kind: string, params: ListParams = {}, poll = false) {
  return useQuery({
    queryKey: ["resources", kind, params],
    queryFn: () => api.list<KubeObject>(kind, params),
    refetchInterval: poll ? 4000 : false,
  });
}

export function useResource(kind: string, ns: string, name: string, poll = true) {
  return useQuery({
    queryKey: ["resource", kind, ns, name],
    queryFn: () => api.get<KubeObject>(`${K8S}/${kind}/${ns}/${name}`),
    refetchInterval: poll ? 3000 : false,
  });
}

export function useSecrets(params: ListParams = {}) {
  return useQuery({
    queryKey: ["secrets", params],
    queryFn: () => api.list<SecretSummary>("secrets", params),
  });
}

export function useEvents(ns: string | undefined, involvedObject?: string) {
  return useQuery({
    queryKey: ["events", ns, involvedObject],
    queryFn: () => api.events(ns, involvedObject),
    refetchInterval: 4000,
  });
}

export function usePodLog(ns: string, name: string, container?: string) {
  return useQuery({
    queryKey: ["podlog", ns, name, container],
    queryFn: () => api.podLog(ns, name, container),
    refetchInterval: 3000,
    retry: false,
  });
}

export function useApplyYaml() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ yaml, dryRun }: { yaml: string; dryRun?: boolean }) =>
      api.apply(yaml, dryRun),
    onSuccess: () => qc.invalidateQueries(),
  });
}

export function useDeleteResource(kind: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ ns, name }: { ns: string; name: string }) =>
      api.del(`${K8S}/${kind}/${ns}/${name}`),
    onSuccess: () => qc.invalidateQueries(),
  });
}

export function useUpdateImage(ns: string, name: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ image, container }: { image: string; container?: string }) =>
      api.patch(`${K8S}/deployments/${ns}/${name}/image`, { image, container }),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["resource"] });
      qc.invalidateQueries({ queryKey: ["resources"] });
    },
  });
}

export function useRollback(ns: string, name: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => api.post(`${K8S}/deployments/${ns}/${name}/rollback`, {}),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["resource"] });
      qc.invalidateQueries({ queryKey: ["resources"] });
    },
  });
}

export function useRevealSecret(ns: string, name: string) {
  return useMutation({
    mutationFn: (keys?: string[]) =>
      api.post<Record<string, string>>(`${K8S}/secrets/${ns}/${name}/reveal`, { keys }),
  });
}

export function useCreateNamespace() {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (name: string) => api.post(`${K8S}/namespaces`, { name }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["namespaces"] }),
  });
}

export type { ListEnvelope };
