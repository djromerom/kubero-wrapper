-- NULL on existing targets keeps CI-managed bindings distinct from pilot reservations.
ALTER TABLE cd_targets
    ADD COLUMN pilot_pipeline_ready boolean,
    ADD COLUMN pilot_reservation uuid,
    ADD COLUMN pilot_sent_at timestamptz,
    ADD CHECK ((pilot_pipeline_ready IS NULL) = (pilot_reservation IS NULL));
ALTER TABLE cd_deployments
    ALTER COLUMN ci_run_id DROP NOT NULL,
    ALTER COLUMN commit_sha DROP NOT NULL,
    ADD COLUMN source text NOT NULL DEFAULT 'ci',
    ADD COLUMN requested_by uuid,
    ADD FOREIGN KEY (project_id) REFERENCES projects(id) ON DELETE CASCADE,
    ADD CHECK ((source = 'ci' AND ci_run_id IS NOT NULL AND commit_sha IS NOT NULL)
            OR (source = 'nas_pilot' AND ci_run_id IS NULL AND commit_sha IS NULL
                AND image_reference IS NOT NULL AND image_digest IS NOT NULL AND requested_by IS NOT NULL));
CREATE UNIQUE INDEX cd_pilot_attempt ON cd_deployments(project_id, attempt) WHERE source='nas_pilot';
