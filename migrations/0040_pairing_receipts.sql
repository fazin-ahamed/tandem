-- Public correlation id only. The secret and PKCE verifier remain mandatory.
ALTER TABLE pairing_codes ADD COLUMN reserved_device_id uuid;
