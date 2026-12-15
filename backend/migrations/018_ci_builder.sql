-- Woodpecker repository/branch that runs a project's pipeline when it is the central
-- builder instead of the project repository. NULL keeps the previous behaviour.
ALTER TABLE ci_runs ADD COLUMN ci_repo TEXT;
ALTER TABLE ci_runs ADD COLUMN ci_branch TEXT;
