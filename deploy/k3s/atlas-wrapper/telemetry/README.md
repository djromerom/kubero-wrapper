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
