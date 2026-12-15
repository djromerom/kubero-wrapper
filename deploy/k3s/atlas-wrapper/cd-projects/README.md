# Despliegue automático de repositorios

El registro en Atlas inicia CI. La extensión y el publicador centrales producen una
imagen de `linux/arm64`. CD verifica el digest en el Registry, llama a Kubero y
observa el despliegue desde K3s. Los pushes a la rama registrada vuelven a ejecutar
el mismo flujo bajo el mismo proyecto y dominio. El desarrollador solo necesita
vincular GitHub y registrar un repositorio compatible. Atlas lee el puerto TCP
declarado en la imagen ARM64 y usa el puerto 3000 si no hay uno inequívoco.
Conserva el puerto configurado manualmente y el puerto de una aplicación ya
creada durante las actualizaciones por push. La aplicación debe escuchar por
HTTP en ese puerto.

## Antes de habilitarlo en Atlas

1. Preparar en Kubero el pipeline `atlas-proyectos`, fase `production`, con el
   contexto y equipo de Atlas. Usar el namespace `atlas-proyectos-production`.
   Comprobar allí el Secret de pull del NAS, su uso desde un worker ARM64 y que
   Traefik y el túnel existente entreguen el host generado al servicio correcto.
2. Mantener la [identidad del observador](../observer/README.md) y aplicar su
   [overlay de lectura](../observer/targets/atlas-proyectos-production/kustomization.yaml)
   en ese namespace. Revisar [writer.yaml](writer.yaml) en dry-run antes de aplicar.
   Su permiso de parche aplica solo a los KuberoApps de ese namespace dedicado.
   El Wrapper lo usa cuando un PUT de Kubero perdería la metadata protegida por
   Helm. Envía únicamente las dos referencias de imagen con comprobaciones de
   UID y versión. El pipeline de Cronómetro conserva sus permisos actuales.
3. El administrador de la GitHub App habilita el webhook
   `https://atlas.atlasfy.site/api/github/webhook` con el evento `Push`. La App
   necesita acceso a los repositorios elegidos. Configurar el mismo secreto
   aleatorio de al menos 32 caracteres en GitHub y en la clave
   `GITHUB_WEBHOOK_SECRET` del Secret de Kubernetes `atlas-github`. La validación
   HMAC usa el cuerpo original. Un evento válido solo despierta al reconciliador,
   que consulta en GitHub la revisión actual de la rama con la autorización del
   propietario y descarta entregas duplicadas de esa revisión.
4. Desplegar las imágenes actualizadas del Wrapper y comprobar la migración 017.
   Mantener el CI central activo. Configurar los valores
   `ATLAS_CD_KUBERO_PIPELINE=atlas-proyectos`, `ATLAS_CD_KUBERO_PHASE=production` y
   los valores reales de `ATLAS_CD_KUBERO_CONTEXT`, `ATLAS_CD_KUBERO_TEAM` y
   `ATLAS_CD_PULL_SECRET`. Tras comprobar el pinning del operador y el trayecto
   Ingress–Service, habilitar `ATLAS_CD_DIGEST_PINNING_VALIDATED=true`,
   `ATLAS_CD_INGRESS_VALIDATED=true` y `ATLAS_CD_ENABLED=true`. Para una prueba
   acotada usar `ATLAS_CD_CI_PROJECT` con el UUID de un proyecto de prueba. Al
   ampliar, quitar ese UUID y habilitar `ATLAS_CD_ALL_PROJECTS=true`. Con ambos
   valores presentes prevalece el UUID. Revisar las imágenes ya publicadas en
   Atlas antes de ampliar, pues también entran en la reconciliación.

## Prueba de aceptación

Registrar un repositorio compatible desde la interfaz. Confirmar una ejecución
Woodpecker autorizada, el digest ARM64 en el NAS y el mismo digest en el worker.
Hacer un segundo push con un cambio visible en la rama registrada. Comprobar el
nuevo commit y digest en Atlas, la misma aplicación en Kubero y el mismo dominio
público. El proyecto con un error de compilación debe quedar en «Requiere atención».

«Listo» significa que el digest, el rollout y la ruta al servicio están
confirmados dentro de K3s y la sonda pública todavía no pudo confirmarlos.
Atlas seguirá verificando el HTTPS con TLS válido. Solo al conseguir una
respuesta de salud válida la revisión pasa a «Desplegado». La URL de un proyecto
nuevo se guarda en ese momento. Una URL previamente confirmada se conserva en
las revisiones posteriores. La comprobación directa desde Atlas había sufrido
reinicios TLS. Una prueba desde internet comprueba el recorrido externo y puede
dar un resultado distinto al del verificador interno.
