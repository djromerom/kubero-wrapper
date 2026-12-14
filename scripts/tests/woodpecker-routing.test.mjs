import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { parseAllDocuments } from 'yaml';
import { validateCanaryWorkflow } from '../validate-woodpecker-canary-routing.mjs';

const root = new URL('../../docs/proposals/woodpecker-hardening/', import.meta.url);
const read = name => parseAllDocuments(readFileSync(new URL(name, root), 'utf8')).map(doc => {
  assert.deepEqual(doc.errors, []);
  return doc.toJS();
});
const matrix = JSON.parse(readFileSync(new URL('tests/routing-matrix.json', root), 'utf8'));
const config = read('60-agent-configmap.proposed.yaml')[0];
const deployment = read('61-agent-deployment.proposed.yaml')[0];
const custom = Object.fromEntries(config.data.WOODPECKER_AGENT_LABELS.split(',').map(s => {
  const split = s.indexOf('='); return [s.slice(0, split), s.slice(split + 1)];
}));
const defaults = {repo:'*', platform:'linux/arm64', backend:'kubernetes', hostname:'woodpecker-agent-0', 'org-id':'*'};
const canary = {...defaults, hostname:'atlas-canary-agent', ...custom};

// Offline model of v3.18.0 server/scheduler/filter.go, not a live scheduler test.
// Source and limitations are documented in the plan. Scores are irrelevant when
// exactly one agent is eligible; no reliance on scoring preference for isolation.
function matches(agent, task) {
  for (const [key, value] of Object.entries(agent)) {
    if (key.startsWith('!') && task[key.slice(1)] !== value) return false;
  }
  for (const [key, value] of Object.entries(task)) {
    if (key.startsWith('woodpecker-ci.org') || value === '') continue;
    const actual = Object.hasOwn(agent, key) ? agent[key] : agent['!' + key];
    if (actual !== '*' && actual !== value) return false;
  }
  return true;
}

for (const entry of matrix.cases) test(`routing: ${entry.name}`, () => {
  // pipelineTasks calls ApplyLabelsFromRepo AFTER copying YAML labels.
  const task = {...entry.labels, 'org-id':'42'};
  if (task.repo === matrix.canaryRepo) task.repo = custom.repo;
  if (entry.repo !== null) task.repo = entry.repo === matrix.canaryRepo ? custom.repo : entry.repo;
  assert.equal(matches(defaults, task), entry.current);
  assert.equal(matches(canary, task), entry.canary);
});

test('repo default is overridden and both repo and canary label are mandatory', () => {
  assert.match(custom.repo, /^[^*/\s,=]+\/[^*/\s,=]+$/, 'exact owner/repo, no wildcard or URL');
  assert.equal(custom['!repo'], custom.repo);
  assert.equal(custom['!atlas-canary'], 'native-v1');
  assert.equal(custom.platform, undefined, 'do not forge platform reported by backend');
  assert.equal(config.data.WOODPECKER_FILTER_LABELS, undefined);
  assert.equal(config.data.WOODPECKER_BACKEND_K8S_NAMESPACE, 'woodpecker-students-canary');
  assert.equal(config.data.WOODPECKER_BACKEND_K8S_NAMESPACE_PER_ORGANIZATION, 'false');
  for (const [key,value] of Object.entries(config.data)) {
    if (key.endsWith('ALLOW_FROM_STEP') || key === 'WOODPECKER_BACKEND_K8S_ALLOW_NATIVE_SECRETS') assert.equal(value, 'false', key);
  }
  const env = Object.fromEntries(readFileSync(new URL('50-agent-canary.env.example', root), 'utf8').split(/\r?\n/).filter(l=>l && !l.startsWith('#')).map(l=>[l.slice(0,l.indexOf('=')),l.slice(l.indexOf('=')+1)]));
  assert.deepEqual(config.data, env, 'env example and ConfigMap drifted');
});

test('new control agent starts stopped with its own identity and external credential', () => {
  assert.equal(deployment.metadata.name, 'atlas-canary-agent');
  assert.equal(deployment.metadata.namespace, 'woodpecker');
  assert.equal(deployment.spec.replicas, 0);
  assert.equal(deployment.spec.strategy.type, 'Recreate');
  assert.deepEqual(deployment.spec.selector.matchLabels, {'app.kubernetes.io/name':'atlas-canary-agent'});
  const spec = deployment.spec.template.spec;
  assert.equal(spec.serviceAccountName, 'atlas-canary-agent');
  assert.equal(spec.automountServiceAccountToken, true, 'control agent needs Kubernetes identity outside student namespace');
  assert.equal(spec.nodeSelector['kubernetes.io/arch'], 'arm64');
  assert.ok(!spec.volumes.some(v=>v.hostPath || v.persistentVolumeClaim));
  assert.equal(spec.volumes.find(v=>v.secret)?.secret.secretName, 'atlas-canary-agent-credentials');
  assert.equal(config.data.WOODPECKER_AGENT_SECRET, undefined);
  assert.equal(config.data.WOODPECKER_GRPC_SKIP_VERIFY, 'false');
  assert.equal(spec.containers[0].envFrom[0].configMapRef.name, config.metadata.name);
  assert.equal(spec.containers[0].securityContext.allowPrivilegeEscalation, false);
});

test('operator gate rejects missing, empty and foreign selectors on every workflow', () => {
  const [smoke] = read('62-routing-smoke.workflow.proposed.yaml');
  assert.doesNotThrow(()=>validateCanaryWorkflow(smoke));
  for (const label of [undefined, '', 'native-v2']) {
    const bad = structuredClone(smoke);
    if (label === undefined) delete bad.labels['atlas-canary']; else bad.labels['atlas-canary'] = label;
    assert.throws(()=>validateCanaryWorkflow(bad));
  }
  assert.throws(()=>validateCanaryWorkflow({labels:{...smoke.labels,repo:matrix.canaryRepo}}));
  assert.throws(()=>[smoke,{steps:[]}].forEach(validateCanaryWorkflow));
});

test('smoke workflow has no clone, push, secrets or delegated service account', () => {
  const [smoke] = read('62-routing-smoke.workflow.proposed.yaml');
  assert.deepEqual(smoke.when, [{event:'manual'}]);
  assert.equal(smoke.skip_clone, true);
  assert.equal(smoke.steps.length, 1);
  const step = smoke.steps[0];
  assert.equal(step.privileged, false);
  assert.equal(step.backend_options.kubernetes.serviceAccountName, undefined);
  assert.equal(step.backend_options.kubernetes.securityContext.seccompProfile.type, 'RuntimeDefault');
  assert.deepEqual(step.backend_options.kubernetes.securityContext.capabilities.drop, ['ALL']);
  assert.ok(!JSON.stringify(step).includes('from_secret'));
});
