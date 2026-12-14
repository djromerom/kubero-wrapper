# Piloto NAS → Wrapper → Kubero → K3s

**Destino único** `atlas-cd-piloto / production / piloto-cd`. El host es `piloto-cd.atlasfy.site`. El administrador solicita las dos operaciones por la API de Atlas. Kubero crea el pipeline y el operador crea el namespace de la fase. El dominio predeterminado del pipeline contiene un identificador aleatorio de reserva para reconocer su creación tras una respuesta perdida. El Ingress de la aplicación usa siempre el host fijo. El segundo POST comprueba el OCI en el NAS y encola un intento CD con origen `nas_pilot`. Los tres indicadores globales de CI/CD quedan en `false`. El proceso sale con error si se combinan con el piloto. Un fallo de TLS público impide `available`.

## Actualizar sólo el backend de un piloto ya instalado

Usar la PC del profesor para transferir el kit y su SHA-256. Verificar y extraer en un directorio nuevo. En el builder autorizado, ejecutar desde ese directorio:

```bash
python3 migrations.py checksums.tsv  # usar los mismos checksums del piloto instalado (sección 1)
bash build.sh
```

Llevar el nuevo `backend.ref` a Atlas. En el nodo, desde el kit nuevo, con el contexto de K3s confirmado:

```bash
set -euo pipefail
K=(kubectl -n atlas-wrapper)
OLD=$("${K[@]}" get deploy/backend -o jsonpath='{.spec.template.spec.containers[?(@.name=="backend")].image}')
NEW=$(cat backend.ref)
[[ "$OLD" =~ @sha256:[0-9a-f]{64}$ && "$NEW" =~ ^10\.10\.10\.10:5000/atlas/backend@sha256:[0-9a-f]{64}$ && "$NEW" != "$OLD" ]]
printf '%s\n' "$OLD" > backend-anterior.ref
export PROJECT=$("${K[@]}" exec deploy/backend -c backend -- printenv ATLAS_CD_PILOT_PROJECT)
test -n "$PROJECT"
P=(kubectl -n atlas-cd-piloto-production)
PILOT_UID=$("${P[@]}" get kuberoapp piloto-cd -o jsonpath='{.metadata.uid}')
test -n "$PILOT_UID"
"${K[@]}" set image deploy/backend backend="$NEW" --dry-run=server -o name
# Con autorización para actualizar el backend:
"${K[@]}" set image deploy/backend backend="$NEW"
"${K[@]}" rollout status deploy/backend --timeout=5m
kubectl get --raw /api/v1/namespaces/atlas-wrapper/services/backend:http/proxy/api/ready
```

Conservar `ATLAS_CD_PILOT_IMAGE` apuntando al índice completo autorizado (`fc31b572…` en este piloto). Atlas comprueba el manifiesto Linux/ARM64 (`aa8ba2e4…`) en el NAS. Kubero v3.1.1 reconstruye los metadatos en su PUT. Para la aplicación ya vinculada con el finalizador Helm confirmado, el backend utiliza una identidad temporal distinta del observador y hace un GET, un PUT con el UID y la versión leídos en el cuerpo y un GET al API de Kubernetes. Solo cambia los dos campos de imagen. El operador Kubero reconcilia el mismo recurso. El RBAC de Kubernetes limita la identidad a leer y actualizar esta KuberoApp concreta. La restricción a los campos de imagen la impone el backend.

Desde Atlas, con autorización y el mismo contexto, comprobar que los tres recursos dedicados son nuevos. Si alguno ya existe, verificar su procedencia y permisos antes de continuar. Para el primer uso:

```bash
kubectl create --dry-run=server -f writer-rbac.yaml
kubectl create -f writer-rbac.yaml
```

Abrir de nuevo el port-forward de la sección 4 en otra terminal. Para el intento anterior en `blocked` o `failed`, ejecutar desde el kit, con `PROJECT` exportado:

```bash
bash writer-token.sh
python3 wrapper.py deploy
python3 wrapper.py watch
```

El token se solicita por diez minutos, llega por entrada estándar a un archivo privado en el volumen temporal del backend y solo se necesita durante la actualización. Un cambio de Pod o un token vencido requiere volver a ejecutar `writer-token.sh` antes del siguiente reintento autorizado. El proyecto y la credencial de lectura del observador se conservan.

Comprobar la referencia solicitada y la identidad que reporta el runtime:

