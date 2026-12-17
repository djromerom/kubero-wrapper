const { test, after } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const ts = require('typescript');

const originalLoader = require.extensions['.ts'];
const originalFetch = global.fetch;
const originalStorage = global.localStorage;

require.extensions['.ts'] = (module, filename) => {
  const result = ts.transpileModule(fs.readFileSync(filename, 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  });
  module._compile(result.outputText, filename);
};

const { api } = require('../src/api.ts');
const { appUrl, developerStage, developerStages, projectStage } = require('../src/content/projectStages.ts');

after(() => {
  require.extensions['.ts'] = originalLoader;
  global.fetch = originalFetch;
  global.localStorage = originalStorage;
});

function backend(response, status = 200) {
  const calls = [];
  global.localStorage = { getItem: key => key === 'token' ? 'test-token' : null };
  global.fetch = async (url, options) => {
    calls.push({ url, options });
    return { ok: status < 400, status, json: async () => response };
  };
  return calls;
}

test('availability requires CD confirmation and a valid HTTPS URL', () => {
  const project = { ci_managed: true, status: 'pending', domain: null, ci: { id: 'run', status: 'published' } };
  const deployment = { ci_run_id: 'run', status: 'available' };
  assert.equal(projectStage(project), 'publishing');
  assert.equal(projectStage(project, { domain: 'https://atlas.example', deployment: { ...deployment, status: 'verifying' } }), 'verifying');
  assert.equal(projectStage(project, { domain: 'http://atlas.example', deployment }), 'attention');
  assert.equal(projectStage(project, { domain: 'atlas.example', deployment }), 'available');
});

test('a failed update surfaces attention and retains the last verified URL', () => {
  const project = { ci_managed: true, status: 'pending', domain: 'atlas.example', ci: { id: 'new', status: 'failed' } };
  const previous = { deployment: { ci_run_id: 'old', status: 'available' }, domain: 'atlas.example' };
  assert.equal(projectStage(project, previous), 'attention');
  assert.equal(appUrl(project, previous).href, 'https://atlas.example/');
  assert.equal(appUrl({ ...project, deletion_requested_at: '2026-12-11' }, previous), null);
});

test('developer groups publication and HTTPS verification under deploying', () => {
  const project = { ci_managed: true, status: 'pending', domain: null, ci: { id: 'run', status: 'published' } };
  const verifying = { deployment: { ci_run_id: 'run', status: 'verifying' } };
  assert.equal(developerStage(project), 'deploying');
  assert.equal(developerStage(project, verifying), 'deploying');
  assert.equal(projectStage(project), 'publishing');
  assert.equal(projectStage(project, verifying), 'verifying');
  const ready = { deployment: { ci_run_id: 'run', status: 'ready' } };
  assert.equal(developerStage(project, ready), 'ready');
  assert.equal(appUrl(project, ready), null);
  assert.deepEqual(developerStages.map(({ id }) => id), ['queued', 'building', 'deploying', 'ready', 'available', 'attention']);
  assert.equal(developerStages.find(({ id }) => id === 'ready').label, 'Listo');
  assert.equal(developerStages.find(({ id }) => id === 'available').label, 'Desplegado');
});

test('project lists and details use the authenticated backend', async () => {
  const projects = [{ id: 'project-1', name: 'Proyecto', status: 'pending' }];
  const calls = backend(projects);
  assert.deepEqual(await api.listProjects(), projects);
  await api.adminListProjects();
  await api.getProject('project-1');
  assert.deepEqual(calls.map(call => call.url), [
    '/api/projects', '/api/admin/projects', '/api/projects/project-1',
  ]);
  for (const call of calls) {
    assert.equal(call.options.headers.Authorization, 'Bearer test-token');
    assert.equal(call.options.cache, 'no-store');
  }
});

test('user administration uses the Atlas routes and obtains the current session role', async () => {
  const calls = backend({ id: 'account', role: 'developer' });
  await api.currentUser();
  await api.atlasListUsers('a+b@example.invalid', 25);
  await api.atlasChangeUserRole('account', 'developer');
  assert.deepEqual(calls.map(({ url }) => url), [
    '/api/auth/me',
    '/api/atlas/users?q=a%2Bb%40example.invalid&offset=25',
    '/api/atlas/users/account/role',
  ]);
  assert.equal(calls[0].options.cache, 'no-store');
  assert.equal(calls[1].options.cache, 'no-store');
  assert.equal(calls[2].options.method, 'PUT');
  assert.deepEqual(JSON.parse(calls[2].options.body), { role: 'developer' });
  assert.ok(calls.every(({ options }) => options.headers.Authorization === 'Bearer test-token'));
});

test('creation and legacy corrections send their real API payloads', async () => {
  const calls = backend({ id: 'project-1' });
  const project = {
    name: 'Proyecto', repo_url: 'https://github.com/owner/project', branch: 'main',
    requested_subdomain: 'project', purpose: 'Aplicación académica', course: 'Diseño Web II',
  };
  await api.createProject(project);
  await api.resubmitProject('project-1', { name: 'Proyecto corregido', purpose: 'Propósito corregido' });
  assert.deepEqual(calls.map(call => [call.url, call.options.method]), [
    ['/api/projects', 'POST'],
    ['/api/projects/project-1/resubmit', 'POST'],
  ]);
  assert.deepEqual(JSON.parse(calls[0].options.body), project);
  assert.deepEqual(JSON.parse(calls[1].options.body), { name: 'Proyecto corregido', purpose: 'Propósito corregido' });

});

test('CI retries use the CI endpoint', async () => {
  const calls = backend({});
  await api.retryCi('project-1');
  assert.equal(calls[0].url, '/api/projects/project-1/ci/retry');
  assert.equal(calls[0].options.method, 'POST');
});

test('CD retry accepts a bodyless 202 and reports backend rejections', async () => {
  const calls = [];
  global.localStorage = { getItem: () => 'test-token' };
  global.fetch = async (url, options) => {
    calls.push([url, options.method]);
    return new Response(null, { status: 202 });
  };
  assert.equal(await api.retryDeployment('project-1'), undefined);
  assert.deepEqual(calls, [['/api/projects/project-1/deployment/retry', 'POST']]);

  backend({ error: 'CD no está autorizado para este proyecto.' }, 409);
  await assert.rejects(api.retryDeployment('project-1'), /CD no está autorizado/);
});

test('deletion accepts the queue response without reporting completion', async () => {
  const calls = backend({ deleted: false }, 202);
  assert.deepEqual(await api.deleteProject('project-1'), { deleted: false });
  assert.equal(calls[0].url, '/api/projects/project-1');
  assert.equal(calls[0].options.method, 'DELETE');
});

test('GitHub and subdomain choices are fetched from the backend', async () => {
  const calls = backend({ available: true });
  await api.githubStatus();
  await api.listGithubRepositories();
  await api.listGithubBranches('owner', 'project');
  assert.deepEqual(await api.subdomainAvailability('project'), { available: true });
  assert.deepEqual(calls.map(call => call.url), [
    '/api/github/status', '/api/github/repositories',
    '/api/github/repositories/owner/project/branches',
    '/api/subdomains/availability?name=project',
  ]);
});

test('backend failures surface to the caller and empty responses are accepted', async () => {
  backend({ error: 'Se requiere autenticación' }, 401);
  await assert.rejects(api.listProjects(), /Se requiere autenticación/);
  const calls = backend(undefined, 204);
  assert.equal(await api.githubDisconnect(), undefined);
  assert.equal(calls[0].options.method, 'DELETE');
});
