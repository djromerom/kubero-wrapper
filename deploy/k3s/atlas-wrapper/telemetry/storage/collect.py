#!/usr/bin/env python3
import json
import subprocess
import sys
from collections import defaultdict
from datetime import datetime, timezone


NODES = ("k3s-atlas", "k3s-hyas", "k3s-maia")
NAMESPACE = "atlas-wrapper"
SNAPSHOT = "atlas-node-storage"
PROJECT_NAMESPACES = ("atlas-proyectos-production", "atlas-cd-piloto-production")


def kubectl(*args, data=None):
    result = subprocess.run(
        ("k3s", "kubectl", "--request-timeout=7s", *args), input=data,
        check=True, stdout=subprocess.PIPE, timeout=9,
    )
    return result.stdout


def reading(summary):
    filesystem = summary["node"]["fs"]
    used = filesystem["usedBytes"]
    capacity = filesystem["capacityBytes"]
    if type(used) is not int or type(capacity) is not int or capacity <= 0 or not 0 <= used <= capacity:
        raise ValueError("La muestra de Kubelet no contiene un uso de disco válido")
    return {"observed_at": filesystem["time"], "used_bytes": used, "capacity_bytes": capacity}


def owner(resource, kind):
    return next((ref["uid"] for ref in resource["metadata"].get("ownerReferences", [])
                 if ref["kind"] == kind and (kind == "KuberoApp" or ref.get("controller") is True)), None)


def project_readings(items, summaries, namespace, now):
    # Use Kubernetes owner UIDs so another project or a replacement app cannot inherit a reading.
    apps = {item["metadata"]["uid"] for item in items if item["kind"] == "KuberoApp"}
    deployments = {item["metadata"]["uid"]: owner(item, "KuberoApp")
                   for item in items if item["kind"] == "Deployment"}
    replica_sets = {item["metadata"]["uid"]: deployments.get(owner(item, "Deployment"))
                    for item in items if item["kind"] == "ReplicaSet"}
    pods = defaultdict(set)
    for item in items:
        if item["kind"] != "Pod" or item.get("status", {}).get("phase") != "Running":
            continue
        app = replica_sets.get(owner(item, "ReplicaSet"))
        if app in apps:
            pods[app].add((item["spec"]["nodeName"], item["metadata"]["uid"]))

    metrics = {}
    for node, summary in summaries.items():
        for pod in summary.get("pods", []):
            ref = pod.get("podRef", {})
            if ref.get("namespace") != namespace or not ref.get("uid"):
                continue
            storage = pod.get("ephemeral-storage", {})
            used = storage.get("usedBytes")
            try:
                observed_at = datetime.fromisoformat(storage["time"].replace("Z", "+00:00"))
                age = (now - observed_at).total_seconds()
            except (KeyError, TypeError, ValueError, AttributeError):
                continue
            if type(used) is int and used >= 0 and -15 <= age <= 180:
                metrics[node, ref["uid"]] = (used, observed_at)

    readings = {}
    for app, members in pods.items():
        if members <= metrics.keys():
            samples = [metrics[pod] for pod in members]
            readings[app] = {
                "used_bytes": sum(used for used, _ in samples),
                "observed_at": min(time for _, time in samples).isoformat(),
            }
    return readings


def main():
    readings = {}
    summaries = {}
    for node in NODES:
        try:
            source = kubectl("get", "--raw", f"/api/v1/nodes/{node}/proxy/stats/summary")
            summary = json.loads(source)
            if summary["node"]["nodeName"] != node:
                raise ValueError("El nombre de la muestra difiere del nodo solicitado")
            summaries[node] = summary
            sample = reading(summary)
        except (OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
            print(f"{node}: no se pudo medir el almacenamiento ({type(error).__name__})", file=sys.stderr)
            continue
        readings[node] = sample
        print(f"{node}: {sample['used_bytes']} de {sample['capacity_bytes']} bytes · {sample['observed_at']}")

    projects = {}
    for namespace in PROJECT_NAMESPACES:
        try:
            source = kubectl("-n", namespace, "get",
                             "kuberoapps.application.kubero.dev,deployments.apps,replicasets.apps,pods", "-o", "json")
            projects.update(project_readings(json.loads(source)["items"], summaries, namespace, datetime.now(timezone.utc)))
        except (OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
            print(f"{namespace}: no se pudo medir el almacenamiento de los proyectos ({type(error).__name__})", file=sys.stderr)

    snapshot = {
        "apiVersion": "v1", "kind": "ConfigMap",
        "metadata": {"name": SNAPSHOT, "namespace": NAMESPACE},
        "data": {
            "readings.json": json.dumps(readings, separators=(",", ":")),
            "projects.json": json.dumps(projects, separators=(",", ":")),
        },
    }
    kubectl("apply", "--server-side", "--field-manager=atlas-node-storage", "-f", "-",
            data=json.dumps(snapshot).encode())
    print(f"Lecturas publicadas: {len(readings)}/{len(NODES)} nodos y {len(projects)} proyectos", flush=True)
    return 0 if readings else 1


if __name__ == "__main__":
    sys.exit(main())
