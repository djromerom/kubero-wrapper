#!/usr/bin/env python3
import argparse
import fcntl
import hashlib
import io
import json
import os
import platform
import re
import subprocess
import tarfile
from pathlib import Path


SOURCE = "https://github.com/djromerom/kubero-wrapper.git"
BRANCH = "nuevo-wrapper"
REF = f"refs/heads/{BRANCH}"
WORKFLOWS = "https://api.github.com/repos/djromerom/kubero-wrapper/actions/workflows"
IMAGES = {
    "backend": "10.10.10.10:5000/atlas/backend",
    "frontend": "10.10.10.10:5000/atlas/wrapper-frontend",
}
NAMESPACE = "atlas-wrapper"
STATE = Path("/var/lib/atlas-wrapper-release")
CACHE = STATE / "source.git"
PENDING = STATE / "pending.json"
FAILED = STATE / "failed-revision"
CONFIG_BASE = STATE / "config-revision"
SHA = r"[0-9a-f]{40}"
DIGEST = r"sha256:[0-9a-f]{64}"
ASSET = rb'\bsrc="(/assets/index-[A-Za-z0-9_-]+\.js)"'


def run(*args, capture=True, data=None, timeout=60):
    result = subprocess.run(
        args, input=data, stdout=subprocess.PIPE if capture else None,
        check=True, timeout=timeout,
    )
    return result.stdout


def kube(*args, **options):
    return run("k3s", "kubectl", "--namespace", NAMESPACE, *args, **options)


def git(*args, **options):
    return run("git", "--git-dir", str(CACHE), *args, **options)


def deployment(component):
    resource = json.loads(kube("get", f"deployment/{component}", "-o", "json"))
    containers = resource["spec"]["template"]["spec"]["containers"]
    index, = [i for i, container in enumerate(containers) if container["name"] == component]
    return resource["metadata"], index, containers[index]["image"]


def patch_image(component, uid, previous, candidate):
    metadata, index, current = deployment(component)
    if metadata["uid"] != uid or current != previous:
        raise RuntimeError("El Deployment cambió durante la actualización")
    path = f"/spec/template/spec/containers/{index}/image"
    payload = json.dumps([
        {"op": "test", "path": "/metadata/uid", "value": uid},
        {"op": "test", "path": f"/spec/template/spec/containers/{index}/name", "value": component},
        {"op": "test", "path": path, "value": previous},
        {"op": "replace", "path": path, "value": candidate},
    ])
    kube("patch", f"deployment/{component}", "--type=json", "--patch", payload, capture=False)


def registry_config(component, image):
    digest = image.removeprefix(f"{IMAGES[component]}@")
    if not re.fullmatch(DIGEST, digest):
        raise ValueError(f"La imagen de {component} debe estar fijada por digest en el Registry de Atlas")
    raw = run("skopeo", "inspect", "--raw", "--tls-verify=true", f"docker://{image}")
    if digest != f"sha256:{hashlib.sha256(raw).hexdigest()}":
        raise ValueError("El manifiesto del Registry no coincide con el digest")
    config = json.loads(run("skopeo", "inspect", "--config", "--tls-verify=true", f"docker://{image}"))
    if (config["os"], config["architecture"]) != ("linux", "arm64"):
        raise ValueError(f"La imagen de {component} no es linux/arm64")
    return config["config"]["Labels"]["org.opencontainers.image.revision"]


def branch_head():
    output = git("ls-remote", "--exit-code", SOURCE, REF).decode().strip()
    revision, ref = output.split("\t")
    if ref != REF or not re.fullmatch(SHA, revision):
        raise ValueError("No se pudo identificar la revisión de nuevo-wrapper")
    return revision


def fetch_commit(revision):
    if not re.fullmatch(SHA, revision):
        raise ValueError("La imagen no declara un commit Git válido")
    result = subprocess.run(
        ("git", "--git-dir", str(CACHE), "cat-file", "-e", f"{revision}^{{commit}}"),
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15,
    )
    if result.returncode:
        git("fetch", "--quiet", "--no-tags", "--depth=1", SOURCE, revision, timeout=90)
        if git("rev-parse", "FETCH_HEAD").decode().strip() != revision:
            raise ValueError("GitHub devolvió una revisión distinta")


def ci_passed(component, revision):
    url = f"{WORKFLOWS}/{component}.yaml/runs?branch={BRANCH}&event=push&head_sha={revision}&per_page=1"
    response = run(
        "curl", "--silent", "--show-error", "--fail", "--proto", "=https",
        "--max-time", "25", "--header", "Accept: application/vnd.github+json", url,
    )
    runs = json.loads(response)["workflow_runs"]
    return bool(runs) and all((
        runs[0]["head_sha"] == revision,
        runs[0]["head_branch"] == BRANCH,
        runs[0]["event"] == "push",
        runs[0]["status"] == "completed",
        runs[0]["conclusion"] == "success",
    ))


