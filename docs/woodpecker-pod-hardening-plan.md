# Endurecimiento nativo de pods Woodpecker 3.18 en K3s

2026-11-25. **Protecciones instaladas por el operador; routing canario todavía
propuesto, sin desplegar.** Inventario confirmado: K3s `v1.37.2+k3s1`, ARM64;
MAP/VAP v1, PSA Restricted, cuotas, NetworkPolicy y RBAC canarios instalados;
pruebas de admisión satisfactorias. Namespace `woodpecker-students-canary`,
SA `atlas-ci-runner` con automount=false y NetworkPolicy `deny-all-canary`.
No hay Kyverno. PVC local-path y BuildKit rootless permanecen en el diseño.

Woodpecker **v3.18.0** tiene un único agente activo: `woodpecker-agent-0`, **ID 1**,
sin `WOODPECKER_AGENT_LABELS` explícitas, backend Kubernetes en `woodpecker`.
Esta continuación no consultó ni modificó el clúster, ni hizo commits. Los
resultados reales de admisión son información del operador, no pruebas nuevas
ejecutadas aquí. No reaplicar `00-foundation.yaml`: propone otra NetworkPolicy.

## Decisión y alcance

Namespace `woodpecker-students-canary` + **MAP para mutar, VAP para rechazar y
Pod Security Admission Restricted v1.37**. Sin motores externos ni webhooks.
Se sustituyen las propuestas y pruebas Kyverno. Se conservan cuotas, límites y
NetworkPolicy deny-all; un namespace por sí solo no impone identidad ni seguridad.

Las políticas cluster-scoped exigen el namespace exacto en `matchConditions`;
sus bindings seleccionan `kubernetes.io/metadata.name`, label del namespace
mantenido por Kubernetes. No dependen de labels del pod. `failurePolicy: Fail`;
VAP con `validationActions: [Deny]`. `woodpecker` y `atlas-ci-test` quedan fuera.
No hay excepciones por nombre de paso, imagen o etiqueta.

Mantener `WOODPECKER_BACKEND_K8S_SERVICE_ACCOUNT_NAME_ALLOW_FROM_STEP=false`.
No modificar ninguna cuenta `default`. La **SA namespaced existente**
`woodpecker-students-canary/atlas-ci-runner` queda sin token ni RoleBinding: no puede
referenciarse la SA existente desde otro namespace. La existente queda intacta.

## Orden de admisión y retirada efectiva del token

