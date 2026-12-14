"""Run on Atlas with kubectl, from the extracted kit. State stays on the node."""
import copy
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import uuid
from urllib.parse import urlsplit, parse_qs

NS = ["kubectl", "-n", "atlas-wrapper"]
DEP = "deployment/backend"
DIR = Path(os.environ.get("PILOT_STATE", "/root/atlas-cd-rollout"))
PIN = re.compile(r"sha256:[0-9a-f]{64}")
NAS = "10.10.10.10:5000/atlas/"
os.umask(0o077)


def run(args, *, data=None):
    return subprocess.check_output(args, input=data)


def check(ok, message):
    if not ok:
        raise SystemExit(message)


def save(name, obj):
    (DIR / name).write_text(json.dumps(obj, indent=2))


def load(name):
    return json.loads((DIR / name).read_text())


def container(template):
    matches = [c for c in template["spec"]["containers"] if c["name"] == "backend"]
    check(len(matches) == 1, "Se esperaba un contenedor backend")
    return matches[0]


def change_env(c, items):
    old = [e for e in c.get("env", []) if e["name"] not in items]
    c["env"] = old + [dict(name=k, **v) for k, v in items.items()]


def get():
    return json.loads(run(NS + ["get", DEP, "-o", "json"]))


def patch(live, template, dry):
    ops = [{"op": "test", "path": "/metadata/resourceVersion", "value": live["metadata"]["resourceVersion"]},
           {"op": "replace", "path": "/spec/template", "value": template}]
    # Never send environment values as process arguments.
    return json.loads(run(NS + ["patch", DEP, "--type=json", "--patch-file=/dev/stdin", "-o", "json"]
                          + (["--dry-run=server"] if dry else []), data=json.dumps(ops).encode()))


def check_ready():
    subprocess.run(NS + ["rollout", "status", DEP, "--timeout=5m"], check=True)
    ready = run(["kubectl", "get", "--raw", "/api/v1/namespaces/atlas-wrapper/services/backend:http/proxy/api/ready"])
    check(bool(ready), "Readiness vacía")


