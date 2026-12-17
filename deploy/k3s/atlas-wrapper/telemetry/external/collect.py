#!/usr/bin/env python3
"""Publica el almacenamiento de la NAS y Calypso para el panel Clúster del Wrapper.

Cada equipo expone node_exporter solo hacia la red de Atlas. Se lee el sistema de archivos
configurado y se guarda {observed_at, used_bytes, capacity_bytes} en la clave de ese equipo del
ConfigMap atlas-node-storage, con su propio gestor de campos para no tocar las demás claves.
Si un equipo no responde no se publica nada para él: el panel muestra «Sin datos» cuando la
lectura tiene más de tres minutos.
"""
import json
import re
import subprocess
import sys
import urllib.request
from datetime import datetime, timezone

NAMESPACE = "atlas-wrapper"
SNAPSHOT = "atlas-node-storage"
MAX_BODY = 4 * 1024 * 1024

# clave del ConfigMap, URL de node_exporter, sistema de archivos que se muestra
DEVICES = (
    ("nas", "http://10.10.10.10:9100/metrics", "/volume1"),
    ("calypso", "http://192.168.1.248:9100/metrics", "/"),
)

SAMPLE = re.compile(r'^(node_filesystem_(?:size|avail)_bytes)\{(.*)\}\s+(\S+)$')
LABEL = re.compile(r'(\w+)="((?:[^"\\]|\\.)*)"')


class NoReading(Exception):
    pass


def filesystem(text, mountpoint):
    values = {}
    for line in text.splitlines():
        match = SAMPLE.match(line)
        if not match:
            continue
        labels = {key: value.replace('\\"', '"').replace("\\\\", "\\") for key, value in LABEL.findall(match[2])}
        if labels.get("mountpoint") == mountpoint:
            values[match[1]] = float(match[3])
    size = values.get("node_filesystem_size_bytes")
    available = values.get("node_filesystem_avail_bytes")
    if size is None or available is None or not 0 <= available <= size or size <= 0:
        raise NoReading(f"sin lectura válida de {mountpoint}")
    return int(size - available), int(size)


def scrape(url):
    with urllib.request.urlopen(url, timeout=5) as response:
        if response.status != 200:
            raise NoReading(f"HTTP {response.status}")
        body = response.read(MAX_BODY + 1)
    if len(body) > MAX_BODY:
        raise NoReading("respuesta demasiado grande")
    return body.decode("utf-8")


def publish(key, reading):
    snapshot = {
        "apiVersion": "v1", "kind": "ConfigMap",
        "metadata": {"name": SNAPSHOT, "namespace": NAMESPACE},
        "data": {f"{key}.json": json.dumps(reading, separators=(",", ":"))},
    }
    subprocess.run(
        ("k3s", "kubectl", "--request-timeout=7s", "apply", "--server-side",
         f"--field-manager=atlas-{key}-storage", "-f", "-"),
        input=json.dumps(snapshot).encode(), check=True, stdout=subprocess.DEVNULL, timeout=9,
    )


def main():
    published = 0
    for key, url, mountpoint in DEVICES:
        try:
            used, capacity = filesystem(scrape(url), mountpoint)
            observed_at = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
            reading = {"observed_at": observed_at, "used_bytes": used, "capacity_bytes": capacity}
            publish(key, reading)
        except (OSError, ValueError, NoReading, subprocess.SubprocessError) as error:
            print(f"{key}: no se pudo medir el almacenamiento ({type(error).__name__}: {error})", file=sys.stderr)
            continue
        published += 1
        print(f"{key}: {used} de {capacity} bytes en {mountpoint} · {observed_at}")
    print(f"Lecturas publicadas: {published}/{len(DEVICES)}", flush=True)
    return 0 if published else 1


if __name__ == "__main__":
    sys.exit(main())
