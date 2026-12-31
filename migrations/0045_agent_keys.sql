-- A separate bearer prefix and this binding keep remote jobs out of the
-- ordinary recorder API. Revocation and account deletion use devices.
ALTER TABLE devices ADD COLUMN agent_project uuid;
ALTER TABLE devices ADD CONSTRAINT devices_agent_project_fk
    FOREIGN KEY (agent_project, user_id) REFERENCES projects(id, user_id) ON DELETE CASCADE;
