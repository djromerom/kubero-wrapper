import { useCallback, useEffect, useRef, useState } from 'react';
import { api, type DeploymentStatus, type Project } from '../api';

export type ProjectWithDeployment = Project & { deploymentStatus?: DeploymentStatus };

export function useProjects(admin = false) {
  const [projects, setProjects] = useState<ProjectWithDeployment[]>([]);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(true);
  const request = useRef<AbortController | null>(null);

  const refresh = useCallback(async (restart = false) => {
    if (request.current && !restart) return;
    request.current?.abort();
    const controller = new AbortController();
    const { signal } = controller;
    request.current = controller;
    try {
      const list = await (admin ? api.adminListProjects(signal) : api.listProjects(signal));
      const candidates = list.filter((project) => project.domain || project.ci?.status === 'published');
      const statuses = new Map<string, DeploymentStatus>();
      for (let i = 0; i < candidates.length && !signal.aborted; i += 6) {
        const batch = candidates.slice(i, i + 6);
        const results = await Promise.allSettled(batch.map(({ id }) => api.getDeploymentStatus(id, signal)));
        results.forEach((result, index) => {
          if (result.status === 'fulfilled') statuses.set(batch[index].id, result.value);
        });
      }
      if (signal.aborted) return;
      setProjects(list.map((project) => ({ ...project, deploymentStatus: statuses.get(project.id) })));
      setError('');
    } catch {
      if (!signal.aborted) setError('No se pudieron actualizar los proyectos.');
    } finally {
      if (request.current === controller) {
        request.current = null;
        if (!signal.aborted) setLoading(false);
      }
    }
  }, [admin]);

  useEffect(() => {
    void refresh();
    const update = () => {
      if (!document.hidden) void refresh();
    };
    const interval = window.setInterval(update, 8000);
    document.addEventListener('visibilitychange', update);
    return () => {
      window.clearInterval(interval);
      document.removeEventListener('visibilitychange', update);
      request.current?.abort();
      request.current = null;
    };
  }, [refresh]);

  return { projects, error, loading, refresh };
}
