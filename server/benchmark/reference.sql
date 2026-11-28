-- SPDX-License-Identifier: AGPL-3.0-only
-- Seed only the disposable database created by run.py.
BEGIN;
INSERT INTO members(handle)
SELECT 'builder-' || id FROM generate_series(1,15488) id;
INSERT INTO projects(member_id,label)
SELECT id, 'Synthetic project' FROM members;
INSERT INTO devices(member_id,digest,label,project_scope)
SELECT member_id,sha256(convert_to(lpad(member_id::text,43,'b'),'UTF8')),'Synthetic device',ARRAY[id]
FROM projects;
INSERT INTO sessions(digest,member_id,expires_at)
SELECT sha256(convert_to(lpad(id::text,43,'a'),'UTF8')),id,now()+interval '1 day' FROM members;
INSERT INTO reviewers(member_id) VALUES (15488);
INSERT INTO sync_days(device_id,day,revision,digest)
SELECT id, :base_day+day_no*86400,1,decode('00','hex') FROM devices CROSS JOIN generate_series(0,23) day_no;
INSERT INTO intervals(device_id,day,start_s,end_s,project,human_supported)
SELECT d.id,v.day,v.day+600+part*300,v.day+600+part*300+265+
    CASE WHEN part<3 OR (d.member_id-1)*24+(v.day-:base_day)/86400<2544 THEN 1 ELSE 0 END,
    p.id,part%2=0
FROM sync_days v JOIN devices d ON d.id=v.device_id JOIN projects p USING(member_id)
CROSS JOIN generate_series(0,3) part;
INSERT INTO submissions(owner,project,reviewer,start_s,end_s,project_label,commit_url,grant_expires,sample_policy)
SELECT member_id,id,15488,:base_day,:base_day+86400,label,'',now()+interval '1 day',2
FROM projects WHERE member_id<=2000;
INSERT INTO submitted_ranges(submission,position,start_s,end_s,human_supported,sample)
SELECT s.id,row_number() OVER(PARTITION BY s.id ORDER BY i.start_s),i.start_s,i.end_s,i.human_supported,
    CASE WHEN i.human_supported THEN 'random' ELSE 'lower coverage' END
FROM submissions s JOIN intervals i ON i.project=s.project AND i.day=:base_day;
INSERT INTO sample_evidence(submission,position,editor_count,interaction_count,agent_starts,agent_stops)
SELECT submission,position,20,12,1,1 FROM submitted_ranges;
COMMIT;
ANALYZE;