def entry_script(html):
    scripts = re.findall(ASSET, html)
    if len(scripts) != 1:
        raise ValueError("El HTML debe contener exactamente un script de entrada del frontend")
    return scripts[0].decode()


def served(path):
    return kube("exec", "deployment/frontend", "-c", "frontend", "--", "wget", "-qO-", f"http://127.0.0.1{path}")


def source_archive(revision, path):
    # Archive from the root commit so Git applies the root .gitattributes.
    return git("-c", "core.autocrlf=false", "archive", "--format=tar", revision, path, timeout=90)


def build_context(revision, component):
    source = source_archive(revision, component)
    data = io.BytesIO()
    with tarfile.open(fileobj=io.BytesIO(source), mode="r:") as archive, \
            tarfile.open(fileobj=data, mode="w") as context:
        for member in archive:
            if member.name == component:
                continue
            content = archive.extractfile(member) if member.isfile() else None
            member.name = member.name.removeprefix(component + "/")
            member.pax_headers.pop("path", None)
            context.addfile(member, content)
    return data.getvalue()


def build(component, revision):
    registry = IMAGES[component]
    tag = f"{registry}:git-{revision}"
    archive = build_context(revision, component)
    run(
        "docker", "build", "--platform", "linux/arm64", "--label",
        f"org.opencontainers.image.revision={revision}", "--tag", tag, "-",
        capture=False, data=archive, timeout=1800,
    )
    smoke = frontend_artifact(tag) if component == "frontend" else {}
    output = run("docker", "push", tag, timeout=300).decode()
    digest, = re.findall(rf"\bdigest: ({DIGEST})\b", output)
    image = f"{registry}@{digest}"
    if registry_config(component, image) != revision:
        raise ValueError("La revisión de la imagen publicada no coincide con la que pasó CI")
    return image, smoke


def frontend_artifact(tag):
    command = (
        "docker", "run", "--rm", "--network=none", "--user=101:101", "--read-only",
        "--cap-drop=ALL", "--security-opt=no-new-privileges", "--entrypoint=/bin/sh", tag,
    )
    html = run(*command, "-ec", "test -r /etc/nginx/conf.d/default.conf; cat /usr/share/nginx/html/index.html")
    asset = entry_script(html)
    javascript = run(*command, "-ec", 'cat "/usr/share/nginx/html$1"', "sh", asset)
    if not javascript:
        raise ValueError("El JavaScript del frontend está vacío")
    return {"asset": asset, "asset_hash": hashlib.sha256(javascript).hexdigest()}


def write_state(path, data):
    temporary = path.with_suffix(".tmp")
    with temporary.open("w", encoding="utf-8") as output:
        output.write(data)
        output.flush()
        os.fsync(output.fileno())
    temporary.replace(path)


def rollout(component):
    kube("rollout", "status", f"deployment/{component}", "--timeout=420s", capture=False, timeout=435)


def verify(component, artifact):
    rollout(component)
    if component == "backend":
        readiness = json.loads(served("/api/ready"))
        if readiness.get("db") is not True or readiness.get("status") != "ok":
            raise ValueError("El backend no confirma su conexión con PostgreSQL")
    else:
        asset = entry_script(served("/"))
        javascript = served(asset)
        if not javascript or (artifact and (
            asset != artifact["asset"] or hashlib.sha256(javascript).hexdigest() != artifact["asset_hash"]
        )):
            raise ValueError("Nginx no sirve el JavaScript esperado")


def restore(plans):
    for plan in reversed(plans):
        metadata, _, current = deployment(plan["component"])
        if metadata["uid"] != plan["uid"] or current not in (plan["previous"], plan["candidate"]):
            raise RuntimeError("Hay un cambio externo; revisar pending.json antes de continuar")
        if current == plan["candidate"]:
            patch_image(plan["component"], plan["uid"], current, plan["previous"])
            print(f"Restaurado {plan['component']}: {plan['previous']}", flush=True)
        rollout(plan["component"])
    PENDING.unlink()


def check_schema(revision):
    output = kube(
        "exec", "statefulset/postgres", "-c", "postgres", "--", "psql",
        "-XAt", "-U", "postgres", "-d", "kubero_wrapper", "-v", "ON_ERROR_STOP=1",
        "-c", "SELECT version, encode(checksum,'hex'), success FROM _sqlx_migrations ORDER BY version",
    ).decode()
    installed = {}
    for line in output.splitlines():
        version, checksum, success = line.split("|")
        if success != "t":
            raise ValueError(f"La migración {version} está incompleta en PostgreSQL")
        installed[int(version)] = checksum
    expected = {}
    source = source_archive(revision, "backend/migrations")
    with tarfile.open(fileobj=io.BytesIO(source), mode="r:") as archive:
        for entry in archive:
            if not entry.name.endswith(".sql"):
                continue
            match = re.fullmatch(r"backend/migrations/(\d+)_.*\.sql", entry.name)
            if not entry.isfile() or not match or int(match[1]) in expected:
                raise ValueError(f"Migración sin versión única: {entry.name}")
            expected[int(match[1])] = hashlib.sha384(archive.extractfile(entry).read()).hexdigest()
    mismatched = [version for version, checksum in installed.items() if expected.get(version) != checksum]
    if not installed or mismatched:
        raise ValueError(f"Las migraciones aplicadas y la imagen difieren en estas versiones: {mismatched}")
    new_versions = sorted(expected.keys() - installed.keys())
    if new_versions:
        raise ValueError(f"Cambio de esquema pendiente de aplicar de forma coordinada: {new_versions}")


