-- Retain a stable binding across CI runs and manual retries.
CREATE TABLE cd_targets (
    project_id UUID PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    pipeline TEXT NOT NULL,
    phase TEXT NOT NULL,
    context TEXT NOT NULL,
    team TEXT NOT NULL,
    app_name TEXT NOT NULL,
    repository TEXT NOT NULL,
    app_uid TEXT,
    UNIQUE (pipeline, phase, app_name)
);

CREATE UNIQUE INDEX ci_runs_project_identity ON ci_runs(project_id, id);
CREATE TABLE cd_deployments (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    project_id UUID NOT NULL,
    ci_run_id UUID NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt > 0),
    status TEXT NOT NULL CHECK (status IN
        ('queued','applying','verifying','available','blocked','failed','superseded')),
    commit_sha TEXT NOT NULL,
    image_reference TEXT,
    image_digest TEXT,
    message TEXT,
    next_poll_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    started_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    FOREIGN KEY (project_id,ci_run_id) REFERENCES ci_runs(project_id,id) ON DELETE CASCADE,
    UNIQUE (ci_run_id,attempt)
);
CREATE UNIQUE INDEX cd_one_active_per_project ON cd_deployments(project_id)
    WHERE status IN ('queued','applying','verifying');
CREATE INDEX cd_latest_publication ON ci_runs(project_id,created_at DESC,id DESC)
    WHERE status='published';
