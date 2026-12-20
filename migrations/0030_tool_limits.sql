-- Latest usage only. No account identifiers, credentials or request history.
CREATE TABLE tool_limits (
    device_id uuid NOT NULL REFERENCES devices ON DELETE CASCADE,
    tool text NOT NULL CHECK (tool IN ('codex', 'claude-code')),
    snapshot jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (device_id, tool)
);