```bash
test "$PILOT_UID" = "$("${P[@]}" get kuberoapp piloto-cd -o jsonpath='{.metadata.uid}')"
"${P[@]}" get kuberoapp piloto-cd -o jsonpath='{.spec.image.repository}{":"}{.spec.image.tag}{"\n"}'
"${P[@]}" get deploy piloto-cd-kuberoapp-web -o jsonpath='{.spec.template.spec.containers[?(@.name=="kuberoapp-web")].image}{"\n"}'
"${P[@]}" get pods -l app.kubernetes.io/instance=piloto-cd-web -o jsonpath='{range .items[*]}{.metadata.name}{"  "}{.spec.containers[?(@.name=="kuberoapp-web")].image}{"  "}{.status.containerStatuses[?(@.name=="kuberoapp-web")].imageID}{"\n"}{end}'
```

Las referencias de KuberoApp (concatenada), Deployment y Pod deben coincidir exactamente con `10.10.10.10:5000/atlas/cronometro@sha256:<64 hex del hijo>`. Kubero recibe `repository=10.10.10.10:5000/atlas/cronometro@sha256` y `tag=<64 hex del hijo>`. El operador v0.2.2 aporta los dos puntos entre ambos campos. El runtime debe acreditar el hijo o su configuración verificada. Un pod antiguo o un `imageID` del índice impiden declarar `available`.

Al cerrar la prueba o antes del rollback, retirar exclusivamente los recursos de escritura creados en esta actualización:

```bash
kubectl delete -f writer-rbac.yaml
kubectl -n atlas-wrapper exec deploy/backend -c backend -- rm -f /tmp/atlas-cd-pilot-writer/token
```

Para revertir el backend, comprobar que sigue instalada la imagen de `backend.ref`, ejecutar `kubectl -n atlas-wrapper set image deploy/backend backend="$(cat backend-anterior.ref)"` y esperar el rollout. Esto restaura el binario, conserva el estado de la aplicación piloto y utiliza las mismas migraciones.

## 1. Transferencia y preparación

Llevar el archivo `atlas-cd-piloto.tar.gz` y su `.sha256` a **la PC del profesor**. Desde esa PC, con su acceso SSH:

```powershell
scp atlas-cd-piloto.tar.gz atlas-cd-piloto.tar.gz.sha256 root@192.168.1.43:/root/
ssh root@192.168.1.43
```

En Atlas, como operador autorizado, usar Bash para los siguientes bloques. Requieren Python 3.9+, kubectl con el contexto de Atlas, jq, skopeo y espacio privado para un dump de PostgreSQL. El build requiere Docker Buildx ARM64 nativo o con emulación, acceso al NAS y a las dependencias de Rust. Se puede construir en otra máquina autorizada. El kit contiene todo el código necesario.

```bash
set -euo pipefail
umask 077
cd /root
sha256sum -c atlas-cd-piloto.tar.gz.sha256
mkdir -m 700 atlas-cd-piloto-kit
tar xzf atlas-cd-piloto.tar.gz -C atlas-cd-piloto-kit
cd atlas-cd-piloto-kit
kubectl config current-context
kubectl -n atlas-wrapper get deploy/backend
kubectl -n atlas-wrapper exec statefulset/postgres -- psql -XAt -U postgres -d kubero_wrapper \
  -c "SELECT version||' '||encode(checksum,'hex') FROM public._sqlx_migrations WHERE success ORDER BY version" > checksums.tsv
python3 migrations.py checksums.tsv
```

Reservar el **proyecto de prueba** en Atlas. Usar un proyecto gestionado, pendiente, sin dominio, KuberoApp, builds históricos, publicación CI ni historial CD. Si hace falta, registrarlo en el Wrapper con CI apagado. Confirmar en el formulario que el puerto y la ruta de salud corresponden a la imagen, sin servicios asociados ni comandos adicionales. Consultar por API los candidatos con `wrapper.py projects` usando el port-forward de la sección 4. Obtener del operador el **ID de equipo Kubero y nombre exacto de contexto de la fase**. Confirmar que ese contexto apunta al mismo K3s y que la cuenta Kubero tiene lectura y escritura de pipelines/apps en ese destino. El login y el inventario por sí solos sólo acreditan lectura.

Preparar localmente en Atlas un dockerconfigjson con un único `auths["10.10.10.10:5000"].auth` de **sólo lectura**, acceso para las imágenes piloto y de rollback, y el certificado CA real en PEM. El permiso NAS de escritura del builder se gestiona separadamente. Ninguna de estas credenciales viaja con el kit.

