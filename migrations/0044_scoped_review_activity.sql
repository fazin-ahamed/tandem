-- SPDX-License-Identifier: AGPL-3.0-only
-- Only open reviews need the new project-scoped check. Older findings/prints are never trusted
-- by the new reader, including if a pre-upgrade worker finishes late. Stop old workers first.
-- Spread jobs over an hour rather than flooding a school's instance at the time of an upgrade.
UPDATE submission_checks c SET state = 'waiting', findings = '[]', facts = NULL, tries = 0,
    due_at = now() + (random() * interval '1 hour'), checked_at = NULL
FROM submissions s WHERE s.id = c.submission_id AND s.days IS NOT NULL
    AND s.state IN ('waiting', 'held', 'second', 'fixes') AND c.kind = 'activity';
