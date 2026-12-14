# Identidad del observador CD

El componente opcional `identity/` cambia la cuenta del pod **backend** a `system:serviceaccount:atlas-wrapper:atlas-cd-observer`. Tanto la cuenta como el pod mantienen `automountServiceAccountToken: false`. Un token proyectado pertenece a la cuenta del pod: separar las identidades requiere cambiar la cuenta del backend. Frontend, Redis y PostgreSQL siguen con `atlas-wrapper`. El Secret de descarga de la imagen del Wrapper sigue referenciado como `imagePullSecrets`; lo usa el kubelet. Esto no otorga lectura de Secrets a la cuenta.

El backend monta un único directorio de solo lectura en la ruta estándar de `kube::Config::incluster()`. Contiene `token` ligado al pod con vigencia solicitada de una hora y audiencia predeterminada del API server, `ca.crt` desde el ConfigMap `atlas-wrapper/kube-root-ca.crt` y `namespace` del propio pod mediante Downward API. El montaje de directorio permite la rotación del kubelet; los archivos son legibles mediante el grupo del backend. [Volúmenes proyectados de Kubernetes](https://kubernetes.io/docs/concepts/storage/projected-volumes/)

## Alcance y provisión por la plataforma

La lista autorizada son los directorios versionados de `targets/`. Los destinos preparados son `atlas-prueba-production` (RBAC comprobado en K3s) y `atlas-cd-piloto-production` (pendiente de la creación del namespace por Kubero). Cada directorio renderiza dos recursos locales mediante Kustomize. Sólo se vincula la cuenta dedicada del namespace `atlas-wrapper`. Las lecturas por nombre son `get` de deployments, services e ingresses. Las consultas de colección son `list` de replicasets, pods y endpointslices. Kubernetes aplica esos permisos al namespace completo, incluso si el observador usa selectores de aplicación. Utilizar namespaces reservados para proyectos Atlas y evitar valores sensibles literales en los pods. [RBAC de Kubernetes](https://kubernetes.io/docs/reference/access-authn-authz/rbac/)

Al incorporar un nuevo destino, el proceso de **infraestructura** registra el par pipeline/fase en su inventario revisado, genera un directorio `targets/<pipeline>-<fase>/` igual al del piloto con su namespace exacto y ejecuta las pruebas siguientes. Al crearse el namespace, su job de aprovisionamiento reconcilia **sólo** ese overlay con `kubectl apply -k`, comprueba la matriz RBAC y entonces publica el destino como apto para CD. Repetir el job es idempotente. Conectar este paso al aprovisionador de plataforma está pendiente; para el piloto lo ejecuta el operador. Los datos del registro de un estudiante, las etiquetas de terceros y los repositorios de estudiantes no pueden seleccionar overlays. La cuenta del Wrapper no crea bindings ni namespaces. Para dar de baja un destino, retirar primero su RoleBinding y retirarlo también del inventario.

## Validación local

Desde la raíz del Wrapper:

```powershell
node --test scripts/tests/cd-observer-rbac.test.mjs scripts/tests/atlas-k3s.test.mjs
kubectl kustomize deploy/k3s/atlas-wrapper/observer/targets/atlas-prueba-production
```

## Instalación controlada pendiente

Usar una identidad de plataforma con permiso para gestionar el RBAC en el destino y para impersonar la cuenta y sus grupos durante la comprobación. Revisar que el backend desplegado tiene una réplica, usa `Recreate` y conserva las variables externas, los Secrets y los digests instalados. Confirmar `ATLAS_CD_ENABLED=false`, la existencia del namespace piloto y del ConfigMap de CA en `atlas-wrapper`. Presupuestar una breve interrupción al recrear el backend. Los siguientes comandos son para la ventana autorizada.

```powershell
$Ctx = 'REPLACE_K3S_CONTEXT'
$Root = 'deploy/k3s/atlas-wrapper/observer'
$Ns = 'atlas-prueba-production'
kubectl --context $Ctx get namespace $Ns
kubectl --context $Ctx -n atlas-wrapper get configmap kube-root-ca.crt
kubectl --context $Ctx apply --dry-run=server -f "$Root/identity/serviceaccount.yaml"
kubectl --context $Ctx apply --dry-run=server -k "$Root/targets/$Ns"
kubectl --context $Ctx -n atlas-wrapper patch deployment backend --type=strategic --patch-file "$Root/identity/backend.patch.yaml" --dry-run=server -o name
```

Tras revisar el resultado, instalar la cuenta y el RBAC con los dos mismos `apply` sin `--dry-run=server`. Comprobar la matriz antes de cambiar el pod. Incorporar `identity/` en `components` del overlay privado que gestiona el Deployment instalado, o ejecutar el mismo parche estratégico sobre el Deployment real sin `--dry-run=server` y conservarlo en la configuración gestionada. Evitar aplicar el Deployment base con imágenes de ejemplo. La validación del Deployment en dry-run no crea un pod ni prueba sus montajes.

```powershell
$Sa = 'system:serviceaccount:atlas-wrapper:atlas-cd-observer'
$Principal = 'system:serviceaccount:atlas-wrapper:atlas-wrapper'
$Groups = @('--as-group=system:authenticated','--as-group=system:serviceaccounts','--as-group=system:serviceaccounts:atlas-wrapper')
foreach ($r in 'deployments.apps','services','ingresses.networking.k8s.io') {
  kubectl --context $Ctx auth can-i get $r -n $Ns --as=$Sa @Groups  # yes
}
foreach ($r in 'replicasets.apps','pods','endpointslices.discovery.k8s.io') {
  kubectl --context $Ctx auth can-i list $r -n $Ns --as=$Sa @Groups  # yes
}
kubectl --context $Ctx auth can-i get deployments.apps -n $Ns --as=$Principal @Groups  # no
kubectl --context $Ctx auth can-i list pods -n default --as=$Sa @Groups                 # no
kubectl --context $Ctx auth can-i list pods --all-namespaces --as=$Sa @Groups           # no
kubectl --context $Ctx auth can-i get pods -n $Ns --as=$Sa @Groups                      # no
kubectl --context $Ctx auth can-i list deployments.apps -n $Ns --as=$Sa @Groups         # no
kubectl --context $Ctx auth can-i watch pods -n $Ns --as=$Sa @Groups                    # no
kubectl --context $Ctx auth can-i create pods --subresource=exec -n $Ns --as=$Sa @Groups # no
foreach ($v in 'get','list','watch') {
  kubectl --context $Ctx auth can-i $v secrets -n $Ns --as=$Sa @Groups                 # no
}
foreach ($v in 'create','update','patch','delete','deletecollection') {
  kubectl --context $Ctx auth can-i $v deployments.apps -n $Ns --as=$Sa @Groups         # no
}
kubectl --context $Ctx auth can-i create rolebindings.rbac.authorization.k8s.io -n $Ns --as=$Sa @Groups # no
kubectl --context $Ctx auth can-i --list -n $Ns --as=$Sa @Groups
```

RBAC es aditivo. Investigar cualquier permiso de recursos inesperado, incluidos los aportados por otros bindings de la cuenta o de sus grupos. Un error de impersonación deja la comprobación pendiente. Tras el cambio verificar `kubectl --context $Ctx -n atlas-wrapper rollout status deployment/backend`, la identidad del pod, la presencia y legibilidad de los tres archivos bajo el UID del backend y `/api/ready`. Usar pruebas de existencia/lectura sin imprimir el contenido del token. La matriz acredita autorización; la conectividad, la confianza TLS y la renovación requieren una comprobación posterior en el clúster.

Para revertir, revocar el RoleBinding del piloto, restaurar el template anterior del backend desde su configuración gestionada y esperar readiness. Retirar el Role del destino y, una vez sin consumidores, el ServiceAccount dedicado. Conservar namespace, datos y la cuenta principal.
