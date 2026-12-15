CREATE TABLE ci_push_notifications (
    project_id UUID PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    signal UUID NOT NULL,
    next_poll_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX ci_push_notifications_due ON ci_push_notifications(next_poll_at);

ALTER TABLE projects
    ADD COLUMN cd_next_check_run UUID,
    ADD COLUMN cd_next_check_at TIMESTAMPTZ;

ALTER TABLE cd_deployments DROP CONSTRAINT cd_deployments_status_check;
ALTER TABLE cd_deployments ADD CONSTRAINT cd_deployments_status_check CHECK (status IN
    ('queued','applying','verifying','ready','available','blocked','failed','superseded'));
DROP INDEX cd_one_active_per_project;
CREATE UNIQUE INDEX cd_one_active_per_project ON cd_deployments(project_id)
    WHERE status IN ('queued','applying','verifying','ready');
