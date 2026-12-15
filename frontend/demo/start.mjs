import { createHash, randomUUID } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

const port = Number(process.env.ATLAS_DEMO_PORT || 4180);
const accounts = {
  developer: { id: 'demo-developer', name: 'Valeria Torres', email: 'dev@atlas.example', role: 'developer' },
  admin: { id: 'demo-admin', name: 'Mateo Ruiz', email: 'admin@atlas.example', role: 'admin' },
};
const samples = [
  ['cronometro', 'Cronómetro', 'laboratorio/cronometro', 'Reloj y cronómetro para prácticas de laboratorio.', 'published', 'available', 0.42],
  ['mapa-aulas', 'Mapa de aulas', 'campus/mapa-aulas', 'Mapa interactivo para ubicar salones y laboratorios.', 'published', 'available', 1.6],
  ['archivo-video', 'Archivo de video', 'campus/archivo-video', 'Consulta de grabaciones para seminarios académicos.', 'published', 'available', 18.4],
  ['citas-lab', 'Citas del laboratorio', 'laboratorio/citas-lab', 'Reserva de equipos y turnos para prácticas.', 'published', 'ready', 0.86],
  ['inventario', 'Inventario del taller', 'taller/inventario', 'Control de equipos y suministros del taller.', 'published', 'applying', 0.24],
  ['observatorio', 'Observatorio de movilidad', 'campus/observatorio', 'Indicadores de movilidad y acceso al campus.', 'running', null, null],
  ['agenda', 'Agenda académica', 'campus/agenda', 'Calendario de tutorías y actividades académicas.', 'queued', null, null],
  ['visor-datos', 'Visor de datos abiertos', 'laboratorio/visor-datos', 'Visualización de datos abiertos para un curso.', 'failed', null, null],
  ['encuestas', 'Encuestas de bienestar', 'campus/encuestas', 'Formularios para evaluar actividades de bienestar.', 'published', null, null],
  ['tutorias', 'Portal de tutorías', 'campus/tutorias', 'Reserva de asesorías académicas.', 'published', 'failed', 0.18],
];
const initialTime = Date.now();
const projects = new Map(samples.map(([slug, name, repo, purpose, ci, cd, storage], index) => [
  slug, {
    id: slug, name, repo, purpose, branch: 'main', owner: ['archivo-video', 'tutorias'].includes(slug) ? 'admin' : 'developer',
    ci, cd, storage, created: initialTime - index * 600_000,
  },
]));
const ciMessages = {
  queued: 'Atlas registró el commit y lo puso en cola.',
  running: 'Woodpecker está construyendo para Linux ARM64.',
  published: 'Imagen ARM64 publicada en el Registry y verificada por digest.',
  failed: 'El proyecto no inicia un servicio HTTP. Corrige el comando de arranque en el repositorio.',
};
const cdMessages = {
  available: 'Atlas verificó el despliegue y recibió una respuesta HTTPS válida.',
  verifying: 'Atlas está comprobando el despliegue.',
  ready: 'La aplicación corre en K3s. Atlas sigue comprobando el HTTPS público.',
  applying: 'Kubero está desplegando la imagen en K3s.',
  queued: 'Atlas puso en cola el despliegue de la misma imagen.',
  failed: 'La sonda HTTPS agotó su tiempo de espera.',
};
const availableRepos = ['laboratorio/nuevo-servicio', 'laboratorio/sin-servidor', 'campus/portafolio'];
const linkedAccounts = new Set();

function phases(project) {
  if (project.cdRetryAt) {
    const elapsed = Date.now() - project.cdRetryAt;
    if (elapsed < 1300) return { ci: 'published', cd: 'queued' };
    if (elapsed < 2700) return { ci: 'published', cd: 'applying' };
    if (elapsed < 4200) return { ci: 'published', cd: 'ready' };
    return { ci: 'published', cd: 'available' };
  }
  if (!project.dynamic) return { ci: project.ci, cd: project.cd };
  const elapsed = Date.now() - (project.runStartedAt ?? project.created);
  if (elapsed < 1800) return { ci: 'queued', cd: null };
  if (elapsed < 4500) return { ci: 'running', cd: null };
  if (project.repo.endsWith('/sin-servidor') || project.ci === 'failed') return { ci: 'failed', cd: null };
  if (elapsed < 5700) return { ci: 'published', cd: null };
  if (elapsed < 7600) return { ci: 'published', cd: 'applying' };
  if (elapsed < 9500) return { ci: 'published', cd: 'ready' };
  return { ci: 'published', cd: 'available' };
}