El [orden oficial de Kubernetes v1.37.2](https://github.com/kubernetes/kubernetes/blob/v1.37.2/pkg/kubeapiserver/options/plugins.go)
sitúa ServiceAccount antes de MAP, después MutatingAdmissionWebhook y luego VAP.
La cadena realiza primero la fase mutante y después la validante: no confundir
la posición de PodSecurity en la lista con la ejecución de su validación.
[ServiceAccount](https://github.com/kubernetes/kubernetes/blob/v1.37.2/plugin/pkg/admission/serviceaccount/admission.go)
puede haber inyectado volumen y mounts antes de MAP. Poner automount=false
**no elimina esa inyección**.

`10-identity.map.yaml` usa un único JSONPatch CEL, no un merge ApplyConfiguration:

1. Fija `serviceAccountName` y su alias `serviceAccount` a `atlas-ci-runner`,
   automount=false y `enableServiceLinks=false`.
2. Encuentra por **contenido** todos los volúmenes projected con una fuente
   `serviceAccountToken`, aunque no se llamen `kube-api-access-*`.
3. Filtra físicamente sus mounts en containers, initContainers y
   ephemeralContainers, usando índices originales con `transformList`. Preserva
   las demás propiedades y mounts del workspace.
4. Sustituye la lista de volúmenes sin esos elementos. Una proyección mixta
   token/CA/downwardAPI se elimina completa. Los mounts se calculan antes de
   retirar los volúmenes; la lista de nombres no se pierde entre mutaciones.

JSONPatch permite retirar elementos de listas atómicas; ApplyConfiguration no
ofrece esa garantía. `reinvocationPolicy: IfNeeded` y parche idempotente. No se
asume un número de reinvocaciones ni que MAP sea el último mutador. VAP exige
ausencia de proyecciones/Secrets y mounts colgantes: cualquier token reintroducido
después causa rechazo final, aunque no vuelva a limpiarse.
[Semántica MAP](https://kubernetes.io/docs/reference/access-authn-authz/mutating-admission-policy/).

MAP sólo trata CREATE para no modificar campos inmutables de pods existentes.
VAP trata CREATE/UPDATE de `pods` y `pods/ephemeralcontainers`, sin `pods/status`.
Debug está prohibido: su fixture de mutación prueba cobertura de mounts, no que
un CREATE con ephemeralContainers sea válido. La admisión no sanea pods ya
persistidos; cualquier canario inseguro preexistente debe drenarse antes de abrir
el routing. Conservar la evidencia del orden y saneamiento en las pruebas de
admisión satisfactorias reportadas por el operador.

## Archivos propuestos

En [proposals/woodpecker-hardening](proposals/woodpecker-hardening/README.md):

| Archivo | Función |
|---|---|
| `00-foundation.yaml` | Namespace, SA runner sin permisos/token, PSA Restricted v1.37, cuotas, límites y deny-all. |
| `10-identity.map.yaml` | MAP + binding; identidad fija y retirada física de tokens/mounts. |
| `20-guard.vap.yaml` | VAP + binding; identidad final, creador, contenedores, imágenes y volúmenes. |
| `30-storage.vap.yaml` | VAP + binding; PVC local-path/RWO/Filesystem, sin prebinding en CREATE, selector, clone ni importación. |
| `40-agent-rbac.proposed.yaml` | Role/RoleBinding sólo canario para el agente separado; sin Secrets, exec/attach, RBAC ni comodines. |
| `41-agent-identity.proposed.yaml` | Nueva SA `woodpecker/atlas-canary-agent`, con token para llamar al API; distinta del runner. |
| `50-agent-canary.env.example` | Referencia de entorno del agente separado, sincronizada con 60. |
| `60-agent-configmap.proposed.yaml` | Configuración no secreta, repo exacto y labels obligatorias. |
| `61-agent-deployment.proposed.yaml` | Deployment independiente en woodpecker, cero réplicas, SA propia y Secret externo. |
| `62-routing-smoke.workflow.proposed.yaml` | Workflow manual benigno del repo canario; no es un recurso Kubernetes. |
| `tests/`, `validate-offline.ps1` | Fixtures y evaluación nativa offline; nunca aplicar fixtures. |

`registry.invalid` y sus digests son fixtures no desplegables. Revisar allowlist
de imágenes ARM64 de checkout, BuildKit y helper, sustituir y repetir pruebas
antes de un canario real. **No aplicar recursivamente el directorio**.

VAP exige como creador de pods/PVCs a
`system:serviceaccount:woodpecker:atlas-canary-agent`. El agente y su token
permanecen fuera del namespace de trabajo. El runner no recibe permisos.
UPDATE de PVC permite `volumeName` para el binding normal del controlador;
RBAC e invariantes del API siguen siendo necesarios.

PSA aplica su catálogo Restricted versionado; VAP añade Linux, sin debug/PID
compartido, host networking/PID/IPC/puertos, nodeName ni runtimeClass. Exige UID
no root, sin privilegios/escalación/capacidades añadidas, seccomp RuntimeDefault
y sin AppArmor Unconfined, también en init containers. Prohíbe envFrom,
Secret/ConfigMap en env, imagePullSecrets y volúmenes distintos de PVC/emptyDir.
Un Secret arbitrario se rechaza; no se considera seguro por haber retirado tokens.

## Routing canario aislado

La ausencia de labels explícitas **no significa ausencia de filtros**. El
[agente 3.18.0](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/cmd/agent/core/agent.go)
añade por defecto `repo=*`, `hostname=<hostname>`, `platform=<plataforma real>` y
`backend=<backend real>`, y después superpone las labels configuradas. El servidor
añade/restringe `org-id` según el alcance del registro del agente.
[RPC](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/rpc/rpc.go),
[modelo Agent](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/model/agent.go).

Por tanto, ID 1 puede consumir cualquier repo accesible que coincida con sus
demás labels. `repo=*` **no** satisface una label ausente como `atlas-canary`.
El [scheduler 3.18.0](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/scheduler/filter.go)
exige todas las labels no vacías del workflow; las vacías se ignoran. Una label
de agente con prefijo `!` exige presencia y coincidencia exacta en el workflow.
No basar aislamiento en puntuaciones o preferencia entre dos agentes elegibles.

Mantener ID 1 y `atlas-ci-test` intactos. Preparar **otro registro y agente**
`atlas-canary-agent` en `woodpecker`, con SA propia y workloads en
`woodpecker-students-canary`. El nuevo ID se asigna al registrarlo: nunca copiar
el ID 1, su token, agent.conf, selector ni almacenamiento.

Labels del nuevo agente (50 y 60):

```text
repo=REPLACE_OWNER/REPLACE_CANARY_REPO,!repo=REPLACE_OWNER/REPLACE_CANARY_REPO,!atlas-canary=native-v1
```

`repo=...` sustituye explícitamente el comodín predeterminado. `!repo=...` añade
rechazo si falta la identidad de repo; ambos deben tener exactamente el mismo
valor. El servidor sobrescribe `repo` y `org-id` **después** de copiar las labels
del workflow, usando el repositorio real: no se confía en `labels.repo` del alumno.
[pipelineTasks](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/pipeline/queue.go),
[ApplyLabelsFromRepo](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/model/task.go).

Usar `WOODPECKER_AGENT_LABELS`. `WOODPECKER_FILTER_LABELS` **sí existe como alias
obsoleto en 3.18.0**; no es un segundo filtro ni debe configurarse simultáneamente.
[flags exactos](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/cmd/agent/core/flags.go).
No sobrescribir platform/backend en las labels del agente: que reflejen el
backend real. El Deployment exige nodo Linux/ARM64 y backend Kubernetes.

Cada workflow canario, incluidos los auxiliares, debe declarar explícitamente:

```yaml
labels:
  atlas-canary: native-v1
  platform: linux/arm64
  backend: kubernetes
```

**Límite sin modificar ID 1:** un workflow del repo canario sin `atlas-canary`,
o con valor vacío, puede ejecutarse en ID 1. No puede impedirse desde el nuevo
agente. Sólo permitir un repo controlado por el operador y verificar **todos los
workflows renderizados** antes de encolarlos. El preflight local rechaza omisión,
valor vacío, versión incorrecta o selectores adicionales; no intercepta el servidor
ni sustituye autorización. No añadir defaults globales al servidor para resolverlo.

El generador actual `services/atlas-ci-config/src/pipeline.rs` sólo incluye
`platform: linux/arm64`: **todavía no cumple este contrato de routing**. No se
modifica en esta tarea. No usarlo para lanzar pruebas canarias del Wrapper hasta
una integración posterior explícita. Para este piloto usar únicamente el smoke
manual controlado, verificando la configuración final que realmente recibe la
cola; si una Extension lo reemplaza y pierde las labels, detenerse. No activar
modo exclusivo, Atlas CI ni cambiar la Extension global.

### Manifiesto independiente

60 es un ConfigMap no secreto; 61 un Deployment `woodpecker/atlas-canary-agent`
con `replicas: 0`, estrategia Recreate y selector propio. No tiene Service,
Ingress, hostPath, socket Docker ni PVC nuevo. Usuario 1000, root filesystem
de sólo lectura, seccomp RuntimeDefault y capabilities eliminadas.

El agente de control necesita su token Kubernetes; sus pods de trabajo siguen
sin token en el namespace canario. El token de Woodpecker se monta desde el
**Secret externo** `woodpecker/atlas-canary-agent-credentials`, clave
`agent-secret`, y se lee mediante `WOODPECKER_AGENT_SECRET_FILE`. No hay manifiesto
Secret ni valor en el repositorio. Registrar previamente un agente con token
individual, nunca reutilizar el token maestro. La
[autenticación 3.18.0](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/rpc/auth_server.go)
busca el agente por su token individual. `agent.conf` está en un emptyDir propio;
una recreación debe recuperar el mismo registro por token, a comprobar en el
canario. No configurar ruta vacía (modo stateless) ni compartir estado con ID 1.

Conectividad necesaria del agente: API Kubernetes, DNS si lo necesita y endpoint
gRPC del servidor. Se propone TLS con verificación; confirmar host/puerto/CA
reales, sin cambiar servidor ni desactivar validación automáticamente. No necesita
credenciales NAS. La NetworkPolicy de workloads no se abre para este smoke:
`skip_clone: true`, sin fetch, build ni push. Kubelet descarga las imágenes.

Marcadores antes de arrancar: repo completo (no URL, mismo valor en ambos
filtros), endpoint gRPC, digest ARM64/index de agente **v3.18.0**, helper y probe
permitidos por la VAP instalada. No aplicar las allowlists ficticias del repo
sobre las políticas que ya validó el operador. Confirmar SA/RBAC instalados para
`woodpecker/atlas-canary-agent`, alcance org del nuevo registro y permisos mínimos.

El smoke usa `backend_options.kubernetes.securityContext` compatible con
[3.18.0](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/pipeline/backend/kubernetes/backend_options.go),
sin delegar SA ni habilitar `ALLOW_FROM_STEP`. El
[helper de permisos](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/pipeline/backend/kubernetes/pod.go)
también necesita imagen permitida. Una denegación PSA/VAP/RBAC se registra como
fallo de ejecución, no como fallo de selección ni motivo para ampliar permisos.

### Matriz de pruebas

Con ARM64/Kubernetes y alcance org compatible; ID 1 sin custom labels efectivas:

| Caso | ID 1 | Nuevo agente | Validación |
|---|---|---|---|
| `atlas-ci-test` con configuración actual | Elegible | Rechaza | Piloto real antes/después, mismo ID y namespace. |
| Repo canario + label exacta + plataforma/backend | Rechaza | Elegible | Smoke manual, registrar workflow ID, agent ID y UID/namespace de pods. |
| Repo canario sin label o con valor vacío | **Elegible** | Rechaza | Sólo simulación/preflight negativo: no encolarlo en el clúster. |
| Segundo workflow del canario sin selector | **Elegible** | Rechaza | Preflight de todos los workflows, no sólo el principal. |
| Otro repo con label canaria | Rechaza | Rechaza | Simulación; prueba real futura debe quedar pendiente y cancelarse. |
| Otro repo falsifica `labels.repo` | Rechaza | Rechaza | El servidor impone repo real; simulación offline. |
| Label `native-v2`, plataforma amd64 o hostname del agente viejo | Rechaza | Rechaza | Simulación, sin espera indefinida en la cola real. |
| Falta repo canónico | Rechaza | Rechaza | Caso sintético para `!repo`. |
| Agente nuevo detenido con workflow bien etiquetado | Rechaza | No disponible | Debe quedar pendiente; cancelar, nunca quitar selector. |
| Recreación del nuevo pod, ya sin trabajos activos | Sin cambios | Mismo registro individual | Comprobar ID distinto de 1, mismos filtros y namespace. |

### Secuencia futura de validación e instalación reversible

**No ejecutada aquí.** No modificar agente ID 1 ni recursos de admisión existentes.

1. Verificar por UI los campos no sensibles de ID 1: nombre, versión, backend,
   plataforma, custom labels y alcance org. Revisar posibles flags CLI/alias y
   defaults de workflows sin volcar el entorno ni JSON completo del agente
   (puede contener token). Guardar referencia de un run satisfactorio de
   `atlas-ci-test`. Si hay filtros efectivos distintos del inventario, detenerse.
2. Completar marcadores en 50/60/61/62 y revisar todos los YAML finales del smoke.
   Un operador registra el nuevo agente con credencial individual y la suministra
   mediante su gestor de secretos; no pegarla en terminal, logs ni documentos.
   No arrancar con colas canarias preexistentes sin revisar.
3. Desde la raíz del repo, validar localmente:

   ```powershell
   node --test scripts/tests/woodpecker-routing.test.mjs scripts/tests/woodpecker-hardening-plan.test.mjs
   node scripts/validate-woodpecker-canary-routing.mjs docs/proposals/woodpecker-hardening/62-routing-smoke.workflow.proposed.yaml
   ```

   Pasar también **cada workflow renderizado real** al segundo comando. El
   preflight sólo valida routing, no imágenes ni el resto del contenido.
4. Con contexto confirmado, validar únicamente los nuevos recursos:

   ```powershell
   $ctx = 'REPLACE_K3S_CONTEXT'
   $p = 'docs/proposals/woodpecker-hardening'
   kubectl --context $ctx apply --dry-run=server --validate=strict -f "$p/60-agent-configmap.proposed.yaml" -o yaml
   kubectl --context $ctx apply --dry-run=server --validate=strict -f "$p/61-agent-deployment.proposed.yaml" -o yaml
   ```

   Exigir éxito en ambos; el dry-run no comprueba existencia/valor del Secret,
   conectividad, imagen descargable ni registro del agente.
5. **Sólo en la ventana de instalación futura autorizada**, aplicar esos dos
   archivos individualmente, conservando cero réplicas:

   ```powershell
   kubectl --context $ctx apply -f "$p/60-agent-configmap.proposed.yaml"
   kubectl --context $ctx apply -f "$p/61-agent-deployment.proposed.yaml"
   ```

   Confirmar digest real, TLS/CA, Secret externo preparado, RBAC y routing final.
   No aplicar 00–41 ni `62` con kubectl. No reaplicar directorios ni fixtures.
6. Con todos los controles anteriores correctos, arrancar **sólo** el nuevo agente:

   ```powershell
   kubectl --context $ctx -n woodpecker scale deployment/atlas-canary-agent --replicas=1
   kubectl --context $ctx -n woodpecker rollout status deployment/atlas-canary-agent --timeout=180s
   ```

   Verificar nuevo ID distinto de 1, hostname, labels efectivas (repo exacto,
   `!repo` y `!atlas-canary`), backend Kubernetes, ARM64 y capacidad 1. Readiness
   sola no demuestra routing. Detenerse si hay otro agente elegible inesperado.
7. Ejecutar únicamente smoke manual revisado. Confirmar asignación al nuevo ID,
   pods en canario con SA runner, sin proyecciones/mounts de token y restricciones
   intactas; inspeccionar objeto, no sólo el chequeo de ruta token del comando.
   Verificar continuidad del piloto en ID 1. No hay publicación NAS ni BuildKit
   en este smoke. Pruebas de indisponibilidad/reinicio sólo después, con cola
   controlada y sin trabajos activos; no ejecutar casos negativos que puedan
   caer en el agente viejo. Conservar resultados no sensibles de cada caso.

Resultado local de esta continuación: **20 pruebas Node correctas** (11 casos de
selección simulada, 4 comprobaciones del paquete/preflight y las 5 estructurales
anteriores); preflight del smoke correcto. El modelo reproduce la selección de
`filter.go` y el repo canónico de `task.go`; no ejecuta el scheduler real ni
demuestra la configuración efectiva del servidor. Los ejemplos aún tienen
marcadores. No se conectó a K3s ni Woodpecker para ejecutar esta matriz.

## Garantías pendientes que MAP/VAP no pueden implementar

- CEL no consulta arbitrariamente otros recursos/API. No prueba pertenencia de
  PVC a run, escritor único ni procedencia OCI/SHA. Mantener correlación confiable
  run/pod/step, plantilla central y publicador aislado; contrato v2 intacto.
- Prohibir referencias Secret no detecta secretos copiados como literales, en
  imágenes o PVC. No introducir credenciales NAS en builder, repos ni namespace.
- El token ligado al pod del recolector propuesto anteriormente es incompatible
  con este namespace sin tokens. Se necesita identidad y correlación protegidas
  fuera de él; sin excepciones por labels/imágenes. PVC no se monta directamente
  entre namespaces. Esta dependencia sigue bloqueando publicación protegida.
- Namespace/RBAC/NetworkPolicy no son una frontera de VM. CEL no prueba CNI,
  kernel, seccomp/AppArmor, sandbox de procesos ni rutas hacia API/NAS/host.
  Mantener deny-all; futuras aperturas sólo a destinos precisos, nunca
  `0.0.0.0/0:443`. El pull de kubelet no atraviesa la egress policy del pod.
- RWO admite varios escritores en un nodo. local-path tiene afinidad de nodo y
  cuotas de reservas, no necesariamente de disco físico. Probar fsGroup, limpieza
  y límites reales sin agotar discos de producción.
- Helper y BuildKit rootless deben funcionar bajo este perfil. Si requieren
  root, privileged, Unconfined o `--oci-worker-no-process-sandbox`, detenerse;
  no eximirlos. Evaluar builder externo aislado en otra fase.
- Administradores de políticas/RBAC/namespace y nodo siguen siendo confiables.
  Alumnos/runner no deben poder editarlos ni alterar SA o políticas de red.

## Etapas de admisión y ejecución (referencia)

El operador informa que las protecciones están instaladas y las pruebas de
admisión fueron satisfactorias. Los pasos 1–6 describen la evidencia que debe
conservarse de esa fase; **no son una orden de reinstalación**. Routing, ejecución
del smoke y compatibilidad BuildKit siguen pendientes; seguir la secuencia
anterior sin ampliar el alcance al agente existente.

1. Guardar inventario no sensible del piloto, labels/configuración de agentes,
   cadena de admisión y webhooks posteriores. Verificar PSA habilitado y sin
   exención del agente; RBAC efectivo del runner y del agente, sin leer Secrets.
2. Revisar placeholders/digests; `kubectl apply --dry-run=server -f <archivo>`
   explícito valida esquema, **no instala ni prueba enforcement**.
3. Con routing cerrado, preparar foundation, MAP/VAP/bindings e identidad/RBAC.
   Verificar `status.typeChecking.expressionWarnings` de VAP vacío y bindings
   efectivos en todos los API servers. No hay transacción de instalación: ningún
   agente/trabajo debe arrancar en la ventana entre recursos. Sin controlador.
4. Bajo identidad del agente, CREATE `dryRun=All` de pod seguro sin SA ni
   automount: dejar que ServiceAccount real inyecte el token. Inspeccionar JSON:
   SA/alias correctos, false, sin projected token ni mount residual, PVC conservado.
   Repetir con nombre de proyección arbitrario y mounts en init, sin tocar default.
5. Dry-run de ataques: privilegios/host/root/seccomp/AppArmor, Secret/env, imagen,
   debug, PVC importado y otro creador. CREATE con token o identidad incorrecta
   puede sanearse por MAP y aceptarse; nunca persistir la credencial. Para probar
   guard final usar UPDATE o reinyección simulada offline; no instalar webhooks
   de prueba en el clúster. No crear pods maliciosos reales.
6. UPDATE y `pods/ephemeralcontainers` con dry-run sobre pod benigno; un fixture
   de debug en CREATE no prueba el subrecurso. `--as` requiere permiso previo de
   impersonación del operador, no ampliar runner. Fuera del canario, comprobar
   ausencia de cambios de estas políticas: otras políticas pueden rechazarlo.
7. Probar matriz de routing y continuidad de atlas-ci-test con su agente actual.
8. Pod canario benigno acotado para UID/fsGroup/PVC/ausencia de token; probes de
   red a destinos controlados, sin credenciales NAS. BuildKit: scratch offline
   y RUN benigno ARM64 sin push, comprobando sandbox. Comandos administrados;
   no conceder exec al alumno. Fallos son condiciones de parada, no excepciones.

## Rollback del routing

Cerrar nuevas solicitudes del repo canario. Marcar **sólo el nuevo registro**
como no programable (`no_schedule`) mediante la interfaz de administración;
cancelar pendientes y dejar terminar/cancelar las ejecuciones activas, verificando
limpieza de pods y PVC por run/UID. No escalar a cero durante un build activo.
Con el agente drenado:

```powershell
kubectl --context $ctx -n woodpecker scale deployment/atlas-canary-agent --replicas=0
```

Confirmar que ID 1 sigue activo y que un workflow bien etiquetado no cae en él.
Para retirar por completo **sólo lo creado en esta fase**, con el agente detenido:

```powershell
kubectl --context $ctx -n woodpecker delete deployment atlas-canary-agent
kubectl --context $ctx -n woodpecker delete configmap atlas-canary-agent-config
```

Revocar únicamente el token/registro nuevo y retirar su Secret mediante el gestor
externo si ya no se necesita. Conservar MAP/VAP, PSA, cuotas, `deny-all-canary`,
namespace y RBAC previamente instalados. No tocar ID 1, su configuración/token,
`atlas-ci-test`, cuentas default ni servidor. Si se conserva el Deployment a cero,
revisar de nuevo filtros y colas antes de reanudarlo. No quitar labels canarias
para conseguir que trabajos pendientes se ejecuten en el agente existente.

## Validación local

El [README del paquete](proposals/woodpecker-hardening/README.md) contiene
reproducción y resultados: **6 grupos/40 subcasos nativos y 5 pruebas
estructurales correctos**, sin fallos. El motor CEL y JSONPatcher oficiales v0.37.2 evalúan
las expresiones reales y comparan objetos completos; no se sustituye CEL por
regex. No se inicia un apiserver ni se ejecutan PSA/RBAC/CNI/CSI/kubelet. Los
fixtures simulan ServiceAccount ya inyectado. La admisión real fue validada por
el operador según el estado actualizado; guardar sus evidencias por caso.
La matriz nueva de routing es simulada; routing efectivo y compatibilidad
rootless todavía requieren las pruebas futuras correspondientes.