def manifest_changes(base, revision):
    return git(
        "diff", "--name-only", base, revision, "--",
        ":(glob)deploy/k3s/atlas-wrapper/*.yaml",
        ":(glob)deploy/k3s/atlas-wrapper/observer/**/*.yaml",
        ":(glob)deploy/k3s/atlas-wrapper/cd-projects/**/*.yaml",
    ).decode().splitlines()


def update(check, rebuild, confirm_config):
    if PENDING.exists() and not check:
        restore(json.loads(PENDING.read_text(encoding="utf-8")))
    current = {}
    for component in IMAGES:
        metadata, _, image = deployment(component)
        current[component] = (metadata["uid"], image, registry_config(component, image))
    if not CACHE.exists():
        run("git", "init", "--quiet", "--bare", str(CACHE))
    revision = branch_head()
    if confirm_config:
        if revision != confirm_config:
            raise ValueError("El SHA de configuración no coincide con el HEAD de nuevo-wrapper")
        write_state(CONFIG_BASE, revision)
    if check:
        for component in IMAGES:
            verify(component, {})
            print(f"Actual {component}: {current[component][2]} {current[component][1]}")
        fetch_commit(current["backend"][2])
        check_schema(current["backend"][2])
        print(f"Rama: {revision}. CI aprobado: "
              f"{all(ci_passed(component, revision) for component in IMAGES)}.", flush=True)
        return
    if not rebuild and all(revision == running[2] for running in current.values()):
        return
    if FAILED.exists() and FAILED.read_text(encoding="utf-8") == revision:
        print(f"{revision} fue restaurado tras un fallo. Se espera una revisión posterior.")
        return
    fetch_commit(revision)
    selected = []
    for component, (_, _, deployed) in current.items():
        fetch_commit(deployed)
        changes = git("diff", "--name-only", deployed, revision, "--", component, ".gitattributes")
        if rebuild == component or changes:
            selected.append(component)
    config_base = CONFIG_BASE.read_text(encoding="utf-8") if CONFIG_BASE.exists() else current["backend"][2]
    fetch_commit(config_base)
    changed = manifest_changes(config_base, revision)
    if changed:
        raise ValueError("Plantillas de producción pendientes de renderizar y aplicar: " + ", ".join(changed))
    if not selected:
        print(f"Sin cambios de aplicación para {revision}")
        return
    if not all(ci_passed(workflow, revision) for workflow in (*IMAGES, "scripts")):
        print(f"Esperando CI exitoso de frontend, backend y scripts para {revision}")
        return
    if "backend" in selected:
        check_schema(revision)
    plans = []
    for component in selected:
        uid, previous, _ = current[component]
        candidate, artifact = build(component, revision)
        if candidate != previous:
            plans.append(dict(component=component, uid=uid, previous=previous, candidate=candidate, artifact=artifact))
    if not plans:
        print(f"Imágenes de {revision} ya instaladas")
        return
    if revision != branch_head():
        print(f"La rama cambió durante la construcción de {revision}; se revisará en la próxima ejecución")
        return
    write_state(PENDING, json.dumps(plans))
    try:
        for plan in plans:
            component = plan["component"]
            patch_image(component, plan["uid"], plan["previous"], plan["candidate"])
            verify(component, plan["artifact"])
            meta_after, _, image_after = deployment(component)
            if meta_after["uid"] != plan["uid"] or image_after != plan["candidate"]:
                raise RuntimeError(f"El Deployment de {component} cambió durante la verificación")
            print(f"Verificado {component}: {revision} {image_after}", flush=True)
    except Exception:
        write_state(FAILED, revision)
        restore(plans)
        raise
    PENDING.unlink()


def main():
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="comprueba acceso y componentes actuales sin desplegar")
    mode.add_argument("--rebuild", choices=tuple(IMAGES), help="fuerza la construcción de un componente")
    mode.add_argument("--confirm-config", metavar="SHA", help="registra un manifiesto ya revisado y aplicado")
    args = parser.parse_args()
    if platform.node().split(".")[0] != "k3s-atlas" or platform.machine() != "aarch64":
        raise RuntimeError("Este actualizador debe ejecutarse en k3s-atlas ARM64")
    os.umask(0o077)
    os.environ["GIT_TERMINAL_PROMPT"] = "0"
    STATE.mkdir(mode=0o700, exist_ok=True)
    with (STATE / "update.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        update(args.check, args.rebuild, args.confirm_config)


if __name__ == "__main__":
    main()
