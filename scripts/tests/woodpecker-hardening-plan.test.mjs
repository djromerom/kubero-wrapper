import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { parseAllDocuments } from 'yaml';

const root = new URL('../../docs/proposals/woodpecker-hardening/', import.meta.url);
const read = name => parseAllDocuments(readFileSync(new URL(name, root), 'utf8')).map(doc => {
  assert.deepEqual(doc.errors, [], name);
  return doc.toJS();
});
const ns = 'woodpecker-students-canary';

test('foundation changes only the canary namespace and never default', () => {
  for (const r of read('00-foundation.yaml')) {
    if (r.kind === 'Namespace') assert.equal(r.metadata.name, ns);
    else assert.equal(r.metadata.namespace, ns);
    if (r.kind === 'ServiceAccount') {
      assert.equal(r.metadata.name, 'atlas-ci-runner');
      assert.equal(r.automountServiceAccountToken, false);
    }
    assert.notEqual(r.metadata.name, 'default');
  }
});

test('all admission rules match the canary by namespace, without mutable pod selectors', () => {
  for (const file of ['10-identity.map.yaml', '20-guard.vap.yaml', '30-storage.vap.yaml']) {
    const [policy, binding] = read(file);
    assert.equal(policy.apiVersion, 'admissionregistration.k8s.io/v1');
    assert.equal(policy.spec.failurePolicy, 'Fail');
    assert.deepEqual(policy.spec.matchConditions, [{name:'exact-canary-namespace', expression:`request.namespace == '${ns}'`}]);
    assert.equal(binding.spec.policyName, policy.metadata.name);
    assert.deepEqual(binding.spec.matchResources.namespaceSelector.matchLabels, {'kubernetes.io/metadata.name':ns});
    assert.equal(binding.spec.matchResources.objectSelector, undefined);
    assert.equal(policy.spec.matchConstraints.objectSelector, undefined);
    if (policy.kind === 'ValidatingAdmissionPolicy') assert.deepEqual(binding.spec.validationActions, ['Deny']);
    else assert.equal(policy.spec.reinvocationPolicy, 'IfNeeded');
  }
});

test('RBAC is namespaced and belongs to the agent, never the workload identity', () => {
  for (const r of read('40-agent-rbac.proposed.yaml')) {
    assert.equal(r.metadata.namespace, ns);
    assert.ok(['Role', 'RoleBinding'].includes(r.kind));
    for (const subject of r.subjects ?? []) {
      assert.equal(subject.kind, 'ServiceAccount');
      assert.notEqual(subject.name, 'atlas-ci-runner');
      assert.notEqual(subject.name, 'default');
    }
    for (const rule of r.rules ?? []) {
      assert.ok(!rule.verbs.includes('*'));
      for (const resource of rule.resources) assert.ok(!['*','secrets','pods/exec','pods/attach','rolebindings','roles'].includes(resource));
    }
  }
});

test('native policies cover create, update and ephemeral subresource without a webhook', () => {
  const [map] = read('10-identity.map.yaml');
  assert.deepEqual(map.spec.matchConstraints.resourceRules[0].operations, ['CREATE']);
  assert.ok(map.spec.mutations.every(m => m.patchType === 'JSONPatch'));
  const [vap] = read('20-guard.vap.yaml');
  assert.deepEqual(vap.spec.matchConstraints.resourceRules[0].operations, ['CREATE','UPDATE']);
  assert.deepEqual(vap.spec.matchConstraints.resourceRules[0].resources, ['pods','pods/ephemeralcontainers']);
  const [sa] = read('41-agent-identity.proposed.yaml');
  assert.equal(sa.metadata.name, 'atlas-canary-agent');
  assert.equal(sa.metadata.namespace, 'woodpecker');
  const [namespace] = read('00-foundation.yaml');
  assert.equal(namespace.metadata.labels['pod-security.kubernetes.io/enforce-version'], 'v1.37');
});

test('network defaults to deny and no namespace-wide outbound exception is bundled', () => {
  const net = read('00-foundation.yaml').find(r => r.kind === 'NetworkPolicy');
  assert.deepEqual(net.spec.podSelector, {});
  assert.deepEqual(net.spec.policyTypes, ['Ingress','Egress']);
  assert.deepEqual(net.spec.ingress, []);
  assert.deepEqual(net.spec.egress, []);
});
