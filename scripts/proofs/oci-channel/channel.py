"""Offline feasibility model, NOT a publisher or a production security boundary.

Control-plane adapters are simulated. OCI parsing, hashing and private filesystem
handoff are real. No network, Registry client, shell execution or third-party deps.
"""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import stat
import tarfile
import uuid


MAX_BYTES = 2 * 1024 * 1024  # Deliberately small for this proof.
STEPS = ["checkout-authorized-commit", "build-arm64-oci", "collect-oci"]
# Fixture for the existing projected API token; actual cluster audience is pinned
# by operator config. A custom audience would need explicit projection support.
AUDIENCE = "https://kubernetes.default.svc.cluster.local"


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def bind_execution(api, token, run_hint, repo_hint, number_hint, now):
    """Hints choose lookups, but only authenticated control planes grant identity.

api is a test double for TokenReview, Kubernetes GET/LIST, Woodpecker and Wrapper.
It must NEVER be populated from an upload JSON body in a real implementation.
"""
    require(str(uuid.UUID(run_hint)) == run_hint, "noncanonical run")
    require(type(repo_hint) is int and repo_hint > 0, "repo hint")
    require(type(number_hint) is int and number_hint > 0, "pipeline hint")
    review = api.token_review(token, AUDIENCE)
    require(review.get("authenticated") is True, "unauthenticated collector")
    require(AUDIENCE in review.get("audiences", []), "wrong audience")
    user = review["user"]
    require(user["username"] == "system:serviceaccount:atlas-ci:atlas-collector", "wrong service account")
    extra = user["extra"]
    pod_name = extra["authentication.kubernetes.io/pod-name"][0]
    pod_uid = extra["authentication.kubernetes.io/pod-uid"][0]
    pod = api.pod("atlas-ci", pod_name)
    require(pod["metadata"]["uid"] == pod_uid, "recreated pod")
    require(not pod["metadata"].get("deletionTimestamp"), "deleting pod")
    require(pod["spec"]["serviceAccountName"] == "atlas-collector", "pod service account")
    require(pod["status"]["phase"] == "Running", "collector not running")

    a = api.authorization(run_hint, "publication")
    require(a["contract_version"] == 2 and a["purpose"] == "publication", "contract")
    require(a["expires_at_unix"] > now, "expired")  # Fixture adapter parses RFC3339 in production.
    require(a["run_id"] == run_hint, "run")
    require(a["woodpecker_repo_id"] == repo_hint and a["pipeline_number"] == number_hint, "lookup identity")
    require(a["pipeline_id"] > 0, "unbound pipeline")
    require(a["woodpecker_url"] == "https://woodpecker.invalid", "unexpected Woodpecker")
    require(a["registry"] == "https://registry.invalid", "unexpected Registry")
    require(a["image_repository"] == "atlas/" + a["project_id"] and a["image_tag"] == run_hint, "destination")
    require(a["platform"] == "linux/arm64", "platform")

    p = api.pipeline(repo_hint, number_hint)
    require(p["id"] == a["pipeline_id"] and p["number"] == number_hint, "pipeline identity")
    require(p["status"] == "running" and p["rerun_count"] == 0, "inactive or restarted pipeline")
    for field, authorized in [("commit", "commit_sha"), ("branch", "branch"), ("author", "expected_author"), ("event", "event"), ("message", "expected_message")]:
        require(p[field] == a[authorized], "pipeline " + field)
    require(p["event"] == "manual" and p["message"] == f"MANUAL: atlas:{run_hint} @ {a['branch']}", "run message")
    repo = api.repository(repo_hint)
    require(repo["id"] == repo_hint and repo["forge_url"] == a["repo_url"], "repository")

    # The proof pins one rendered fixture. Production must validate the complete
    # rendered managed policy, not just names, labels or the presence of a step.
    require(api.pipeline_config(repo_hint, number_hint) == api.approved_config, "unmanaged pipeline config")
    require(len(p["workflows"]) == 1, "extra workflows")
    workflow = p["workflows"][0]
    require(workflow["pipeline_id"] == p["id"], "workflow pipeline")
    children = workflow["children"]
    require([s["name"] for s in children] == STEPS, "unexpected steps")
    require(all(s["pipeline_id"] == p["id"] for s in children), "step pipeline")
    require(all(s["state"] == "success" and s["exit_code"] == 0 for s in children[:2]), "build incomplete")
    step = children[2]
    require(step["state"] == "running", "collector step state")
    require(pod_name == "wp-" + step["uuid"].lower(), "pod does not belong to current step")
    require(pod["metadata"]["labels"]["woodpecker-ci.org/task-uuid"] == str(workflow["id"]), "workflow label")
    require(pod["spec"]["containers"] == api.approved_collector_containers, "collector image or command")
    # This is an admission/isolation prerequisite, not a fact derivable from a digest.
    # Fake API models a complete pod/mount inventory plus the protected PVC policy.
    require(api.quiescent_workspace(pod_uid), "workspace has another writer")
    return {k: a[k] for k in ("run_id", "commit_sha", "woodpecker_repo_id", "pipeline_id", "pipeline_number", "registry", "image_repository", "image_tag", "platform")} | {
        "workflow_id": workflow["id"], "step_uuid": step["uuid"], "pod_uid": pod_uid,
        "policy_digest": digest(api.approved_config), "rerun_count": p["rerun_count"],
    }