function snapshot(project) {
  const { ci, cd } = phases(project);
  const date = new Date(project.runStartedAt ?? project.created).toISOString();
  const sha = createHash('sha256').update(project.id).digest('hex');
  const digest = 'sha256:' + sha;
  const projectDomain = cd === 'available' ? project.id + '.atlas.example' : null;
  const reference = 'registry.atlas.example/atlas/' + project.id + '@' + digest;
  const ciRun = {
    id: 'ci-' + project.id, project_id: project.id, status: ci, mode: 'central',
    commit_sha: sha.slice(0, 40), branch: project.branch,
    pipeline_id: 160, pipeline_number: 42, woodpecker_repo_id: 1,
    image_reference: ci === 'published' ? reference : null,
    image_digest: ci === 'published' ? digest : null, platform: 'linux/arm64',
    message: ciMessages[ci], created_at: date,
    completed_at: ['published', 'failed'].includes(ci) ? date : null,
  };
  return {
    project: {
      id: project.id, name: project.name, slug: project.id, repo_url: 'https://github.com/' + project.repo,
      branch: project.branch, ci_managed: true, ci: ciRun, status: 'pending', domain: projectDomain,
      purpose: project.purpose, storage_bytes: project.storage == null ? null : Math.round(project.storage * 2 ** 30),
      correction_fields: [], webhook_url: null, created_at: new Date(project.created).toISOString(),
    },
    deployment: {
      project_id: project.id, project_name: project.name, slug: project.id, domain: projectDomain,
      cluster_configured: true, cd_enabled: true, kubero_status: null, events: [],
      deployment: cd ? {
        status: cd, attempt: project.cdAttempt ?? 1, ci_run_id: ciRun.id, commit_sha: ciRun.commit_sha,
        image_reference: reference, image_digest: digest, message: cdMessages[cd],
        updated_at: project.cdRetryAt ? new Date(project.cdRetryAt).toISOString() : date,
      } : null,
    },
  };
}

function json(res, value, status = 200) {
  res.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' });
  res.end(JSON.stringify(value));
}

async function body(req) {
  let input = '';
  for await (const chunk of req) {
    input += chunk;
    if (input.length > 20000) throw new Error('Solicitud demasiado grande.');
  }
  return JSON.parse(input);
}

