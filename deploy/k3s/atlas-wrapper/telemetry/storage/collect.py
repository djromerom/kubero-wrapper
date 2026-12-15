#!/usr/bin/env python3
import json
import subprocess
import sys


NODES = ("k3s-atlas", "k3s-hyas", "k3s-maia")
NAMESPACE = "atlas-wrapper"
SNAPSHOT = "atlas-node-storage"


def kubectl(*args, data=None):
    result = subprocess.run(
        ("k3s", "kubectl", "--request-timeout=7s", *args), input=data,
        check=True, stdout=subprocess.PIPE, timeout=9,
    )
    return result.stdout


def reading(node, summary):
    metrics = summary["node"]
    if metrics["nodeName"] != node:
        raise ValueError("El nombre de la muestra difiere del nodo solicitado")
    filesystem = metrics["fs"]
    used = filesystem["usedBytes"]
    capacity = filesystem["capacityBytes"]
    if type(used) is not int or type(capacity) is not int or capacity <= 0 or not 0 <= used <= capacity:
        raise ValueError("La muestra de Kubelet no contiene un uso de disco válido")
    return {"observed_at": filesystem["time"], "used_bytes": used, "capacity_bytes": capacity}


def main():
    readings = {}
    for node in NODES:
        try:
            source = kubectl("get", "--raw", f"/api/v1/nodes/{node}/proxy/stats/summary")
            sample = reading(node, json.loads(source))
        except (OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
            print(f"{node}: no se pudo medir el almacenamiento ({type(error).__name__})", file=sys.stderr)
            continue
        readings[node] = sample
        print(f"{node}: {sample['used_bytes']} de {sample['capacity_bytes']} bytes · {sample['observed_at']}")

    snapshot = {
        "apiVersion": "v1", "kind": "ConfigMap",
        "metadata": {"name": SNAPSHOT, "namespace": NAMESPACE},
        "data": {"readings.json": json.dumps(readings, separators=(",", ":"))},
    }
    kubectl("apply", "--server-side", "--field-manager=atlas-node-storage", "-f", "-",
            data=json.dumps(snapshot).encode())
    print(f"Lecturas publicadas: {len(readings)}/{len(NODES)}", flush=True)
    return 0 if readings else 1


if __name__ == "__main__":
    sys.exit(main())
