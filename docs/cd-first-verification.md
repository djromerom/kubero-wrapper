# Primera validación de CD con Kubero Operator v0.2.2

CD queda apagado con `ATLAS_CD_ENABLED=false`. La comprobación realizada en el repositorio usa dobles de prueba. La zona provisional es `atlasfy.site`. Atlas deriva un host exacto por proyecto, `atlas-<uuid-sin-guiones>.atlasfy.site`, y lo guarda como dominio del proyecto al verificarlo. El dominio raíz, la ruta del cronómetro y los túneles quedan fuera de las operaciones del Wrapper. Esta fase no publica el subdominio libre del formulario.

El piloto de imagen NAS existente usa una solicitud administrativa, un proyecto autorizado y CD global apagado. [Kit y procedimiento del piloto](../deploy/cd-pilot/README.md)

Para actualizar la imagen de `piloto-cd` con el finalizador Helm, el kit incluye una identidad temporal autorizada para `get` y `update` únicamente sobre esa KuberoApp. El backend relee el objeto completo del API de Kubernetes, conserva UID, metadatos y versión en el PUT y confirma el resultado por lectura independiente. El observador mantiene su RBAC de lectura. La restricción sobre el PUT de Kubero descrita abajo sigue vigente.

## Contrato comprobado en el código del operador

- La plantilla Docker arma `repository:tag`. Atlas conserva el repositorio autorizado y envía `<UUID-CI>@sha256:<digest-del-manifiesto-ARM64>` como tag. El resultado es una referencia OCI fijada. La plantilla copia `spec.imagePullSecrets` al pod. El fallback `kubero-pull-secret` se limita a la estrategia Git. [Deployment web v0.2.2](https://github.com/kubero-dev/kubero-operator/blob/v0.2.2/helm-charts/kuberoapp/templates/deployment-web.yaml)
- El chart renderiza `ingressClassName`, las reglas por host y el backend Service. Atlas solicita clase `traefik`, una regla `Prefix /` y un solo host. El Service debe dirigir el puerto `http` a los pods web del release. El TLS público depende de la ruta ya acordada con infraestructura. [Ingress](https://github.com/kubero-dev/kubero-operator/blob/v0.2.2/helm-charts/kuberoapp/templates/ingress.yaml) · [Service](https://github.com/kubero-dev/kubero-operator/blob/v0.2.2/helm-charts/kuberoapp/templates/service.yaml)
- Para un índice, Atlas conserva el digest raíz en el intento CD y comprueba por contenido el manifiesto hijo Linux/ARM64 y su configuración. Fija ese manifiesto hijo en Kubero. Acepta un `imageID` que identifique el manifiesto hijo o su configuración cuando la especificación del pod contiene la referencia fijada. Si el runtime devuelve únicamente el índice, un formato opaco o hay varias variantes ARM64 candidatas, la verificación queda bloqueada. [Índices OCI](https://github.com/opencontainers/image-spec/blob/v1.1.0/image-index.md)

## Condiciones para una primera prueba autorizada

1. Confirmar el operador y el contexto utilizados por Kubero. El observador usa la API **del clúster del backend**, en el namespace `<pipeline>-<fase>`. Reservar el pipeline, fase, equipo y los nombres generados para Atlas. Confirmar que Traefik y la ruta DNS/TLS existente sirven esos hosts y que ningún Ingress, regla de Cloudflare, página de acceso o respuesta de reserva está capturándolos. La ruta de salud debe llegar a la aplicación sin caché ni redirecciones. Si falta esa cobertura, mantener la prueba bloqueada.
2. Confirmar el Secret de tipo `kubernetes.io/dockerconfigjson` con permiso de pull en ese namespace y configurar **sólo su nombre** en `ATLAS_CD_PULL_SECRET`. Los nodos deben confiar en la CA del NAS. El backend necesita lectura del repositorio y la CA del Registry mediante las variables externas ya utilizadas para CI. El verificador no necesita credenciales de Woodpecker ni del publicador.
3. Validar e instalar el componente opcional de identidad del backend y el RBAC de su destino. La propuesta proyecta el token de la cuenta dedicada `atlas-cd-observer`, la CA y el namespace. Confirmar la matriz de permisos y la conectividad a Kubernetes, Kubero, Registry, DNS y al host por HTTPS. [Archivos y comprobaciones del observador](../deploy/k3s/atlas-wrapper/observer/README.md)
4. Con una aplicación de referencia del operador, comprobar la cadena de UID KuberoApp → Deployment → ReplicaSet → Pod, el propietario del Service y del Ingress, los EndpointSlices y el formato de `imageID` del nodo. Verificar que la configuración de pull y la referencia con digest llegan al pod. Estas consultas orientan la validación manual en un contexto autorizado:

   ```sh
   kubectl -n "$NS" get deployment "$APP-kuberoapp-web" -o jsonpath='{.metadata.ownerReferences} {.metadata.generation} {.status.observedGeneration}'
   kubectl -n "$NS" get pods -l "app.kubernetes.io/instance=$APP-web" -o custom-columns='POD:.metadata.name,IMAGE:.spec.containers[*].image,ID:.status.containerStatuses[*].imageID,PULL_SECRET:.spec.imagePullSecrets[*].name'
   kubectl -n "$NS" get ingress "$APP-kuberoapp" -o jsonpath='{.spec.ingressClassName} {.spec.rules[*].host}'
   kubectl -n "$NS" get endpointslices -l "kubernetes.io/service-name=$APP-kuberoapp"
   ```

5. Comprobar también una actualización sobre un recurso de prueba. Kubero v3.1.1 reconstruye el recurso en su PUT versionado. Si la instalación añade finalizadores, anotaciones o referencias de propietario al KuberoApp que ese PUT descartaría, Atlas bloquea la actualización para conservarlos. Confirmar el UID, la versión y la conservación del Ingress y del Secret entre dos versiones de la aplicación.
6. Registrar esas comprobaciones antes de habilitar los indicadores `ATLAS_CD_DIGEST_PINNING_VALIDATED` y `ATLAS_CD_INGRESS_VALIDATED`. El interruptor de ejecución es independiente. Al habilitarlo en el futuro, el reconciliador examinará la última publicación de **cada** proyecto elegible; usar un entorno de prueba con un único proyecto si se quiere un piloto individual.

## Qué significa disponible

**Desplegado en K3s** significa que el clúster ejecuta la revisión solicitada y sus réplicas están listas con el digest esperado. La sonda HTTPS ocurre después. Su resultado no impide que Kubernetes cree o ejecute esos recursos.

**Disponible** significa que el Wrapper confirmó también el acceso público a esa revisión. Si el rollout está listo y la sonda sigue pendiente o falla, el resumen operativo puede documentarlo como «Desplegado en K3s · acceso público sin confirmar». Esta frase describe la evidencia del piloto. [Resultado del paso 5](ESTADO-CD.md#paso-5--sonda-pública-en-el-wrapper-aislado--14-de-diciembre-de-2026-bogotá)

Atlas exige réplicas actualizadas, listas y disponibles para la generación observada, una revisión web actual, todos los pods seleccionados listos con la imagen correcta y los endpoints del Service apuntando exactamente a esos pods. El backend comprueba la ruta de salud por HTTPS, con TLS verificado, un parámetro único, sin credenciales y sin seguir redirecciones. Repite la observación del rollout después de la respuesta. El estado `available` registra esa verificación puntual. El intervalo y el plazo de verificación de la fase 2 se conservan.
