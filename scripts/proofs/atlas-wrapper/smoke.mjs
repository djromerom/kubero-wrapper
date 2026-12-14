// Only Docker Desktop on this workstation. No kubectl, remote daemon or real credentials.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve, dirname, basename } from 'node:path';
import { readManifests } from '../../validate-atlas-k3s.mjs';

const context = 'desktop-linux';
const resources = readManifests();
const config = name => resources.find(r => r.kind === 'ConfigMap' && r.metadata.name === name).data;
const id = `atlas-wrapper-proof-${randomBytes(5).toString('hex')}`;
const names = { pg: `${id}-pg`, redis: `${id}-redis`, backend: `${id}-backend`, frontend: `${id}-frontend`, probe: `${id}-probe` };
const volume = `${id}-data`;
const temp = mkdtempSync(join(tmpdir(), `${id}-`));
const password = randomBytes(24).toString('hex');
const admin = randomBytes(24).toString('hex');
const redisPassword = randomBytes(24).toString('hex');
const hash = createHash('sha256').update(redisPassword).digest('hex');
function docker(...args) {
  try {
    return execFileSync('docker', ['--context', context, ...args], {encoding:'utf8', timeout:120000, stdio:['pipe','pipe','pipe']}).trim();
  } catch (error) {
    // Do not include command arguments (fixture passwords) in diagnostic output.
    throw new Error(`Docker ${args[0]} falló: ${error.stderr?.toString() ?? 'sin diagnóstico'}`);
  }
}
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function waitFor(check, label) {
  for (let attempt = 0; attempt < 90; attempt++) {
    try { if (await check()) return; } catch {}
    await sleep(1000);
  }
  throw new Error(`Timeout: ${label}`);
}
const mount = (file, target) => ['--mount', `type=bind,source=${join(temp,file)},target=${target},readonly`];
const hardening = ['--cap-drop', 'ALL', '--security-opt', 'no-new-privileges'];
async function request(base, path, method = 'GET', body, headers = {}) {
  // Docker internal networks do not publish host ports. Probe from inside the
  // isolated network instead of granting workloads external connectivity.
  const options = {method, headers:{'Content-Type':'application/json', ...headers}, body: body ? JSON.stringify(body) : undefined};
  const script = `const start = Date.now(); fetch(${JSON.stringify(base+path)}, {...${JSON.stringify(options)}, signal:AbortSignal.timeout(5000)})
    .then(async r => console.log(JSON.stringify({status:r.status, body:await r.text(), elapsed:Date.now()-start})))
    .catch(e => { console.error(e.message); process.exit(1); });`;
  const result = JSON.parse(docker('exec',names.probe,'node','-e',script));
  const response = new Response(result.body,{status:result.status});
  response.elapsed = result.elapsed;
  return response;
}
function startPostgres() {
  docker('run','-d','--name',names.pg,'--network',id,'--network-alias','postgres',
    '--user','70:70',...hardening,'-e','POSTGRES_USER=postgres','-e','POSTGRES_DB=postgres',
    '-e',`POSTGRES_PASSWORD=${admin}`,'-e',`ATLAS_DB_PASSWORD=${password}`,
    '-e','PGDATA=/var/lib/postgresql/data/pgdata','-v',`${volume}:/var/lib/postgresql/data`,
    ...mount('10-atlas.sh','/docker-entrypoint-initdb.d/10-atlas.sh'),'postgres:16-alpine');
}
function sql(query) {
  return docker('exec', names.pg, 'psql', '-U','postgres','-d','kubero_wrapper','-v','ON_ERROR_STOP=1','-tAc', query);
}
function startBackend() {
  docker('run','-d','--name',names.backend,'--network',id,'--network-alias','backend',
    '--user','10001:10001','--read-only','--tmpfs','/tmp',...hardening,
    '-e',`DATABASE_URL=postgres://atlas:${password}@postgres:5432/kubero_wrapper`,
    '-e',`REDIS_URL=redis://atlas:${redisPassword}@redis:6379/0`,
    '-e','JWT_SECRET=isolated-fixture-only-stable-secret','-e','HOST=0.0.0.0','-e','PORT=3000',
    '-e','ATLAS_CI_ENABLED=false','-e','ATLAS_CI_CENTRAL_READY=false',
    'atlas/wrapper-k3s-test:local');
}
try {
  const daemonAddress = JSON.parse(docker('context','inspect',context))[0].Endpoints.docker.Host;
  assert.ok(daemonAddress.startsWith('npipe://') || daemonAddress.startsWith('unix://'), 'Se requiere Docker local');
  writeFileSync(join(temp,'10-atlas.sh'), config('atlas-postgres-init')['10-atlas.sh']);
  writeFileSync(join(temp,'redis.conf'), config('atlas-redis')['redis.conf']);
  writeFileSync(join(temp,'users.acl'), `user default off\nuser atlas on #${hash} ~* &* +ping +publish +select +client|setinfo +client|setname\n`);
  writeFileSync(join(temp,'nginx.conf'), config('atlas-nginx')['nginx.conf']);
  docker('network','create','--internal',id);
  docker('volume','create',volume);
  // Kubernetes fsGroup supplies this ownership in the proposed StatefulSet.
  docker('run','--rm','--network','none','-v',`${volume}:/data`,'--entrypoint','sh','postgres:16-alpine','-c','chown 70:70 /data');
  startPostgres();
  docker('run','-d','--name',names.redis,'--network',id,'--network-alias','redis',
    '--user','999:1000','--read-only',...hardening,...mount('redis.conf','/etc/redis/redis.conf'),
    ...mount('users.acl','/run/redis-secret/users.acl'),'-e',`REDISCLI_AUTH=${redisPassword}`,
    '--entrypoint','redis-server','redis:7-alpine','/etc/redis/redis.conf');
  await waitFor(() => sql('SELECT 1') === '1', 'PostgreSQL');
  assert.equal(sql("SELECT rolsuper FROM pg_roles WHERE rolname='atlas'"), 'f');
  assert.match(docker('exec','-e','REDISCLI_AUTH=',names.redis,'redis-cli','ping'), /NOAUTH/);
  assert.equal(docker('exec',names.redis,'redis-cli','--user','atlas','ping'), 'PONG');
  docker('run','-d','--name',names.probe,'--network',id,'--user','1000:1000','--read-only',...hardening,
    'node:24-alpine','node','-e','setInterval(() => {}, 60000)');
  startBackend();
  const base = 'http://backend:3000';
  await waitFor(async () => (await request(base,'/api/ready')).status === 200, 'Backend y migraciones');
  assert.equal(sql('SELECT count(*) FROM _sqlx_migrations WHERE success'), '14');
  assert.match(docker('logs',names.backend), /Connected to Redis/);
  for (const path of ['/api/health','/api/ready']) {
    const response = await request(base,path);
    assert.equal(response.status,200);
    assert.equal((await response.json()).db,true);
  }
  console.log('OK: rol no superusuario, 14 migraciones, Redis autenticado, readiness 200.');
  const account = {email:`${id}@example.invalid`,name:'Persistence fixture',password:'fixture-account-password-123'};
  let response = await request(base,'/api/auth/register','POST',account);
  assert.equal(response.status,201);
  const token = (await response.json()).token;
  docker('run','-d','--name',names.frontend,'--network',id,'--network-alias','frontend','--user','101:101','--read-only',
    '--tmpfs','/tmp',...hardening,'--cap-add','NET_BIND_SERVICE',
    ...mount('nginx.conf','/etc/nginx/nginx.conf'),'--entrypoint','nginx',
    'atlas/wrapper-k3s-frontend-test:local','-g','daemon off;');
  const web = 'http://frontend:80';
  await waitFor(async () => (await request(web,'/')).status === 200,'Frontend');
  assert.match(await (await request(web,'/projects/example')).text(), /<html/);
  assert.equal((await request(web,'/api/ready')).status,200);
  console.log('OK: Nginx sin root/read-only, SPA y proxy /api al backend.');
  docker('stop',names.pg);
  for (const path of ['/api/health','/api/ready']) {
    response = await request(base,path);
    assert.equal(response.status,503);
    assert.equal((await response.json()).db,false);
    assert.ok(response.elapsed < 3500,'Readiness debe terminar antes de la probe');
  }
  assert.equal((await request(base,'/api/live')).status,200);
  docker('rm',names.pg);
  startPostgres();
  await waitFor(async () => (await request(base,'/api/ready')).status === 200,'Recuperación de PostgreSQL');
  assert.equal(sql('SELECT count(*) FROM _sqlx_migrations WHERE success'),'14');
  assert.equal((await request(base,'/api/auth/login','POST',account)).status,200);
  console.log('OK: DB caída → 503 en readiness y 200 en liveness; recreación con volumen conserva cuenta y migraciones.');
  docker('rm','-f',names.backend);
  startBackend();
  await waitFor(async () => (await request(base,'/api/ready')).status === 200,'Reinicio backend');
  response = await request(base,'/api/projects','GET',undefined,{Authorization:`Bearer ${token}`});
  assert.equal(response.status,200);
  assert.equal(sql('SELECT count(*) FROM ci_runs'),'0');
  console.log('OK: reinicio backend conserva JWT, migraciones idempotentes y CI sin ejecuciones.');
} finally {
  for (const name of Object.values(names).reverse()) { try { docker('rm','-f',name); } catch {} }
  try { docker('volume','rm',volume); } catch {}
  try { docker('network','rm',id); } catch {}
  assert.equal(dirname(resolve(temp)), resolve(tmpdir()));
  assert.ok(basename(temp).startsWith(`${id}-`));
  rmSync(temp,{recursive:true,force:true});
}
