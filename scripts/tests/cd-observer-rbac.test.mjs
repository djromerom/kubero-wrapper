import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { cpSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { parseAllDocuments, stringify } from 'yaml';
import { manifestDirectory, readManifests } from '../validate-atlas-k3s.mjs';

const observer = join(manifestDirectory, 'observer');
const name = 'atlas-cd-observer';
const home = 'atlas-wrapper';
const targets = join(observer, 'targets');
const rules = [
  ['apps', 'deployments', 'get'], ['', 'services', 'get'], ['networking.k8s.io', 'ingresses', 'get'],
  ['apps', 'replicasets', 'list'], ['', 'pods', 'list'], ['discovery.k8s.io', 'endpointslices', 'list'],
].map(([group, resource, verb]) => ({apiGroups:[group], resources:[resource], verbs:[verb]}));

function render(dir) {
  return parseAllDocuments(execFileSync('kubectl', ['kustomize', dir], {encoding:'utf8'})).map(doc => {
    assert.deepEqual(doc.errors, []);
    return doc.toJS();
  });
}

function verifyScope(resources, namespace) {
  assert.match(namespace, /^(?=.{1,63}$)[a-z0-9](?:[-a-z0-9]*[a-z0-9])?$/);
  assert.ok(![home, 'default', 'kubero', 'woodpecker', 'woodpecker-students-canary'].includes(namespace) && !namespace.startsWith('kube-'));
  assert.equal(resources.length, 2);
  const role = resources.find(r => r.kind === 'Role');
  const binding = resources.find(r => r.kind === 'RoleBinding');
  for (const r of [role, binding]) {
    assert.equal(r.apiVersion, 'rbac.authorization.k8s.io/v1');
    assert.equal(r.metadata.name, name);
    assert.equal(r.metadata.namespace, namespace);
  }
  assert.deepEqual(role.rules, rules);
  assert.deepEqual(binding.roleRef, {apiGroup:'rbac.authorization.k8s.io',kind:'Role',name});
  assert.deepEqual(binding.subjects, [{kind:'ServiceAccount',name,namespace:home}]);
}

test('cada directorio aprobado sólo otorga las seis lecturas dentro de ese namespace', () => {
  const namespaces = readdirSync(targets);
  assert.ok(namespaces.includes('atlas-prueba-production'));
  for (const namespace of namespaces) verifyScope(render(join(targets, namespace)), namespace);
});

test('rechaza ampliaciones de permisos, sujetos y alcance', () => {
  const ns = 'atlas-prueba-production';
  const initial = render(join(targets, ns));
  for (const change of [
    ([r]) => r.rules[0].verbs.push('patch'), ([r]) => r.rules[1].resources.push('secrets'),
    ([r]) => r.rules[0].verbs.push('list'), ([r]) => r.rules[4].verbs.push('watch'),
    ([r]) => r.rules[3].resources.push('*'), ([r]) => r.metadata.namespace = 'default',
    ([, b]) => b.subjects[0].name = 'atlas-wrapper', ([, b]) => b.subjects[0].namespace = ns,
    ([, b]) => b.roleRef.kind = 'ClusterRole', ([, b]) => b.kind = 'ClusterRoleBinding',
  ]) {
    const copy = structuredClone(initial);
    change(copy);
    assert.throws(() => verifyScope(copy, ns));
  }
});

test('el componente sólo añade el SA y la proyección explícita al contenedor backend', () => {
  const base = readManifests();
  const temp = mkdtempSync(join(tmpdir(), 'atlas-observer-render-'));
  try {
    cpSync(join(observer, 'identity'), join(temp, 'identity'), {recursive:true});
    writeFileSync(join(temp, 'base.yaml'), base.map(r => stringify(r)).join('---\n'));
    writeFileSync(join(temp, 'kustomization.yaml'), stringify({
      apiVersion:'kustomize.config.k8s.io/v1beta1',kind:'Kustomization',resources:['base.yaml'],components:['identity'],
    }));
    const rendered = render(temp);
    assert.equal(rendered.length, base.length + 1);
    const sa = rendered.find(r => r.kind === 'ServiceAccount' && r.metadata.name === name);
    assert.deepEqual(sa,{apiVersion:'v1',kind:'ServiceAccount',metadata:{name,namespace:home},
      automountServiceAccountToken:false,imagePullSecrets:[{name:'atlas-registry-pull'}]});
    for (const original of base) {
      const actual = rendered.find(r => r.kind === original.kind && r.metadata.name === original.metadata.name);
      if (original.kind === 'Deployment' && original.metadata.name === 'backend') {
        const pod = actual.spec.template.spec;
        assert.equal(pod.serviceAccountName, name);
        assert.equal(pod.automountServiceAccountToken, false);
        assert.equal(pod.securityContext.fsGroup, 10001);
        const idx = pod.volumes.findIndex(v => v.name === 'cd-observer-api');
        assert.notEqual(idx,-1);
        assert.deepEqual(pod.volumes.splice(idx,1)[0].projected, {defaultMode:288,sources:[
          {serviceAccountToken:{expirationSeconds:3600,path:'token'}},
          {configMap:{name:'kube-root-ca.crt',items:[{key:'ca.crt',path:'ca.crt'}]}},
          {downwardAPI:{items:[{path:'namespace',fieldRef:{apiVersion:'v1',fieldPath:'metadata.namespace'}}]}},
        ]});
        const mounts = pod.containers.find(c => c.name === 'backend').volumeMounts;
        const mount = mounts.findIndex(m => m.name === 'cd-observer-api');
        assert.notEqual(mount,-1);
        assert.deepEqual(mounts.splice(mount,1)[0],{name:'cd-observer-api',mountPath:'/var/run/secrets/kubernetes.io/serviceaccount',readOnly:true});
        pod.serviceAccountName = original.spec.template.spec.serviceAccountName;
      }
      assert.deepEqual(actual, original);
    }
    assert.equal(rendered.find(r => r.kind==='ConfigMap' && r.metadata.name==='atlas-backend').data.ATLAS_CD_ENABLED,'false');
  } finally {
    const path = realpathSync(temp);
    assert.equal(dirname(path), realpathSync(tmpdir()));
    assert.ok(basename(path).startsWith('atlas-observer-render-'));
    rmSync(path,{recursive:true});
  }
});
