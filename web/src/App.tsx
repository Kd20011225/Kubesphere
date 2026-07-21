import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { BrowserRouter, Navigate, Route, Routes } from "react-router-dom";
import Layout from "./components/Layout";
import Overview from "./pages/Overview";
import Nodes from "./pages/Nodes";
import NodeDetail from "./pages/NodeDetail";
import Namespaces from "./pages/Namespaces";
import NamespaceDetail from "./pages/NamespaceDetail";
import ResourceList from "./pages/ResourceList";
import ResourceDetail from "./pages/ResourceDetail";
import Secrets from "./pages/Secrets";
import Create from "./pages/Create";

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 2000,
      retry: (count, error: unknown) => {
        // 4xx envelopes are deterministic — never retry them.
        const status = (error as { status?: number })?.status ?? 0;
        if (status >= 400 && status < 500) return false;
        return count < 2;
      },
    },
  },
});

export default function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <Routes>
          <Route element={<Layout />}>
            <Route index element={<Overview />} />
            <Route path="nodes" element={<Nodes />} />
            <Route path="nodes/:name" element={<NodeDetail />} />
            <Route path="namespaces" element={<Namespaces />} />
            <Route path="namespaces/:name" element={<NamespaceDetail />} />
            <Route path="r/secrets" element={<Secrets />} />
            <Route path="r/:kind" element={<ResourceList />} />
            <Route path="r/:kind/:ns/:name" element={<ResourceDetail />} />
            <Route path="create" element={<Create />} />
            <Route path="*" element={<Navigate to="/" replace />} />
          </Route>
        </Routes>
      </BrowserRouter>
    </QueryClientProvider>
  );
}
