# Telemetría de K3s en Atlas

El panel **Clúster** usa la sesión de administrador del Wrapper. Lee el estado `Ready`, el rol y la arquitectura del inventario de Kubernetes. Lee CPU y memoria de Metrics Server y las presenta como porcentaje de la capacidad del nodo. Si una muestra de CPU o memoria está ausente o tiene más de dos minutos, muestra «Sin datos» para ese recurso.

Antes de aplicar `rbac.yaml`, verifica que el Deployment `atlas-wrapper/backend` usa la cuenta `atlas-cd-observer` y que mantiene el token proyectado. El rol concede listar nodos y muestras de nodos. El backend usa TLS y la identidad proyectada por K3s. La respuesta a la interfaz contiene nombres, roles, arquitectura, estado y porcentajes.

```bash
k3s kubectl apply --server-side --dry-run=server -f rbac.yaml
k3s kubectl apply --server-side -f rbac.yaml
k3s kubectl auth can-i list nodes --as=system:serviceaccount:atlas-wrapper:atlas-cd-observer
k3s kubectl auth can-i list nodes.metrics.k8s.io --as=system:serviceaccount:atlas-wrapper:atlas-cd-observer
k3s kubectl top nodes
```

## Almacenamiento de los nodos K3s

El servicio de `storage/` lee `node.fs` de la API de Kubelet en Atlas, Hyas y Maia. Esa métrica mide el sistema de archivos del nodo reportado por Kubelet. Se publica cada minuto el tamaño usado, la capacidad y la hora de origen en el ConfigMap `atlas-node-storage`. El Wrapper lee únicamente ese ConfigMap y descarta las muestras de almacenamiento de más de tres minutos.

Instala `storage/` con `bash install.sh` en `k3s-atlas`. El colector usa el acceso a K3s de ese host. El pod del Wrapper recibe permiso para consultar solo el ConfigMap con las lecturas publicadas.

```bash
journalctl -u atlas-node-storage.service -n 30 --no-pager
```

## Disco de los proyectos

**Proyectos de la plataforma** muestra el uso de disco local de los pods en ejecución en `atlas-proyectos-production` y `atlas-cd-piloto-production`. El colector suma `ephemeral-storage.usedBytes` de Kubelet, incluidos los logs, las capas de escritura y los volúmenes temporales en disco. El colector vincula cada pod a su `KuberoApp` por los UID de sus propietarios y publica únicamente el UID de la aplicación, el total de bytes y la hora de la muestra más antigua en `projects.json`. El Wrapper cruza esos datos con el UID registrado en CD y los entrega a los roles Atlas y Administrador.

Vuelve a ejecutar `storage/install.sh` para actualizar un colector instalado. Si no hay pods en ejecución, falta la lectura de alguna réplica o la muestra supera tres minutos, la columna indica «Sin medición».

## Almacenamiento de la NAS y Calypso

El panel muestra una tarjeta por equipo debajo de Atlas. Para alimentar las tarjetas, mide el volumen del Registry en la NAS y el sistema de archivos que se quiera supervisar en Calypso. Guarda una lectura por equipo con los bytes usados, la capacidad total en bytes y la hora UTC de la medición en RFC 3339. El JSON tiene el mismo formato para ambos equipos.

```json
{
  "observed_at": "2026-12-16T15:00:00Z",
  "used_bytes": 268435456000,
  "capacity_bytes": 1073741824000
}
```

El ejemplo ilustra el formato. Sustituye los tres valores por la lectura real. Desde un equipo con acceso autorizado a K3s, publica el archivo de cada equipo en el ConfigMap que ya consulta el Wrapper.

```bash
k3s kubectl -n atlas-wrapper create configmap atlas-node-storage \
  --from-file=nas.json=./nas.json --dry-run=client -o yaml |
  k3s kubectl apply --server-side --field-manager=atlas-nas-storage -f -

k3s kubectl -n atlas-wrapper create configmap atlas-node-storage \
  --from-file=calypso.json=./calypso.json --dry-run=client -o yaml |
  k3s kubectl apply --server-side --field-manager=atlas-calypso-storage -f -
```

Cada publicación administra solo su propia clave. El colector de K3s sigue actualizando `readings.json` con su gestor de campos. Publica las lecturas cada minuto para mantenerlas vigentes. Las tarjetas muestran «Sin datos» cuando la lectura falta, es inválida o tiene más de tres minutos. Tras publicar, pulsa **Actualizar** en el panel **Clúster** para comprobar el resultado.

El Wrapper recibe los datos a través de K3s y no necesita conexión directa a la NAS o a la red de Calypso. Los archivos de lectura solo contienen métricas y su hora de origen.
