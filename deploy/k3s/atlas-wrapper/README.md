# Atlas Wrapper: manifiestos pendientes de aplicar

## Habilitar la cuenta institucional Atlas

La pestaña **Usuarios** permite que la cuenta con rol `atlas` conceda y retire el rol `admin` a cuentas ya registradas. Los administradores conservan el panel de clúster y la gestión de proyectos. Las operaciones de cada sesión se autorizan con el rol vigente en PostgreSQL. Cada cambio efectivo desde la pestaña queda registrado en `user_role_changes`.

La migración `019_atlas_user_roles.sql` admite una sola cuenta con rol `atlas`. Una vez aplicada, un operador de PostgreSQL debe asignar ese rol a la cuenta administradora institucional existente y verificada. Desde `psql`, ejecutar el aviso de correo en una línea propia y revisar la fila antes de confirmar la transacción.

```sql
\prompt 'Correo institucional de Atlas: ' correo_atlas
BEGIN;
UPDATE users
SET role = 'atlas', updated_at = NOW()
WHERE email = :'correo_atlas' AND role = 'admin'
RETURNING email, role;
```

Ejecutar `COMMIT;` si devuelve la cuenta institucional con el rol `atlas`. Si no hay filas o la cuenta es distinta, ejecutar `ROLLBACK;` y revisar los roles. Confirmar el acceso de la cuenta institucional a **Usuarios** y conservar al menos una cuenta con rol `admin` para las tareas de operación del clúster. La migración requiere la coordinación de esquema descrita en la [actualización automática](autodeploy/README.md#cambios-de-esquema-y-configuración).

Infraestructura confirmada por el operador: namespace `atlas-wrapper` existente en K3s ARM64, StorageClass `local-path`, Traefik en `kube-system` con `app.kubernetes.io/name=traefik` y Cloudflare Tunnel mediante systemd en `k3s-atlas`. No se ha consultado ni modificado el clúster. Se reutilizan estos recursos; falta la ruta del dominio Atlas en el Tunnel existente. No instala ni cambia Woodpecker, Kubero, el canario, Traefik o cloudflared.

`00-namespace-serviceaccounts.yaml` conserva la declaración del namespace existente y propone su ServiceAccount propio; no implica recrearlo, modificar la cuenta `default` ni sustituir las etiquetas de admisión que ya tenga. Revisar esas etiquetas en la validación futura; no borrar el namespace como instalación o rollback.

## Archivos y orden

| Archivo | Recursos |
| --- | --- |
| `00-namespace-serviceaccounts.yaml` | Declaración del namespace existente y ServiceAccount sin token ni RBAC; referencia a secreto de descarga NAS |
| `10-configmap.yaml` | Variables públicas, CI apagado y configuración principal Nginx; reutiliza el sitio incluido en la imagen |
| `20-postgres.yaml` | Inicialización de rol no superusuario, Service y StatefulSet PostgreSQL 16; PVC de 10 GiB en local-path, retenido |
| `30-redis.yaml` | Configuración, Service y Deployment Redis 7; ACL externa, sin persistencia para Pub/Sub |
| `40-backend.yaml` | Service y Deployment de una réplica, estrategia Recreate, probes y secretos referenciados |
| `50-frontend.yaml` | Service y Deployment Nginx sin root; raíz de solo lectura y `/tmp` temporal |
| `60-ingress.yaml` | Dominio Atlas → frontend por Traefik; origen HTTP privado, HTTPS en Cloudflare |
| `65-networkpolicy.yaml` | Denegación de entrada por defecto; permite Traefik→frontend→backend→PostgreSQL/Redis |

Los Services son internos. Todas las NetworkPolicies pertenecen a `atlas-wrapper`; ninguna selecciona destinos en `kube-system`, Woodpecker o el canario. La selección de namespace y pod de Traefik está en **un mismo elemento `from` (AND)**, no en dos elementos alternativos. Se comprueba el namespace por su etiqueta `kubernetes.io/metadata.name=kube-system` y el pod por `app.kubernetes.io/name=traefik`.

## Red y almacenamiento confirmados

| Origen | Destino | Puerto | Resultado de la configuración local |
| --- | --- | --- | --- |
| Traefik en kube-system | frontend en atlas-wrapper | TCP 80 | Permitido |
| frontend en atlas-wrapper | backend en atlas-wrapper | TCP 3000 | Permitido |
| backend en atlas-wrapper | PostgreSQL en atlas-wrapper | TCP 5432 | Permitido, también para migraciones |
| backend en atlas-wrapper | Redis en atlas-wrapper | TCP 6379 | Permitido, con autenticación adicional |
| Otros pods de kube-system o etiqueta traefik en otro namespace | frontend | TCP 80 | Sin permiso en estas políticas |
| frontend o Traefik | PostgreSQL/Redis | TCP 5432/6379 | Sin permiso en estas políticas |
| Etiquetas idénticas desde Woodpecker/canario | backend/PostgreSQL/Redis | Puertos internos | Sin permiso en estas políticas |

Las políticas propuestas solo aíslan **Ingress**: no bloquean salida a DNS/GitHub ni las conexiones internas anteriores. Las respuestas a conexiones permitidas no necesitan reglas inversas. Las probes exec usan loopback; las HTTP llegan del kubelet del nodo y no necesitan abrir todos los pods de kube-system. Las políticas existentes pueden ampliar permisos o restringir egress; revisar también las que seleccionen Traefik. `hostNetwork`/SNAT y tráfico del nodo requieren validación CNI, no están demostrados por el modelo local. [Semántica oficial de NetworkPolicy](https://kubernetes.io/docs/concepts/services-networking/network-policies/).

El Tunnel de systemd no es un pod seleccionable. Su ruta debe alcanzar **Traefik**, que abre la conexión hacia el frontend; no se añade una excepción de IP de `k3s-atlas` ni acceso directo del Tunnel al backend. El tramo nodo→Traefik no lo regula este paquete. Confirmar que Traefik conserva una identidad de pod reconocible por el CNI; si no, detener la validación sin abrir el frontend a cualquier origen.

PostgreSQL solicita `local-path`, `ReadWriteOnce` y 10 GiB; conserva `whenDeleted: Retain` y `whenScaled: Retain`. No se crea ni modifica la StorageClass. Confirmar su `volumeBindingMode`, `reclaimPolicy`, nodo/espacio disponible y copia de seguridad. Si usa `WaitForFirstConsumer`, un PVC Pending antes de programar el pod puede ser normal. No se fija `nodeName=k3s-atlas` por la ubicación del Tunnel. Un volumen local depende del nodo y no proporciona HA; `Retain` del StatefulSet no protege frente al borrado explícito de PVC/namespace.

## Valores pendientes

Copiar los YAML a `.local/atlas-wrapper/rendered/` y completar allí:

- `REPLACE_ATLAS_HOST`: dominio sin esquema ni ruta; mismo valor en Ingress, FRONTEND_URL y callback GitHub.
- `REPLACE_NAS_REGISTRY` y tags de frontend/backend: sustituir **la referencia completa** por imágenes del NAS verificadas en ARM64, `registro/ruta@sha256:<digest>`. Fijar también PostgreSQL 16 Alpine y Redis 7 Alpine por digest de esas mismas variantes; sus UID se corresponden con ellas.
- Namespace, StorageClass y selectores Traefik ya están resueltos. Quedan por validar capacidad/binding/backups y los valores propuestos de IngressClass `traefik` y entrypoint `web`.
- Opcional para registro de proyectos: completar identificadores de GitHub App y secreto; correo/contraseña no los necesita.

La ruta del Tunnel de systemd en `k3s-atlas` debe conservar Host y alcanzar el entrypoint de Traefik. El manifiesto propone un tramo HTTP privado aún pendiente de validar: comprobar origen/puerto real y que no haya redirección global a HTTPS que produzca bucles. Si el origen debe usar HTTPS, adaptar Ingress y configurar certificado/CA/SNI antes de avanzar; no usar `noTLSVerify`. No crear otro Tunnel ni trasladarlo a Kubernetes. El acceso de los nodos al NAS puede requerir una CA de confianza además del secreto de descarga: eso queda pendiente del operador, no lo modifica este paquete.

## Contrato de secretos externos

No se versionan objetos Secret ni valores. Crear/importar mediante el mecanismo de secretos existente en `atlas-wrapper`:

| Secret | Claves | Relación |
| --- | --- | --- |
| `atlas-postgres` | `admin-password`, `app-password` | Contraseñas diferentes. El administrador `postgres` inicializa; el rol `atlas` posee `kubero_wrapper` y ejecuta migraciones sin superusuario |
| `atlas-backend` | `DATABASE_URL`, `REDIS_URL`, `JWT_SECRET` | `postgres://atlas:<password-URL-encoded>@postgres:5432/kubero_wrapper`; `redis://atlas:<password-URL-encoded>@redis:6379/0`; JWT aleatorio estable |
| `atlas-redis` | `password`, `users.acl` | Misma contraseña que REDIS_URL y su hash en ACL; `password` se usa únicamente para la probe autenticada |
| `atlas-registry-pull` | `.dockerconfigjson`, tipo `kubernetes.io/dockerconfigjson` | Credencial NAS de **solo lectura**, para descarga de imágenes; no es la del publicador CI |
| `atlas-github` (opcional) | `GITHUB_CLIENT_SECRET` | Necesario con GitHub App configurada, no para login local |
| `atlas-kubero` (opcional) | `KUBERO_USERNAME`, `KUBERO_PASSWORD` | Cuenta de Kubero para inventario, accesible solo al contenedor backend |

Formato de `users.acl`, reemplazando `<SHA256_PASSWORD>` por SHA-256 hexadecimal de la contraseña exacta (sin salto final):

```text
user default off
user atlas on #<SHA256_PASSWORD> ~* &* +ping +publish +select +client|setinfo +client|setname
```

Redis no admite conexiones anónimas ni comandos administrativos para `atlas`. Esta ACL permite publicar eventos y configurar la conexión; no habilita almacenamiento de claves ni suscripciones futuras implícitamente. Las URLs deben codificar caracteres reservados de las contraseñas. No añadir variantes `_FILE` a las variables del backend: no las soporta para estos secretos.

Si aún no hay gestor de secretos, se pueden importar archivos privados **fuera de Git** (por ejemplo bajo `.local/atlas-wrapper/secrets/`, con permisos del operador). Ejemplo de validación sin persistir, usando archivos que contienen cada valor exacto:

```powershell
kubectl --context $AtlasContext -n atlas-wrapper create secret generic atlas-backend --from-file=DATABASE_URL=.local/atlas-wrapper/secrets/DATABASE_URL --from-file=REDIS_URL=.local/atlas-wrapper/secrets/REDIS_URL --from-file=JWT_SECRET=.local/atlas-wrapper/secrets/JWT_SECRET --dry-run=client -o yaml | kubectl --context $AtlasContext apply --dry-run=server -f -
kubectl --context $AtlasContext -n atlas-wrapper create secret generic atlas-postgres --from-file=admin-password=.local/atlas-wrapper/secrets/pg-admin-password --from-file=app-password=.local/atlas-wrapper/secrets/pg-app-password --dry-run=client -o yaml | kubectl --context $AtlasContext apply --dry-run=server -f -
kubectl --context $AtlasContext -n atlas-wrapper create secret generic atlas-redis --from-file=password=.local/atlas-wrapper/secrets/redis-password --from-file=users.acl=.local/atlas-wrapper/secrets/users.acl --dry-run=client -o yaml | kubectl --context $AtlasContext apply --dry-run=server -f -
kubectl --context $AtlasContext -n atlas-wrapper create secret generic atlas-registry-pull --type=kubernetes.io/dockerconfigjson --from-file=.dockerconfigjson=.local/atlas-wrapper/secrets/dockerconfig.json --dry-run=client -o yaml | kubectl --context $AtlasContext apply --dry-run=server -f -
```

No imprimir/exportar los YAML resultantes ni usar contraseñas en `--from-literal`. Esta validación requiere namespace existente, igual que los comandos siguientes. El dry-run no instala secretos ni verifica credenciales. Rotar una contraseña del Secret no cambia por sí sola el rol de una base ya inicializada; coordinar ALTER ROLE, Secret y reinicio. Redis y Nginx requieren reinicio al cambiar ACL/configuración (no hay recarga automática).

## Prueba manual del inventario Kubero

El operador confirmó HTTP 200 al listar pipelines con la cuenta de Kubero `atlas-wrapper`. El backend obtiene su propio JWT por `POST /api/auth/login` y lo conserva en memoria. La prueba requiere una imagen ARM64 del backend que incluya el cliente y ambas rutas administrativas.

1. En el namespace Kubernetes `atlas-wrapper`, preparar un Secret Opaque dedicado llamado `atlas-kubero`. Guardar el usuario y su contraseña en dos archivos privados fuera de Git, en UTF-8 sin BOM ni salto de línea final. En PowerShell, con el contexto confirmado y `$SecretDir` apuntando a ese directorio, el siguiente comando **crea solo el Secret nuevo**. Si el nombre ya existe, detenerse y verificar su procedencia. Ejecutarlo únicamente al habilitar la prueba.

   ```powershell
   kubectl --context $AtlasContext -n atlas-wrapper create secret generic atlas-kubero --from-file="KUBERO_USERNAME=$SecretDir/KUBERO_USERNAME" --from-file="KUBERO_PASSWORD=$SecretDir/KUBERO_PASSWORD"
   ```

2. Incorporar al Deployment renderizado las dos referencias de `40-backend.yaml`. Validar con `kubectl --context $AtlasContext apply --dry-run=server -f .local/atlas-wrapper/rendered/40-backend.yaml` y revisar que la imagen y las referencias actuales de GitHub, PostgreSQL, Redis y JWT de Atlas sean las esperadas. En la ventana autorizada, actualizar únicamente el backend y esperar a que esté listo. La estrategia `Recreate` implica una interrupción breve. Si las referencias ya estaban instaladas, recrear el pod tras crear o rotar el Secret para recargar las variables.

3. Con ambas variables ausentes, Atlas arranca y devuelve 503 al administrador que consulte el inventario. **Configurar las dos claves juntas**. Una configuración parcial impide el arranque. Verificar que el backend alcance por DNS y TCP 2000 a `kubero.kubero.svc.cluster.local`; la cuenta de Kubero debe tener lectura de pipelines y acceso a los grupos previstos.

4. Consultar ambas rutas con un **JWT de sesión de Atlas con rol `admin`**. En PowerShell 7, usando el origen HTTPS real de Atlas en `$AtlasUrl`:

   ```powershell
   $AtlasToken = Read-Host 'JWT de administrador de Atlas' -AsSecureString
   $inventory = Invoke-RestMethod "$AtlasUrl/api/admin/kubero/pipelines" -Authentication Bearer -Token $AtlasToken
   $inventory.items | Select-Object name
   # Si hay pipelines, comprobar las aplicaciones por fase de uno visible.
   if ($inventory.items.Count -gt 0) {
     $pipeline = [Uri]::EscapeDataString($inventory.items[0].name)
     Invoke-RestMethod "$AtlasUrl/api/admin/kubero/pipelines/$pipeline/apps" -Authentication Bearer -Token $AtlasToken
   }
   Remove-Variable AtlasToken
   ```

   Esperar HTTP 200 en ambas lecturas con un pipeline visible. Atlas devuelve 401 sin sesión válida y 403 a un desarrollador autenticado. El JWT del servicio Kubero pertenece al intercambio interno del backend. Como comprobación posterior al reinicio, verificar `/api/ready` con `db=true`, la conexión Redis y el flujo habitual de GitHub OAuth.

## Validación sin desplegar

La identidad de observación CD y el RBAC del namespace piloto se preparan por separado. [Instalación controlada del observador](observer/README.md). Para registros y actualizaciones por push, ver [despliegue automático en el namespace dedicado](cd-projects/README.md).

Desde la raíz del repositorio, con dependencias de `scripts` instaladas:

```powershell
node --test scripts/tests/atlas-k3s.test.mjs
node scripts/validate-atlas-k3s.mjs --allow-placeholders
# Tras completar imágenes por digest y valores en la copia privada:
node scripts/validate-atlas-k3s.mjs .local/atlas-wrapper/rendered
```

El validador es estático; no sustituye el esquema ni la admisión del API server. Elegir explícitamente el contexto real:

```powershell
$AtlasContext = 'REPLACE_K3S_CONTEXT'
kubectl --context $AtlasContext get nodes -L kubernetes.io/arch
kubectl --context $AtlasContext get storageclass
kubectl --context $AtlasContext get ingressclass
kubectl --context $AtlasContext get namespace atlas-wrapper
kubectl --context $AtlasContext get namespace atlas-wrapper kube-system --show-labels
kubectl --context $AtlasContext get storageclass local-path -o yaml
kubectl --context $AtlasContext -n kube-system get pods -l app.kubernetes.io/name=traefik -o wide --show-labels
kubectl --context $AtlasContext -n kube-system get pods -l app.kubernetes.io/name=traefik -o custom-columns='NAME:.metadata.name,HOSTNETWORK:.spec.hostNetwork,NODE:.spec.nodeName'
kubectl --context $AtlasContext -n kube-system get service traefik -o yaml
kubectl --context $AtlasContext -n atlas-wrapper get networkpolicy -o yaml
kubectl --context $AtlasContext -n kube-system get networkpolicy -o yaml
kubectl --context $AtlasContext apply --dry-run=server -f .local/atlas-wrapper/rendered/00-namespace-serviceaccounts.yaml
kubectl --context $AtlasContext apply --dry-run=server -f .local/atlas-wrapper/rendered/10-configmap.yaml
kubectl --context $AtlasContext apply --dry-run=server -f .local/atlas-wrapper/rendered/20-postgres.yaml
kubectl --context $AtlasContext apply --dry-run=server -f .local/atlas-wrapper/rendered/30-redis.yaml
kubectl --context $AtlasContext apply --dry-run=server -f .local/atlas-wrapper/rendered/40-backend.yaml
kubectl --context $AtlasContext apply --dry-run=server -f .local/atlas-wrapper/rendered/50-frontend.yaml
kubectl --context $AtlasContext apply --dry-run=server -f .local/atlas-wrapper/rendered/60-ingress.yaml
kubectl --context $AtlasContext apply --dry-run=server -f .local/atlas-wrapper/rendered/65-networkpolicy.yaml
```

El namespace ya existe: la secuencia no requiere crearlo. Si las lecturas muestran otro estado, detenerse y comprobar contexto; no recrear recursos automáticamente. Confirmar que el selector devuelve los pods Traefik esperados y la etiqueta de namespace coincide. El nombre de Service `traefik` es una referencia a verificar; no se modifica. Un dry-run no comprueba credenciales, arranque, binding del PVC ni conectividad CNI. No aplicar el directorio completo.

Con los YAML versionados actuales se pueden preparar estos dry-runs independientes, sin resolver dominio o imágenes, porque esos dos archivos ya no contienen placeholders (comandos no ejecutados):

```powershell
kubectl --context $AtlasContext apply --dry-run=server -f deploy/k3s/atlas-wrapper/20-postgres.yaml
kubectl --context $AtlasContext apply --dry-run=server -f deploy/k3s/atlas-wrapper/65-networkpolicy.yaml
```

La instalación posterior seguirá requiriendo digests y secretos. Para la prueba real de red, después de un despliegue autorizado, verificar cada fila permitida de la matriz, resolución DNS, probes, y rechazo de accesos desde pods de prueba sin las etiquetas permitidas dentro de `atlas-wrapper`. No ejecutar cargas de prueba en Woodpecker/canario. No usar únicamente port-forward para concluir que NetworkPolicy funciona: no reproduce el origen Traefik→frontend. Revisar además la ruta pública a través del Tunnel existente; las pruebas locales no verifican ese recorrido.

## Prueba local reproducible

Requiere Docker Desktop Linux, Node y dependencias de `scripts`; solo usa contenedores temporales con red interna, sin publicar puertos. Un cliente Node temporal comprueba HTTP desde esa misma red. No lee `.env`, kubeconfig, credenciales reales ni llama al NAS/CI. Construcciones locales, sin push:

```powershell
docker --context desktop-linux build -f scripts/proofs/atlas-wrapper/Dockerfile.test -t atlas/wrapper-k3s-test:local backend
docker --context desktop-linux build -t atlas/wrapper-k3s-frontend-test:local frontend
node scripts/proofs/atlas-wrapper/smoke.mjs
```

La imagen de pruebas ejecuta `cargo test --locked` y compila el backend; no es la imagen de producción. El script usa los scripts/configuración extraídos de los YAML, PostgreSQL 16 y Redis 7, comprueba autenticación, 14 migraciones como rol no superusuario, readiness 200→503→200, liveness 200 durante caída, cuenta conservada al recrear PostgreSQL con el mismo volumen, JWT válido tras recrear backend, SPA/proxy Nginx sin root y cero ejecuciones CI. Borra exclusivamente contenedores/red/volumen temporales que él genera. No demuestra reglas CNI, fsGroup, admisión, Traefik/Tunnel ni ejecución ARM64 cuando el host es AMD64.

Resultado previo del 2026-11-25: prueba completa satisfactoria en Docker Desktop AMD64. Backend compilado/probado y frontend construido, sin publicar imágenes. Para acelerar la compilación local se reutilizó la imagen de herramientas ya existente con `--build-arg RUST_TEST_BASE=atlas/ci-wrapper-test:local`; el comando sin ese argumento usa Rust Bookworm y no depende de ese caché. El build frontend reportó tres alertas npm pendientes de revisión; no se modificaron dependencias automáticamente.

Actualización con la infraestructura confirmada: **11 pruebas estáticas pasan**, incluidos 22 casos de tráfico (4 permitidos y 18 rechazados), local-path y selectores Traefik AND. Se analizaron los 20 recursos sin modificar los placeholders restantes ni los secretos. No se repitió la compilación/prueba Docker porque esta actualización solo cambia manifiestos, documentación y validaciones locales; tampoco se ejecutó kubectl ni se probó la red del clúster.

## Migraciones, persistencia y avance posterior

- Aplicar primero identidad/configuración/secretos y políticas de red, luego PostgreSQL/Redis, backend, frontend y finalmente Ingress/ruta de Tunnel, **solo tras autorización de despliegue**. Una réplica y Recreate impiden dos backends simultáneos durante actualización normal; aceptar breve interrupción.
- PostgreSQL inicializa `atlas` y la base únicamente con PGDATA vacío. SQLx aplica `001`–`014` al arrancar el backend antes de escuchar; la startupProbe tolera hasta 10 minutos. Si el proceso falla por DB/migración se reiniciará, no ocultar el error. No existe Job de migración separado.
- Antes de importar datos, respaldar y revisar migraciones históricas. Verificar `_sqlx_migrations` con 14 entradas exitosas; no editar versiones previas. La extensión `uuid-ossp` debe estar disponible. No borrar un volumen parcialmente inicializado sin diagnosticarlo y sin autorización.
- Después de una instalación autorizada, crear una cuenta de prueba; registrar UID del PVC y usuario. Reiniciar únicamente `postgres-0` y backend; comprobar mismo PVC, cuenta, login/JWT y esquema. La prueba **no consiste en borrar el PVC**. Las probes deben retirar el backend de endpoints durante caída de DB sin disparar su liveness.
- Verificar backup lógico (`pg_dump`) y restauración en una base aislada antes de guardar datos reales. El test de reinicio no sustituye una restauración. `Retain` evita borrado automático al escalar/eliminar StatefulSet, pero borrar namespace/PVC sigue siendo destructivo.
- Mantener `ATLAS_CI_ENABLED=false` y `ATLAS_CI_CENTRAL_READY=false`. Con GitHub configurado se pueden registrar proyectos, pero no se ejecuta CI ni despliegue estudiantil. No montar secretos del publicador.

Comprobaciones de solo lectura **para después de un despliegue autorizado**:

```powershell
kubectl --context $AtlasContext -n atlas-wrapper get pods,services,pvc,ingress
kubectl --context $AtlasContext -n atlas-wrapper get pvc data-postgres-0 -o jsonpath='{.metadata.uid}'
kubectl --context $AtlasContext -n atlas-wrapper exec postgres-0 -- psql -U postgres -d kubero_wrapper -c 'SELECT version,success FROM _sqlx_migrations ORDER BY version;'
kubectl --context $AtlasContext -n atlas-wrapper exec postgres-0 -- psql -U postgres -d kubero_wrapper -c "SELECT rolname,rolsuper FROM pg_roles WHERE rolname='atlas';"
kubectl --context $AtlasContext -n atlas-wrapper get configmap atlas-backend -o jsonpath='{.data.ATLAS_CI_ENABLED} {.data.ATLAS_CI_CENTRAL_READY}'
kubectl --context $AtlasContext -n atlas-wrapper port-forward service/backend 13000:3000
# En otra terminal, mientras el port-forward está activo:
Invoke-RestMethod http://127.0.0.1:13000/api/ready
```

Esperar 14 migraciones exitosas, rol atlas sin superusuario, ambos flags false y db=true. Repetir estas lecturas después de los reinicios controlados de aceptación y comparar el UID del PVC. En la fase actual no ejecutar reinicios ni estos accesos al clúster.

Referencias: [probes Kubernetes](https://kubernetes.io/docs/concepts/workloads/pods/probes/), [retención de PVC en StatefulSets](https://kubernetes.io/docs/concepts/workloads/controllers/statefulset/), [inicialización de PostgreSQL oficial](https://hub.docker.com/_/postgres).