```bash
read -rp 'UUID del proyecto Atlas de prueba: ' PROJECT
read -rp 'ID de equipo Kubero: ' TEAM
read -rp 'Contexto Kubero de este K3s: ' KUBERO_CONTEXT
read -rp 'Ruta absoluta del dockerconfigjson de lectura: ' NAS_AUTH
read -rp 'Ruta absoluta de la CA PEM del NAS: ' NAS_CA
export PROJECT TEAM KUBERO_CONTEXT NAS_AUTH NAS_CA
export NAS_CERT_DIR="$(dirname "$NAS_CA")"   # directorio de confianza de skopeo con CA .crt
read -rp 'Imagen NAS autorizada (repositorio:tag o repositorio@sha256:...): ' SOURCE
[[ "$SOURCE" == 10.10.10.10:5000/atlas/* ]]
REPO="${SOURCE%@*}"
[[ "${REPO##*/}" != *:* ]] || REPO="${REPO%:*}"
skopeo inspect --raw --tls-verify=true --authfile "$NAS_AUTH" --cert-dir "$NAS_CERT_DIR" "docker://$SOURCE" > pilot-manifest.json
export PILOT_IMAGE="$REPO@sha256:$(sha256sum pilot-manifest.json | cut -d' ' -f1)"
skopeo inspect --override-os linux --override-arch arm64 --authfile "$NAS_AUTH" --cert-dir "$NAS_CERT_DIR" "docker://$PILOT_IMAGE" | jq -e '.Os=="linux" and .Architecture=="arm64"'
printf '%s\n' "$PILOT_IMAGE"
```

Leer una imagen del repositorio del cronómetro sólo recupera contenido del NAS. El pipeline, namespace, aplicación y host de destino están fijados en el backend. Atlas resuelve el digest autorizado y fija directamente el manifiesto Linux/ARM64 antes de enviarlo a Kubero. Confirmar pull y confianza TLS en **cada nodo elegible** y la cobertura del host piloto en Traefik/Cloudflare.

## 2. Construcción y publicación del backend, tras autorización

En un builder con la CA del NAS y una sesión Docker autorizada **sólo para publicar el backend**, desde el kit extraído:

```bash
python3 migrations.py checksums.tsv
docker buildx inspect --bootstrap
bash build.sh
```

El script publica un tag nuevo, comprueba la arquitectura y escribe el digest inmutable en `backend.ref`. Para un builder fuera de Atlas, llevarle el mismo kit y el `checksums.tsv` generado en Atlas. Devolver únicamente `backend.ref` a `/root/atlas-cd-piloto-kit/` en Atlas. Las credenciales Docker y el dump se quedan en sus máquinas.

## 3. Actualización controlada en Atlas, tras autorización

```bash
cd /root/atlas-cd-piloto-kit
bash access.sh backend
python3 rollout.py plan
python3 rollout.py install
```

`access.sh backend` crea el Secret dedicado `atlas-cd-pilot-reader` y se detiene si ya existe. Tras una ejecución correcta, omitir ese paso al repetir la planificación. El plan valida la identidad del pod, recupera del NAS el digest anterior y compara las migraciones con la base instalada. Si el runtime sólo devuelve un ID sin repositorio, proporcionar `PREVIOUS_DIGEST=sha256:…` del **manifiesto anterior** en el entorno. El plan comprueba la correspondencia con el ID observado. Requiere el PostgreSQL gestionado por este Wrapper, base `kubero_wrapper`, rol `atlas`. Ante otra topología, detenerse antes de instalar.

El plan envía el parche a admisión en dry-run. La instalación exige el mismo Deployment, template y contexto, guarda el dump y el historial de migraciones previo, conserva la cuenta y proyección instaladas, y cambia sólo la imagen, el lector NAS y las opciones del piloto. Los ConfigMaps, Secrets preexistentes y probes mantienen sus referencias. Con `Recreate` habrá una breve interrupción. El binario aplica 015 y 016 al arrancar. Al terminar, comprobar `rollout status` y `/api/ready`. Hasta el POST del administrador no se crea un despliegue piloto nuevo.

## 4. Solicitar el despliegue desde el Wrapper

En una segunda sesión SSH **desde la PC del profesor**, mantener abierto:

```bash
kubectl -n atlas-wrapper port-forward --address 127.0.0.1 svc/backend 18300:3000
```

Volver a iniciar el port-forward si se abrió antes de actualizar el backend. En la sesión de Atlas con las variables exportadas:

```bash
cd /root/atlas-cd-piloto-kit
python3 wrapper.py pipeline
bash access.sh target
python3 wrapper.py deploy
python3 wrapper.py watch
```

El cliente solicita el login Atlas por terminal y conserva el JWT en memoria. El primer comando llama a `POST /api/admin/projects/{uuid}/cd-pilot/pipeline`. El segundo espera a que **Kubero** cree `atlas-cd-piloto-production`, crea la cuenta de la aplicación sin token automático ni permisos, instala el Role/RoleBinding del observador, comprueba permisos y crea `atlas-cd-pilot-pull` allí. Si no aparece el namespace, revisar el operador, la fase y el contexto. No crear el namespace manualmente. Si el Secret ya fue creado correctamente en esta instalación, verificar su tipo y omitir su recreación.

`deploy` llama a `POST /api/admin/projects/{uuid}/cd-pilot/deploy` sin cuerpo. El backend rechaza otra identidad de proyecto y cualquier imagen introducida en el cuerpo. Solicitudes duplicadas en curso o disponibles devuelven el intento existente. Tras `failed` o `blocked`, una nueva solicitud explícita revalida el mismo digest. Tras una respuesta perdida del pipeline, repetir `pipeline` relee y compara su reserva. Si sigue ausente se admite una solicitud explícita al cabo de un minuto. Un resultado incierto que deja una aplicación sin identidad confirmada requiere revisión de sólo lectura antes de continuar. El backend no adopta una aplicación ajena.

`watch` consulta `GET /api/projects/{uuid}/deployment-status`. La cadena esperada es Pipeline → KuberoApp → Deployment/ReplicaSet/Pods y Service/EndpointSlices/Ingress. El render local de los charts oficiales v0.2.2 confirmó el namespace de la fase, una réplica web, cero workers, referencia por digest, Secret de pull, Service y host Traefik. El pod usa la cuenta piloto sin RBAC; el chart no crea Role ni RoleBinding de aplicación. En K3s se verifican UID, digest ARM64 ejecutado, revisión, réplicas, endpoints y HTTPS antes de mostrar **https://piloto-cd.atlasfy.site**. La vista web anterior todavía no muestra el estado del piloto; la API del Wrapper sí lo entrega.

```bash
ns=atlas-cd-piloto-production
kubectl -n kubero get kuberopipelines.application.kubero.dev atlas-cd-piloto
kubectl -n "$ns" get kuberoapps.application.kubero.dev/piloto-cd
kubectl -n "$ns" get deploy,rs,pods,svc,endpointslices,ingress -o wide
curl --fail --max-time 8 -H 'Host: piloto-cd.atlasfy.site' http://10.10.10.1/  # usar la ruta de salud asignada
curl --fail --max-time 8 https://piloto-cd.atlasfy.site/                       # misma ruta
```

Si funciona el origen y falla HTTPS público, registrar el error TLS/DNS por separado. No usar `-k`, no marcar `available` manualmente y no cambiar el túnel o el cronómetro. Tras solucionar la causa, repetir `deploy` si el intento ya terminó con error.

## Rollback del backend

```bash
cd /root/atlas-cd-piloto-kit
python3 rollout.py rollback
```

El rollback exige que siga instalado exactamente el template autorizado del piloto. Restaura la imagen anterior por digest y las referencias originales del pod. Para que el SQLx anterior pueda arrancar tras 015/016, `PGOPTIONS` antepone un esquema privado con una copia del historial de migraciones de la versión anterior. Los datos de aplicación siguen en `public`; no se restauran dumps sobre la base viva. La prueba de PostgreSQL reproduce esta selección con un migrador anterior. Conservar `/root/atlas-cd-rollout/`, incluido el dump privado; no enviarlo por chat. Una promoción posterior debe volver al historial público. Si hubo otro rollout, detenerse y revisar el diff. Las aplicaciones ya creadas continúan en su namespace; retirar la aplicación piloto es una operación independiente.

[Creación de aplicaciones en Kubero v3.1.1](https://github.com/kubero-dev/kubero/blob/v3.1.1/server/src/apps/apps.controller.ts) · [Operaciones de Kubernetes de Kubero](https://github.com/kubero-dev/kubero/blob/v3.1.1/server/src/kubernetes/kubernetes.service.ts) · [Deployment web del operador v0.2.2](https://github.com/kubero-dev/kubero-operator/blob/v0.2.2/helm-charts/kuberoapp/templates/deployment-web.yaml)
