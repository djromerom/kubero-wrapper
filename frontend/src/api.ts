const API_BASE = '/api';

function getToken(): string | null {
  return localStorage.getItem('token');
}

async function request<T>(path: string, options: RequestInit = {}, response: 'json' | 'empty' = 'json'): Promise<T> {
  const token = getToken();
  const headers: Record<string, string> = {
    'Content-Type': 'application/json',
    ...(options.headers as Record<string, string>),
  };
  if (token) headers['Authorization'] = `Bearer ${token}`;

  const res = await fetch(`${API_BASE}${path}`, { ...options, headers });
  if (!res.ok) {
    const err = await res.json().catch(() => ({ error: res.statusText }));
    throw Object.assign(new Error(err.error || 'Request failed'), { status: res.status });
  }
  if (response === 'empty' || res.status === 204) return undefined as T;
  return res.json();
}

export type UserRole = 'atlas' | 'admin' | 'developer';
export type AssignableRole = Exclude<UserRole, 'atlas'>;

export interface User {
  id: string;
  email: string;
  name: string;
  role: UserRole;
}

export interface UserPage {
  users: User[];
  has_more: boolean;
}

export interface AuthResponse {
  token: string;
  user: User;
}

export type CorrectionField = 'name' | 'repo_url' | 'branch' | 'purpose' | 'requested_subdomain' | 'course';
export type ProjectCorrections = Partial<Record<CorrectionField, string>>;

export interface Project {
  storage_bytes?: number | null;
  ci_managed?: boolean;
  ci?: CiRun | null;
  deletion_requested_at?: string | null;
  deletion_error?: string | null;
  id: string;
  name: string;
  slug: string;
  repo_url: string;
  branch: string;
  status: string;
  requested_subdomain?: string | null;
  purpose?: string | null;
  course?: string | null;
  review_note?: string | null;
  correction_fields: CorrectionField[];
  source_commit?: string | null;
  adaptation_report?: {
    outcome?: string;
    summary?: string;
    commit?: string;
    platform?: string;
    build_strategy?: string;
    changes?: string[];
    port?: number;
    engine?: string;
    kubero_build?: string;
    kubero_job?: string;
    kubero_namespace?: string;
    build_verified: boolean;
    runtime_verified?: boolean;
    components?: { path: string; framework: string }[];
    blockers?: string[];
    warnings?: string[];
  } | null;
  domain: string | null;
  webhook_url: string | null;
  created_at: string;
}

export interface CiRun {
  id: string;
  project_id: string;
  status: string;
  mode: string;
  commit_sha: string;
  branch: string;
  pipeline_id: number | null;
  pipeline_number: number | null;
  woodpecker_repo_id: number | null;
  image_reference: string | null;
  image_digest: string | null;
  platform: string;
  message: string | null;
  created_at: string;
  completed_at: string | null;
}

export interface Build {
  id: string;
  project_id: string;
  status: string;
  logs: string | null;
  commit_sha: string | null;
  commit_message: string | null;
  started_at: string | null;
  completed_at: string | null;
  created_at: string;
}

export interface DeploymentConfig {
  port: number;
  automatic_port?: boolean;
  health_path: string;
  build_env: Record<string, string>;
  runtime_env: Record<string, string>;
  postgres: boolean;
  redis: boolean;
  migration_command: string;
  worker_command: string;
}

export const defaultDeploymentConfig: DeploymentConfig = {
  port: 3000,
  health_path: '/',
  build_env: {},
  runtime_env: {},
  postgres: false,
  redis: false,
  migration_command: '',
  worker_command: '',
};

export interface RuntimeLog {
  pod: string;
  container: string;
  logs: string;
}

export interface DeploymentStatus {
  project_id: string;
  project_name: string;
  slug: string;
  domain: string | null;
  cluster_configured: boolean;
  cd_enabled?: boolean;
  deployment?: {
    status: string;
    attempt: number;
    ci_run_id?: string | null;
    commit_sha?: string | null;
    image_reference?: string | null;
    image_digest?: string | null;
    message?: string | null;
    updated_at: string;
  } | null;
  kubero_status: {
    name: string;
    namespace: string;
    status: {
      phase: string;
      conditions: Array<{
        type: string;
        status: string;
        reason?: string;
        message?: string;
      }>;
      replicas: number;
      availableReplicas: number;
      readyReplicas: number;
      url: string | null;
    };
    ingress: any;
  } | null;
  events: K8sEvent[];
  message?: string;
}

export interface StorageReading {
  observed_at: string;
  used_bytes: number;
  capacity_bytes: number;
}

export interface ClusterStatus {
  name: string;
  observed_at: string;
  external_storage?: {
    nas: StorageReading | null;
    calypso: StorageReading | null;
  };
  nodes: {
    name: string;
    role: string;
    architecture: string;
    ready: boolean;
    cpu_percent?: number | null;
    memory_percent?: number | null;
    storage_percent?: number | null;
    storage?: StorageReading | null;
  }[];
}

export interface ProjectRemoval {
  deleted: boolean;
  message?: string;
}