def read_regular(path):
    """Fixed operator path; reject symlinks, hardlinks and detected concurrent edits.

All ancestors must be operator-owned. The filesystem/pod policy must prevent
writers: metadata checks alone do not eliminate adversarial write races.
"""
    path = Path(path)
    require(not any(p.is_symlink() for p in [path, *path.parents]), "symlink path")
    before = path.lstat()
    require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1, "not an exclusive regular file")
    require(before.st_size <= MAX_BYTES, "artifact too large")
    fd = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0))
    with os.fdopen(fd, "rb") as stream:
        opened = os.fstat(stream.fileno())
        require((before.st_dev, before.st_ino) == (opened.st_dev, opened.st_ino), "file replaced")
        data = stream.read(MAX_BYTES + 1)
        after = os.fstat(stream.fileno())
    require(len(data) <= MAX_BYTES, "artifact too large")
    require((opened.st_size, opened.st_mtime_ns) == (after.st_size, after.st_mtime_ns), "file changed")
    require(len(data) == after.st_size, "truncated artifact")
    return data


def validate_oci(data):
    """Small OCI image-layout subset; never extracts or executes image layers."""
    files = {}
    seen = set()
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
        for entry in archive:
            require(len(seen) < 64, "too many entries")
            require(entry.name not in seen, "duplicate entry")
            seen.add(entry.name)
            if entry.isdir():
                require(entry.name.rstrip("/") in ("blobs", "blobs/sha256") and not entry.pax_headers, "unsafe directory")
                continue
            require(entry.isfile() and not entry.pax_headers, "unsupported tar entry")
            require(entry.name in ("oci-layout", "index.json") or re.fullmatch(r"blobs/sha256/[0-9a-f]{64}", entry.name), "unsafe tar path")
            require(entry.name not in files and 0 <= entry.size <= MAX_BYTES, "duplicate or oversized entry")
            files[entry.name] = archive.extractfile(entry).read()
    require(json.loads(files["oci-layout"]) == {"imageLayoutVersion": "1.0.0"}, "OCI layout")
    for name, blob in files.items():
        if name.startswith("blobs/"):
            require(digest(blob) == "sha256:" + name.rsplit("/", 1)[1], "blob digest")

    def blob(desc):
        require(re.fullmatch(r"sha256:[0-9a-f]{64}", desc["digest"]) is not None, "descriptor digest")
        require(not desc.get("urls"), "external blob")
        value = files["blobs/sha256/" + desc["digest"].split(":")[1]]
        require(len(value) == desc["size"], "descriptor size")
        return value

    index = json.loads(files["index.json"])
    require(index["schemaVersion"] == 2 and len(index["manifests"]) == 1, "single image required")
    root = index["manifests"][0]
    require(root["mediaType"] == "application/vnd.oci.image.manifest.v1+json", "manifest type")
    manifest = json.loads(blob(root))
    require(manifest["schemaVersion"] == 2, "manifest schema")
    config = json.loads(blob(manifest["config"]))
    require(config["os"] == "linux" and config["architecture"] == "arm64", "not ARM64")
    for layer in manifest["layers"]:
        blob(layer)
    return root["digest"]


def collect(api, token, hints, source, private_spool, now=1800000000):
    identity = bind_execution(api, token, *hints, now)
    data = read_regular(source)
    root_digest = validate_oci(data)
    # Recheck authoritative state after reading; no write if auth/re-run changed.
    require(identity == bind_execution(api, token, *hints, now), "identity changed during transfer")
    receipt = identity | {"artifact_digest": digest(data), "manifest_digest": root_digest, "status": "collected-not-published"}
    root = Path(private_spool)
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    require(not root.is_symlink(), "unsafe spool")
    target = root / identity["run_id"]
    try:
        target.mkdir(mode=0o700)  # Exclusive reservation; no overwrite on retry.
    except FileExistsError:
        require((target / "receipt.json").read_bytes() == encode(receipt), "conflicting retry")
        require(digest((target / "image.tar").read_bytes()) == receipt["artifact_digest"], "sealed artifact changed")
        return receipt
    with (target / "image.tar").open("xb") as out:
        out.write(data)
        out.flush()
        os.fsync(out.fileno())
    with (target / "receipt.json").open("xb") as out:
        out.write(encode(receipt))
        out.flush()
        os.fsync(out.fileno())
    # The live collector process/private spool is the trust boundary in this proof.
    # No claim of crash-safe transactions or signed offline attestations.
    return receipt


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description="Inspect one local OCI export; no authorization or publication")
    parser.add_argument("artifact")
    args = parser.parse_args()
    data = read_regular(args.artifact)
    print(json.dumps({"status": "validated-not-published", "artifact_digest": digest(data), "manifest_digest": validate_oci(data)}))
