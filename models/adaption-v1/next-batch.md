Generate one batch of fictional developer activity for Tandem. Each record is one supervised example. Export JSONL with exactly two fields, enhanced_prompt and enhanced_completion. Both fields are JSON strings. No Markdown, reasoning, real data, names, code, paths, or prompt text.

First plan the true timeline. Then decide what the sensors could observe. The prompt contains only the observations. The completion contains only labels and split metadata. Never repeat input in the completion. Omit totals and from_ms. Tandem calculates both.

Use this exact format. The example shows the decoded fields of one short record. Do not copy its IDs or timeline.

enhanced_prompt
{"schema_version":"tandem.synthetic.activity.v2","synthetic":true,"session_id":"s7","builder_id":"b7","start_ms":0,"end_ms":120000,"events":[{"timestamp_ms":0,"event_type":"human_prompt","actor":"human","device_id":"d1","project_id":"p1","task_id":"t1"},{"timestamp_ms":5000,"event_type":"agent_run_start","actor":"agent","device_id":"d1","project_id":"p1","task_id":"t1"},{"timestamp_ms":58000,"event_type":"agent_file_change","actor":"agent","device_id":"d1","project_id":"p1","task_id":"t1"},{"timestamp_ms":60000,"event_type":"agent_run_end","actor":"agent","device_id":"d1","project_id":"p1","task_id":"t1","success":true},{"timestamp_ms":60000,"event_type":"human_review","actor":"human","duration_ms":60000,"device_id":"d1","project_id":"p1","task_id":"t1"}]}

enhanced_completion
{"labels":[{"to_ms":5000,"class":"eligible_human"},{"to_ms":60000,"class":"eligible_delegated"},{"to_ms":120000,"class":"eligible_human"}],"metadata":{"split":"train","scenario_family":"reviewed_change","counterfactual_group":null}}

Generate varied 10–45 minute sessions. Start at 0. All times are integer milliseconds. Order events by timestamp, keep durations inside the session and use actual durations for human_edit and human_review. Each label starts at the previous to_ms, beginning at 0. Endpoints strictly increase. The last equals end_ms. Keep one class per instant.

Use only these actor and event_type combinations.
human — human_prompt, human_edit, human_review, human_terminal, human_intervention, human_test, human_preview, project_focus, project_blur
agent — agent_run_start, agent_tool_start, agent_tool_end, agent_file_change, agent_run_end
system — test_end, build_end, device_lock, device_unlock, device_idle, device_resume

Keep device_id, project_id and task_id consistent across related events. Pair agent starts and ends. Use matching operation_id strings for tool pairs. Supply boolean success on outcomes. Allow one concurrent run per project and task.

Label genuine editing, thinking, reading, debugging and review eligible_human. Use eligible_delegated only for useful execution directed and subsequently evaluated by a human on that task. Human work takes precedence over overlapping agent work. Use routine for unattended retries and maintenance, unrelated for other nondevelopment activity, absence for actual time away, unknown when truth is unresolved. Silence alone never proves absence. Do not pad sessions with idle time.

Aim for 40% human, 25% useful delegated, 10% routine, 10% unrelated, 10% absence and 5% unknown by duration across the batch. Include quiet reading versus walking away, failed tests followed by fixes versus abandoned runs, project switching, delayed review, long builds, and agent-only logging.

Make half the examples matched pairs. For some pairs replay exactly the same work with editor and terminal observations removed, keeping the true labels. For others change a decisive action such as reviewing versus abandoning a result and update the labels accordingly. Give each pair one counterfactual_group string, one builder_id and distinct session IDs. Use null for unpaired examples. Every session needs at least one observable event.

Assign about 70% of builders to train, 15% to calibration and 15% to test. Include all three splits. Use fresh opaque IDs. Never reuse session IDs. Keep each builder, pair and event-type sequence within a single split. Vary scenarios and timings. Validate every record before exporting.