async function handle(req, res, next) {
  const url = new URL(req.url || '/', 'http://127.0.0.1');
  const path = url.pathname;
  if (path === '/demo/github') {
    const role = url.searchParams.get('role');
    if (Object.hasOwn(accounts, role)) linkedAccounts.add(role);
    res.writeHead(302, { Location: '/projects' });
    return res.end();
  }
  if (path === '/demo' || path.startsWith('/demo/')) {
    const role = path.split('/')[2];
    const user = Object.hasOwn(accounts, role) ? accounts[role] : null;
    res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' });
    if (user) {
      return res.end('<script>localStorage.setItem("token",' + JSON.stringify(role) +
        ');localStorage.setItem("user",JSON.stringify(' + JSON.stringify(user) +
        '));location.replace(' + JSON.stringify(role === 'admin' ? '/admin' : '/projects') + ')</script>');
    }
    return res.end('<!doctype html><html lang="es"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Atlas · Simulación</title><body style="font:16px system-ui;max-width:640px;margin:14vh auto;padding:24px"><p style="color:#a00000;font-weight:700">ATLAS</p><h1>Simulación del frontend</h1><p>Explora proyectos ficticios y las funciones de cada rol. Los cambios duran hasta reiniciar la simulación.</p><p><a href="/demo/developer">Entrar como desarrollador</a> · <a href="/demo/admin">Entrar como administrador</a></p></body></html>');
  }
  if (!path.startsWith('/api/')) return next();
  const method = req.method;
  if (path === '/api/health') return json(res, { status: 'ok' });
  if (method === 'POST' && path === '/api/auth/login') {
    const { email } = await body(req);
    const role = Object.keys(accounts).find((key) => accounts[key].email === email);
    return role ? json(res, { token: role, user: accounts[role] }) : json(res, { error: 'Cuenta de simulación desconocida.' }, 401);
  }
  const role = req.headers.authorization?.replace(/^Bearer /, '');
  if (!Object.hasOwn(accounts, role)) return json(res, { error: 'Inicia sesión en la simulación.' }, 401);
  if (path.startsWith('/api/admin/') && role !== 'admin') return json(res, { error: 'Se requiere acceso administrativo.' }, 403);

  const linked = linkedAccounts.has(role);
  if (path === '/api/github/status') return json(res, { linked, login: linked ? (role === 'admin' ? 'mateo-demo' : 'valeria-demo') : undefined });
  if (path === '/api/github/connect') return json(res, { authorization_url: 'http://127.0.0.1:' + port + '/demo/github?role=' + role });
  if (path === '/api/github/disconnect' && method === 'DELETE') {
    linkedAccounts.delete(role);
    res.writeHead(204);
    return res.end();
  }
  if (path === '/api/github/repositories') {
    if (!linked) return json(res, { error: 'Vincula GitHub.' }, 401);
    return json(res, { repositories: availableRepos.map((repo, id) => ({ id, name: repo.split('/')[1], full_name: repo, html_url: 'https://github.com/' + repo })) });
  }
  if (/^\/api\/github\/repositories\/[^/]+\/[^/]+\/branches$/.test(path)) return json(res, { branches: [{ name: 'main' }, { name: 'desarrollo' }] });
  if (path === '/api/admin/cluster') {
    const observed_at = new Date().toISOString();
    return json(res, { name: 'Atlas · K3s', observed_at, nodes: [
      { name: 'k3s-atlas', role: 'Control plane', architecture: 'ARM64', ready: true, cpu_percent: 24, memory_percent: 43, storage_percent: 31 },
      { name: 'k3s-hyas', role: 'Worker', architecture: 'ARM64', ready: true, cpu_percent: 37, memory_percent: 62, storage_percent: 58 },
      { name: 'k3s-maia', role: 'Worker', architecture: 'ARM64', ready: true, cpu_percent: 56, memory_percent: 73, storage_percent: 83 },
    ] });
  }
  if (method === 'GET' && (path === '/api/projects' || path === '/api/admin/projects')) {
    return json(res, [...projects.values()]
      .filter((project) => path === '/api/admin/projects' || project.owner === role)
      .map((project) => snapshot(project).project));
  }
  if (method === 'POST' && path === '/api/projects') {
    if (!linked) return json(res, { error: 'Vincula GitHub.' }, 401);
    const data = await body(req);
    const previous = [...projects.values()].find((project) => project.registration === data.request_id && project.owner === role);
    if (previous) return json(res, snapshot(previous).project);
    const repo = data.repo_url?.replace(/^https:\/\/github\.com\//, '');
    if (!availableRepos.includes(repo) || !data.name?.trim() || !data.purpose?.trim() || !['main', 'desarrollo'].includes(data.branch)) {
      return json(res, { error: 'Revisa los datos del proyecto.' }, 400);
    }
    const project = {
      id: randomUUID().slice(0, 8), name: data.name, repo, purpose: data.purpose, branch: data.branch,
      owner: role, registration: data.request_id, dynamic: true, created: Date.now(),
    };
    projects.set(project.id, project);
    return json(res, snapshot(project).project, 201);
  }
  const match = path.match(/^\/api\/(admin\/)?projects\/([^/]+)(\/.*)?$/);
  if (match) {
    const [, adminRoute, id, action] = match;
    const project = projects.get(id);
    if (!project || (role !== 'admin' && project.owner !== role)) return json(res, { error: 'Proyecto no encontrado.' }, 404);
    const data = snapshot(project);
    if (method === 'DELETE' && !action) {
      if (id === 'citas-lab') return json(res, { error: 'El despliegue está verificando HTTPS. El servidor rechazó la retirada.' }, 409);
      if (data.project.ci.status === 'running' || data.deployment.deployment?.status === 'applying') {
        return json(res, { error: 'El proyecto tiene una ejecución activa. Espera a que termine para eliminarlo.' }, 409);
      }
      projects.delete(id);
      return json(res, { deleted: true, message: 'Proyecto eliminado en la simulación.' });
    }
    if (!adminRoute && method === 'POST' && action === '/ci/retry') {
      if (project.owner !== role) return json(res, { error: 'Se requiere acceso del propietario.' }, 403);
      if (data.project.ci.status !== 'failed') return json(res, { error: 'La ejecución aún no se puede reintentar.' }, 409);
      project.dynamic = true;
      project.runStartedAt = Date.now();
      res.writeHead(204);
      return res.end();
    }
    if (!adminRoute && method === 'POST' && action === '/deployment/retry') {
      const deployment = data.deployment.deployment;
      if (!deployment || data.project.ci.status !== 'published' || deployment.status === 'available') {
        return json(res, { error: 'Este despliegue no admite reintento.' }, 409);
      }
      if (['failed', 'blocked'].includes(deployment.status)) {
        project.cdAttempt = deployment.attempt + 1;
        project.cdRetryAt = Date.now();
      }
      res.writeHead(202);
      return res.end();
    }
    if (!adminRoute && method === 'GET') {
      if (!action) return json(res, data.project);
      if (action === '/ci/runs') {
        const current = data.project.ci;
        if (id !== 'cronometro') return json(res, [current]);
        const previous = new Date(project.created - 600_000).toISOString();
        return json(res, [current, {
          ...current, id: current.id + '-previous', pipeline_number: current.pipeline_number - 1,
          commit_sha: createHash('sha256').update(id + ':previous').digest('hex').slice(0, 40),
          created_at: previous, completed_at: previous,
        }]);
      }
      if (action === '/deployment-status') return json(res, data.deployment);
      if (action === '/builds') {
        const run = data.project.ci;
        if (run.status === 'queued') return json(res, []);
        const logs = [
          'Woodpecker · construcción #' + run.pipeline_number + ' (simulación)',
          'Clonando ' + project.repo + ' · ' + project.branch,
          'Commit ' + run.commit_sha.slice(0, 12),
          'Construyendo para linux/arm64',
          run.message,
        ].join('\n');
        return json(res, [{
          id: run.id + '-build', project_id: id,
          status: run.status === 'published' ? 'passed' : run.status === 'failed' ? 'failed' : 'building',
          logs, commit_sha: run.commit_sha, commit_message: null, started_at: run.created_at,
          completed_at: run.completed_at, created_at: run.created_at,
        }]);
      }
      if (action === '/runtime-logs') {
        const state = data.deployment.deployment?.status;
        if (!['available', 'verifying', 'ready'].includes(state)) return json(res, []);
        return json(res, [{
          pod: project.id + '-web-demo', container: 'web',
          logs: ['Arranque de ' + project.name + ' (simulación)', 'Servidor HTTP escuchando en 0.0.0.0:3000', 'GET /health 200'].join('\n'),
        }]);
      }
    }
  }
  return json(res, { error: 'Operación sin datos en esta simulación.' }, 404);
}

const demo = {
  name: 'atlas-demo',
  configureServer(server) {
    server.middlewares.use((req, res, next) => {
      void handle(req, res, next).catch(() => json(res, { error: 'La simulación no pudo procesar la solicitud.' }, 400));
    });
  },
  transformIndexHtml() {
    return [{
      tag: 'aside',
      attrs: { style: 'display:flex;justify-content:center;flex-wrap:wrap;gap:12px;background:#27272a;color:#fff;padding:8px 12px;font:12px system-ui;text-align:center' },
      children: '<span>Simulación · datos ficticios</span><a style="text-decoration:underline;color:inherit" href="/demo/developer">Desarrollador</a><a style="text-decoration:underline;color:inherit" href="/demo/admin">Administrador</a>',
      injectTo: 'body-prepend',
    }];
  },
};

const server = await createServer({
  root: fileURLToPath(new URL('..', import.meta.url)),
  configFile: false,
  cacheDir: 'node_modules/.vite-atlas-demo-' + port,
  plugins: [demo, (await import('@vitejs/plugin-react')).default(), (await import('@tailwindcss/vite')).default()],
  optimizeDeps: { include: ['react', 'react-dom/client', 'react-router-dom', '@tabler/icons-react'] },
  server: { host: '127.0.0.1', port, strictPort: true },
});
await server.listen();
console.log('Atlas · simulación: http://127.0.0.1:' + port + '/demo');