def plan():
    check_ready()
    live = get()
    template = live["spec"]["template"]
    spec = template["spec"]
    check(live["spec"]["replicas"] == 1 and live["spec"]["strategy"]["type"] == "Recreate", "Se requiere una réplica y Recreate")
    check(spec.get("serviceAccountName") == "atlas-cd-observer" and spec.get("automountServiceAccountToken") is False, "Identidad inesperada")
    ctx = run(["kubectl", "config", "current-context"]).decode().strip()
    pods = json.loads(run(NS + ["get", "pods", "-l", "app.kubernetes.io/name=atlas-backend", "-o", "json"]))["items"]
    check(len(pods) == 1, "Se esperaba un único pod backend")
    pod = pods[0]
    owner = pod["metadata"]["ownerReferences"][0]
    check(owner["kind"] == "ReplicaSet", "Propietario de pod inesperado")
    rs = json.loads(run(NS + ["get", "replicaset", owner["name"], "-o", "json"]))
    check(rs["metadata"]["uid"] == owner["uid"] and any(o["uid"] == live["metadata"]["uid"] for o in rs["metadata"]["ownerReferences"]), "Pod ajeno al Deployment")
    old = container(template)["image"]
    repo = old.split("@")[0]
    if ":" in repo.rsplit("/", 1)[-1]:
        repo = repo.rsplit(":", 1)[0]
    image_id = next(s["imageID"] for s in pod["status"]["containerStatuses"] if s["name"] == "backend").removeprefix("docker-pullable://")
    if "@" in old:
        old_pin = old.split("@")[1]
    elif image_id.startswith(repo+"@"):
        old_pin = image_id.split("@")[1]
    else:
        old_pin = os.environ.get("PREVIOUS_DIGEST","")
    check(PIN.fullmatch(old_pin), "Resolver PREVIOUS_DIGEST del manifiesto anterior y conservar NAS_AUTH para comprobarlo")
    skopeo = ["skopeo","inspect","--raw","--tls-verify=true","--authfile",os.environ["NAS_AUTH"]]
    if os.environ.get("NAS_CERT_DIR"):
        skopeo += ["--cert-dir",os.environ["NAS_CERT_DIR"]]
    manifest = run(skopeo+["docker://"+repo+"@"+old_pin])
    check("sha256:"+hashlib.sha256(manifest).hexdigest()==old_pin, "Digest anterior no recuperable del Registry")
    if "@" not in old and image_id!=repo+"@"+old_pin:
        check(PIN.fullmatch(image_id) and image_id in (old_pin,json.loads(manifest).get("config",{}).get("digest")),
              "El manifiesto de rollback no corresponde al imageID en ejecución")
    backend = Path("backend.ref").read_text().strip()
    check(re.fullmatch(re.escape(NAS)+r"backend@sha256:[0-9a-f]{64}",backend), "backend.ref debe identificar la imagen nueva por digest")
    pilot = os.environ["PILOT_IMAGE"]
    check(re.fullmatch(re.escape(NAS)+r"[a-z0-9_./-]+@sha256:[0-9a-f]{64}",pilot), "PILOT_IMAGE debe identificar el manifiesto del NAS")
    project = str(uuid.UUID(os.environ["PROJECT"]))
    def env(key):
        p = subprocess.run(NS+["exec", DEP, "-c","backend","--","printenv",key],capture_output=True)
        check(p.returncode in (0,1), "No se pudo comprobar el entorno actual")
        return p.stdout.decode().strip()
    check(all(env(k) in ("","false") for k in ["ATLAS_CD_ENABLED","ATLAS_CI_ENABLED","ATLAS_CI_CENTRAL_READY"]) and not env("PGOPTIONS"), "La instalación tiene otros indicadores activos u opciones PostgreSQL")
    db = urlsplit(env("DATABASE_URL"))
    check(db.hostname in {"postgres","postgres.atlas-wrapper","postgres.atlas-wrapper.svc","postgres.atlas-wrapper.svc.cluster.local"}
          and db.path == "/kubero_wrapper" and db.username == "atlas" and db.port in (None,5432) and not parse_qs(db.query).get("options"), "Adaptar y comprobar backup y rollback para esta conexión PostgreSQL")
    check(not env("ATLAS_REGISTRY_TOKEN") and not env("ATLAS_REGISTRY_TOKEN_FILE") and not env("ATLAS_REGISTRY_PASSWORD_FILE"), "Existe un lector Registry alternativo: revisar antes de continuar")
    check(env("KUBERO_USERNAME") and env("KUBERO_PASSWORD"), "Faltan las credenciales Kubero en el backend")
    for resource in (["get","namespace","atlas-cd-piloto-production"], ["-n","kubero","get","kuberopipelines.application.kubero.dev","atlas-cd-piloto"]):
        check(not run(["kubectl"]+resource+["--ignore-not-found","-o","name"]).strip(), "Destino piloto ya ocupado; no se adopta")
    ingress=json.loads(run(["kubectl","get","ingress","-A","-o","json"]))["items"]
    check(not any(r.get("host")=="piloto-cd.atlasfy.site" for i in ingress for r in i.get("spec",{}).get("rules",[])), "Host piloto ocupado")
    new = copy.deepcopy(template)
    c = container(new)
    c["image"] = backend
    values = {"ATLAS_CD_ENABLED":"false","ATLAS_CI_ENABLED":"false","ATLAS_CI_CENTRAL_READY":"false",
              "ATLAS_CD_PILOT_PROJECT":project,"ATLAS_CD_PILOT_IMAGE":pilot,"ATLAS_REGISTRY_URL":"https://10.10.10.10:5000",
              "ATLAS_CD_KUBERO_PIPELINE":"atlas-cd-piloto","ATLAS_CD_KUBERO_PHASE":"production",
              "ATLAS_CD_KUBERO_TEAM":os.environ["TEAM"],"ATLAS_CD_KUBERO_CONTEXT":os.environ["KUBERO_CONTEXT"],
              "ATLAS_CD_PULL_SECRET":"atlas-cd-pilot-pull","ATLAS_REGISTRY_CA_FILE":"/var/run/atlas-pilot/ca.crt"}
    check(values["ATLAS_CD_KUBERO_TEAM"] and values["ATLAS_CD_KUBERO_CONTEXT"], "Faltan equipo o contexto")
    items={k:{"value":v} for k,v in values.items()}
    for k,key in [("ATLAS_REGISTRY_USERNAME","username"),("ATLAS_REGISTRY_PASSWORD","password")]:
        items[k]={"valueFrom":{"secretKeyRef":{"name":"atlas-cd-pilot-reader","key":key}}}
    change_env(c,items)
    check(not any(v["name"]=="atlas-pilot-ca" for v in spec["volumes"]) and
          not any(v["mountPath"]=="/var/run/atlas-pilot" for v in c["volumeMounts"]), "Montaje piloto ya usado")
    new["spec"]["volumes"].append({"name":"atlas-pilot-ca","secret":{"secretName":"atlas-cd-pilot-reader","items":[{"key":"ca.crt","path":"ca.crt"}]}})
    c["volumeMounts"].append({"name":"atlas-pilot-ca","mountPath":"/var/run/atlas-pilot","readOnly":True})
    rows=run(NS+["exec","statefulset/postgres","--","psql","-XAt","-U","postgres","-d","kubero_wrapper","-c",
        "SELECT version||' '||encode(checksum,'hex') FROM public._sqlx_migrations WHERE success ORDER BY version"]).decode().splitlines()
    check(bool(rows),"Falta el historial SQLx de la base instalada")
    for row in rows:
        ver, checksum=row.split()
        files=list(Path("backend/migrations").glob(f"{int(ver):03d}_*.sql"))
        check(len(files)==1 and hashlib.sha384(files[0].read_bytes()).hexdigest()==checksum,
              f"La migración {ver} del kit difiere de la instalada. No actualizar ni editar el historial.")
    expected=patch(live,new,True)["spec"]["template"]
    DIR.mkdir(mode=0o700,exist_ok=False)
    save("snapshot.json",{"ctx":ctx,"uid":live["metadata"]["uid"],"old":template,"pin":repo+"@"+old_pin,"new":expected,
                          "ledger":"atlas_cd_old_"+uuid.uuid4().hex[:12]})
    print("Plan validado. Imagen anterior:",repo+"@"+old_pin)