export interface K8sEvent {
  type: string;
  reason: string;
  message: string;
  first_timestamp: string | null;
  last_timestamp: string | null;
  count: number | null;
}

export interface GithubRepository {
  id: number;
  name: string;
  full_name: string;
  html_url: string;
  clone_url?: string;
}

export interface GithubBranch {
  name: string;
}
export interface GithubStatus {
  linked: boolean;
  login?: string;
  github_user_id?: number;
}
export interface GithubRepositoriesResponse {
  repositories: GithubRepository[];
}
export interface GithubBranchesResponse {
  owner: string;
  repository: string;
  branches: GithubBranch[];
}
export const api = {
  listCiRuns: (id: string) => request<CiRun[]>(`/projects/${id}/ci/runs`),
  retryCi: (id: string) => request<void>(`/projects/${id}/ci/retry`, { method: 'POST' }),
  retryDeployment: (id: string) =>
    request<void>(`/projects/${encodeURIComponent(id)}/deployment/retry`, { method: 'POST' }, 'empty'),
  health: () => request<{ status: string }>('/health'),

  register: (data: { email: string; password: string; name: string }) =>
    request<AuthResponse>('/auth/register', { method: 'POST', body: JSON.stringify(data) }),

  login: (data: { email: string; password: string }) =>
    request<AuthResponse>('/auth/login', { method: 'POST', body: JSON.stringify(data) }),
  currentUser: (signal?: AbortSignal) => request<User>('/auth/me', { cache: 'no-store', signal }),

  atlasListUsers: (query: string, offset: number, signal?: AbortSignal) =>
    request<UserPage>(`/atlas/users?${new URLSearchParams({ q: query, offset: String(offset) })}`, {
      cache: 'no-store',
      signal,
    }),
  atlasChangeUserRole: (id: string, role: AssignableRole) =>
    request<User>(`/atlas/users/${encodeURIComponent(id)}/role`, {
      method: 'PUT',
      body: JSON.stringify({ role }),
    }),

  listProjects: (signal?: AbortSignal) => request<Project[]>('/projects', { cache: 'no-store', signal }),

  getProject: (id: string) => request<Project>(`/projects/${id}`, { cache: 'no-store' }),

  createProject: (data: {
    request_id?: string;
    name: string;
    repo_url: string;
    branch: string;
    requested_subdomain: string;
    purpose: string;
    course?: string;
    deployment_config?: DeploymentConfig;
  }) => request<Project>('/projects', { method: 'POST', body: JSON.stringify(data) }),

  subdomainAvailability: (name: string) =>
    request<{ available: boolean }>(`/subdomains/availability?name=${encodeURIComponent(name)}`),

  resubmitProject: (id: string, corrections: ProjectCorrections) =>
    request<Project>(`/projects/${id}/resubmit`, {
      method: 'POST',
      body: JSON.stringify(corrections),
    }),

  getConfiguration: (id: string) =>
    request<DeploymentConfig>(`/projects/${id}/configuration`, { cache: 'no-store' }),
  runtimeLogs: (id: string) =>
    request<RuntimeLog[]>(`/projects/${id}/runtime-logs`, { cache: 'no-store' }),

  saveConfiguration: (id: string, config: DeploymentConfig) =>
    request<void>(`/projects/${id}/configuration`, { method: 'PUT', body: JSON.stringify(config) }),

  deleteProject: (id: string) => request<ProjectRemoval>(`/projects/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  listBuilds: (projectId: string) =>
    request<Build[]>(`/projects/${projectId}/builds`, { cache: 'no-store' }),

  getWebhook: (id: string) =>
    request<{ webhook_url: string; webhook_secret: string }>(`/projects/${id}/webhook`),

  githubStatus: () => request<GithubStatus>('/github/status'),

  githubConnect: async () => {
    const { authorization_url } = await request<{ authorization_url: string }>('/github/connect');
    const url = new URL(authorization_url);
    // GitHub must let each Atlas account choose its own GitHub identity.
    url.searchParams.set('prompt', 'select_account');
    window.location.assign(url.toString());
  },

  githubDisconnect: () => request<void>('/github/disconnect', { method: 'DELETE' }),

  listGithubRepositories: () => request<GithubRepositoriesResponse>('/github/repositories'),

  listGithubBranches: (owner: string, repo: string) =>
    request<GithubBranchesResponse>(
      `/github/repositories/${encodeURIComponent(owner)}/${encodeURIComponent(repo)}/branches`
    ),

  adminListProjects: (signal?: AbortSignal) => request<Project[]>('/admin/projects', { cache: 'no-store', signal }),
  adminCluster: (signal?: AbortSignal) => request<ClusterStatus>('/admin/cluster', { cache: 'no-store', signal }),
  adminDeleteProject: (id: string) =>
    request<ProjectRemoval>(`/admin/projects/${encodeURIComponent(id)}`, { method: 'DELETE' }),

  getDeploymentStatus: (id: string, signal?: AbortSignal) =>
    request<DeploymentStatus>(`/projects/${encodeURIComponent(id)}/deployment-status`, { cache: 'no-store', signal }),
};
