-- SPDX-License-Identifier: AGPL-3.0-only
-- Browser pairing. A code made for a browser sign-in keeps the PKCE challenge of the computer that asked for it, and
-- its exchange needs the matching verifier. Codes typed in by hand keep this column empty.
ALTER TABLE pairing_codes ADD COLUMN challenge text CHECK (challenge IS NULL OR char_length(challenge) = 43);