def execute(action):
    snap=load("snapshot.json")
    live=get()
    check(run(["kubectl","config","current-context"]).decode().strip()==snap["ctx"] and live["metadata"]["uid"]==snap["uid"], "Contexto o Deployment diferente")
    if action=="install":
        check(live["spec"]["template"]==snap["old"],"El backend cambió después del plan")
        pg=NS+["exec","-i","statefulset/postgres","--"]
        with (DIR/"before.dump").open("xb") as out:
            subprocess.run(pg+["pg_dump","-U","postgres","-d","kubero_wrapper","-Fc"],check=True,stdout=out)
        with (DIR/"before.dump").open("rb") as source:
            subprocess.run(pg+["pg_restore","--list"],stdin=source,stdout=subprocess.DEVNULL,check=True)
        # Older SQLx binaries reject unknown migration versions. Freeze only the old journal;
        # rollback still reads and writes the live application tables in public.
        schema=snap["ledger"]
        sql=f"""BEGIN;
CREATE SCHEMA {schema} AUTHORIZATION atlas;
CREATE TABLE {schema}._sqlx_migrations (LIKE public._sqlx_migrations INCLUDING ALL);
INSERT INTO {schema}._sqlx_migrations SELECT * FROM public._sqlx_migrations;
ALTER TABLE {schema}._sqlx_migrations OWNER TO atlas;
COMMIT;"""
        run(pg+["psql","-X","-v","ON_ERROR_STOP=1","-U","postgres","-d","kubero_wrapper"],data=sql.encode())
        template=snap["new"]
    elif action=="rollback":
        check(live["spec"]["template"]==snap["new"], "Hubo otro rollout; revisar antes de restaurar")
        template=copy.deepcopy(snap["old"])
        c=container(template)
        c["image"]=snap["pin"]
        change_env(c,{"PGOPTIONS":{"value":"-c search_path="+snap["ledger"]+",public"}})
    else:
        raise SystemExit("Uso: python3 rollout.py plan|install|rollback")
    patch(live,template,True)
    patch(live,template,False)
    check_ready()


if __name__=="__main__":
    if sys.argv[1:]==["plan"]:
        plan()
    elif sys.argv[1:] in (["install"],["rollback"]):
        execute(sys.argv[1])
    else:
        raise SystemExit("Uso: python3 rollout.py plan|install|rollback")
