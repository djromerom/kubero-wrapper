ALTER TABLE users ADD CONSTRAINT users_role_check CHECK (role IN ('atlas', 'admin', 'developer'));

CREATE UNIQUE INDEX users_single_atlas_role ON users (role) WHERE role = 'atlas';

CREATE TABLE user_role_changes (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor_id UUID NOT NULL,
    user_id UUID NOT NULL,
    previous_role VARCHAR(50) NOT NULL,
    new_role VARCHAR(50) NOT NULL,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
