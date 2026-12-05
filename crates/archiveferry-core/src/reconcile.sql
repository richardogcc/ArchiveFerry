-- Scope is one export/account per job. Never cross directories to borrow a sidecar.
UPDATE entries AS s SET relation=CASE
 WHEN (SELECT count(*) FROM entries m WHERE m.path=s.target AND m.kind IN ('photo','video'))=0 THEN 'orphan'
 WHEN (SELECT count(*) FROM entries m WHERE m.path=s.target AND m.kind IN ('photo','video'))<>1 THEN 'ambiguous'
 WHEN (SELECT count(*) FROM entries j WHERE j.target=s.target AND j.kind='sidecar')<>1 THEN 'ambiguous'
 WHEN s.title IS NULL OR s.title='' OR instr(s.title,'/')<>0 OR NOT (s.target=s.title OR substr(s.target,-length(s.title)-1)='/'||s.title) THEN 'title-conflict'
 ELSE 'exact' END WHERE s.kind='sidecar';
UPDATE entries AS s SET media_id=(SELECT m.id FROM entries m WHERE m.path=s.target AND m.kind IN ('photo','video')) WHERE relation='exact';
UPDATE entries AS m SET output='Library/'||COALESCE(
 (SELECT strftime('%Y/%m',s.captured,'unixepoch') FROM entries s WHERE s.media_id=m.id),
 'Unknown-Date')||'/'||output WHERE kind IN ('photo','video');
UPDATE entries SET output='Evidence/'||output WHERE kind NOT IN ('photo','video','directory');
