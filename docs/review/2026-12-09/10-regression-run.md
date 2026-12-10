# Review 10: regression run against inventory 08

*2026-12-09, stage S7b. Branch `worktree-agent-aeaa3d539ec25371e`, cut from `phase0-tauri-spike`
at `f2778a7` (S1a–S6b merged). Headless and offline; synthetic data only. No app code was
changed. Two small test files were added (below).*

## What was run

| Suite | Command | Result |
|---|---|---|
| Rust | `cargo test --workspace --locked --offline` (inside `scripts/check.ps1`) | On the merged code: **574 passed, 0 failed, 5 ignored** (the 3 live-Ollama tests, `real_ollama_lists_models`, `real_ollama_details_and_loaded`, `live_read_only_smoke`, plus 2 opt-in tests). Before the S7a merge: 597 passed / 5 ignored (602 listed by `-- --list`); the 23 fewer are the egui-screen tests removed with the egui app. |
| UI (Node) | `node --test "app/ui/tests/*.test.js"` | **265 passed, 0 failed** before this stage's tests; **270 passed** with the 5 added here (see the final gate below) |
| Self-tests | plain and chat, release build, through `scripts/check.ps1` | see "Final gate" |
| Whole gate | `powershell -File scripts/check.ps1` | see "Final gate" |

Baseline in inventory 08 (commit `0339a23`): 321 Rust, 134 UI. Ledger before S2: 321 / 134.

**Every test name cited in inventory 08 was checked against today's test list** (a script over
`cargo test -- --list` and the Node test names; scratch only). 219 names match exactly, 28 match
as a prefix (`send_*`, `budget_*`), and the rest are command or module names, not tests. Five
cited tests were **renamed or replaced** by later stages, each with a stronger successor:

| Name in 08 | Replaced by | Why |
|---|---|---|
| `edit_works_only_on_the_last_user_message_and_drops_its_reply` | `chat::service::tests::edit_works_on_your_messages_and_keeps_the_old_reply_as_a_version` + `s6a_tests` (11) | S6a: any message editable, old replies kept as versions |
| `ollama::tests::nothing_listening_fails_at_once_without_retry` | `nothing_listening_is_retried_visibly_then_fails` | S5 (D16): a cold-start "connection refused" is now retried, visibly |
| `applog::page_errors_are_limited_per_minute_and_length_capped` | `applog::tests::page_errors_keep_only_type_and_location_and_are_limited_per_minute` | S2a (D19) structured logs |
| `applog::a_message_cannot_fake_a_second_line_and_long_ones_are_cut` | `applog::tests::a_value_cannot_fake_a_second_line_or_a_field_and_long_ones_are_cut` | S2a |
| module paths `uploads_tests`, `preview::check_tests`, `preview::service_tests`, `request_record_tests`, `data::usage_tests` | `uploads::service::tests`, `preview::check::tests`, `preview::service::tests`, `chat::request_record::tests`, `data::usage::tests` | module layout; same tests |

**Tests added in S7b** (commit `4807200`; test files only):
- `app/ui/tests/shortcuts.test.js` (3 tests): every shortcut in `shortcutList` (both send-key
  settings) has a known handler, and each handler is still in the page code. **Static**: it reads
  the source; it does not press keys. It catches a listed shortcut losing its handler.
- `app/ui/tests/ipc.test.js` (2 tests): every command name the page invokes (75 names) is
  declared in `build.rs` (77 commands; a Rust test keeps `build.rs`, `main.rs` and the
  capabilities equal). Closes command-*name* drift (07 G12); argument names are still unchecked.
  The two declared commands the page never invokes are `chat_create` (chats are created by the
  first send) and `diag_export` (no UI button yet, documented in HANDOFF).

## How to read the status column

- **PASS**: every behaviour in the row has an automated test that ran and passed today (Rust,
  Node, or a self-test check that fails the run). "ST" = chat self-test (real WebView2, fake
  Ollama, checks in `diag/selftest*.rs`); "PST" = plain self-test.
- **PASS + NOT TESTED (manual)**: the logic passes automatically; the named part (usually DOM
  wiring, a real window, a real dialog) has no automated test. The manual check is given.
- **NOT TESTED (manual)**: no automated cover. One-line manual check given.
- **FAIL / BLOCKED**: none found in this run.

**After the S7a merge** (`4beebac`, merged into this branch as `0c911d6`), the core tests that
used to live in the root (egui) crate are in `crates/observatory-core/tests/` (readings 7,
sampler_lifecycle 8, telemetry_contract 5, telemetry_units 4, history 6; 30 in all). Rows below
cite them there, and they ran and passed in the merged gate. The tests of the egui screens went
with the egui app, whose removal the owner approved; that is not counted as a regression.

## 1. Monitor

| Item | Status | Evidence | Manual check |
|---|---|---|---|
| CPU / RAM cards (values, binary units, missing = dash) | PASS | `observatory-core/tests`: telemetry_contract (5), telemetry_units (4), readings (7); `format.test.js` (6); ST waits for live fields | — |
| GPU / VRAM cards (usage, VRAM, temp, power, starting/unavailable, empty VRAM reason) | PASS | `gpu::tests::parses_a_sample_nvidia_smi_line`, `unsupported_fields_are_none_not_zero`, `impossible_values_are_dropped`, `non_data_lines_are_rejected`, `stale_readings_are_unavailable`, `missing_tool_is_reported_in_plain_words`; `gpu.test.js` (5); `announce.test.js › "the VRAM card says why it is empty"`; PST | — |
| `nvidia-smi` supervised, stopped on drop, paused while hidden | PASS + NOT TESTED (manual) | `gpu::tests::reads_lines_from_a_fake_tool_and_stops_cleanly`, `pause_ends_the_tool_and_resume_starts_it_again`, `a_quick_minimise_and_restore_never_reports_the_tool_as_stopped`; `child::tests::closing_the_job_kills_its_processes`, `supervised_children_join_the_process_job` | Minimise the real window for 10 s: no `nvidia-smi.exe` in Task Manager; restore: GPU card live again |
| Freshness / status line | PASS | `observatory-core/tests/readings.rs` `freshness_*`, `a_sample_from_the_future_counts_as_zero_age`; `format.test.js`; PST | — |
| Sampler lifecycle | PASS | `observatory-core/tests/sampler_lifecycle.rs` (8) (the 4 `live_app` tests drove egui screens and went with the app) | — |
| History window picker (1 / 5 / 15 min) | PASS + NOT TESTED (manual) | `areas.test.js › "history window labels"`; ST/PST chart points. `telemetry_history` clamp still has no test | Switch 1 → 15 min: the charts redraw with the longer window |
| Charts (bucketing, gaps, ticks, scale labels, hover nearest) | PASS | `observatory-core/tests/history.rs` (6); `chart.test.js` (9); `polish.test.js › "the chart labels both ends of its scale"` | — |
| Chart Fit toggle (remembered per chart; disabled when empty) | PASS + NOT TESTED (manual) | `chart.test.js › "fixed scale is 0–100; fit hugs"`; S6b screenshot of the disabled state only | Turn Fit on, restart: still on; on an empty chart Fit is greyed out |
| Chart keyboard (←/→/Home/End/Esc) | NOT TESTED (manual) | none | Tab to a chart, press ←/→/Home/End: the crosshair moves; Esc hides it |
| Sources line under the charts | NOT TESTED (manual) | none | The line under the charts names where each value comes from |
| Loaded models card (where, unload time, Unload, refresh only while visible) | PASS + NOT TESTED (manual) | `settings::service::tests::loaded_models_and_unload_one_model_only`, `ollama::tests::loaded_models_and_unload`, `features.test.js › "loaded models say where they sit"` | With a model loaded, leave the Monitor: no `/api/ps` calls in the Ollama log while away |
| Recent events card (S5, filter, never content) | PASS | `events::tests` (2); `context.test.js › "events: plain kind names…"`, `"the event log card polls only while the Monitor is shown"`; ST `verify_events` | — |
| Monitor layout (Loaded models near the top, wide layout) | NOT TESTED (manual) | headless screenshots in `s6b-shots/` only | Real window at full width: Loaded models beside the cards from ~1400 px |

## 2. Chat

| Item | Status | Evidence | Manual check |
|---|---|---|---|
| Chat list: groups, newest first, index (S6a) | PASS | `tests::list_is_newest_first`, `list_skips_damaged_files_and_strangers`; `index_tests` (10); `chat.test.js › "chat list groups follow LOCAL"`, `"groupChats keeps the newest-first order"`; ST (124 seeded chats, list roles) | — |
| Virtual chat list (keyboard, one tab stop, scroll kept) | PASS + NOT TESTED (manual) | `history.test.js` list tests (7); ST `selftest_history` (End/ArrowUp/Home, one tab stop) | Scroll a long list in the real window: smooth, no jumps |
| Damaged chats shown, moved aside | PASS | `chat::storage_tests::damaged_chat_files_are_listed_and_moved_aside_never_deleted`; `durability_tests::damaged_chats_are_listed_with_the_reason_and_moved_aside_on_request`; `storage.test.js › "Data › Files that need attention"`, `"the Data card asks before moving a file and never deletes"` | — |
| Pinned chats first, pin/unpin | PASS | `tests::pinning_adds_one_key_keeps_the_time_and_unpinning_restores_the_bytes`, `chat::service::tests::pin_export_and_delete_all`; `features.test.js › "pinned chats come first"` | — |
| New chat (button, Ctrl+Shift+O, palette) | PASS + NOT TESTED (manual) | `chat::service::tests::list_get_create_rename_and_delete`; ST; `shortcuts.test.js` (handler present, static) | Ctrl+Shift+O opens an empty chat |
| Search chats (box, Ctrl+Shift+F, stale searches stopped) | PASS + NOT TESTED (manual) | `tests::search_matches_title_or_message_with_snippet`, `snippet_counts_like_javascript`; `index_tests::an_overtaken_search_stops_and_a_current_one_matches_the_plain_search`; `polish.test.js › "palette: chats are found by title"`; `shortcuts.test.js` (static) | Ctrl+Shift+F, type a word: matching chats with a snippet |
| Rename (header, list F2, dialog) | PASS + NOT TESTED (manual) | `list_get_create_rename_and_delete`, `a_title_the_user_chose_is_kept`; `history.test.js` (F2 in the list's keys) | Rename via the dialog; the list updates |
| Delete one chat (confirm, to trash) | PASS + NOT TESTED (manual) | `deleting_a_chat_stops_its_reply_first`, `delete_refuses_while_the_reply_is_still_stopping`; `s3_tests::a_chat_and_its_uploads_move_out_and_back_byte_for_byte` | Delete asks first; the chat appears in Settings › Data › Trash |
| Collapse chat list (Ctrl+B, remembered) | NOT TESTED (manual) | `shortcuts.test.js` (handler present, static only) | Ctrl+B hides the list; restart: still hidden |
| Export Markdown / JSON, chosen folder, Open folder | PASS + NOT TESTED (manual) | `pin_export_and_delete_all`, `extras::tests::export_names_are_safe_and_dated`, `s6a_tests::the_json_export_is_local_v1_with_the_shown_conversation_in_messages`; `features.test.js` export (3); `backup.test.js › "backup, restore and export never send a path"`; `polish.test.js › "Open folder next to a file"` | "Export chat…" to a folder chosen in the system dialog (native picker never run headlessly) |
| Send (stream, title, save in LOCAL's shape) | PASS | `send_creates_a_chat_titles_it_streams_and_saves_locals_shape`, `send_rejects_bad_input_before_saving_anything`, `history_follows_locals_rules`, `requests_carry_the_system_prompt_thinking_and_options`, `defaults_send_no_system_prompt_thinking_off_and_no_options`; `ollama::tests::streams_text_and_reasoning_split_anywhere_including_inside_utf8`; `chat.test.js › "a full turn"`; **ST** | — |
| Send key (Enter vs Ctrl+Enter), key hint | PASS + NOT TESTED (manual) | `features.test.js › "the send key follows the setting"`; `shortcuts.test.js` (static); ST clicks Send | With Ctrl+Enter chosen, Enter makes a new line |
| Stop (button, Esc), stop on window close | PASS + NOT TESTED (manual) | `stop_mid_stream_keeps_the_partial_reply`; `ollama::tests::cancel_mid_stream_finishes_cancelled_promptly`, `cancelled_before_start_still_finishes_once`; `lifecycle::shutdown::tests::exit_saves_a_streaming_reply_as_stopped_within_the_bound`; `chat.test.js › "…cancel keeps the text as stopped"`; `shortcuts.test.js` (Esc handler, static) | Esc during a reply stops it; closing the window mid-reply keeps the text as stopped |
| One reply per chat at a time | PASS | `a_busy_chat_rejects_new_turns_but_other_chats_still_run`, `delete_all_waits_for_a_running_reply`; one instance + data lock (`lifecycle::lock::tests` 4) | — |
| Edit any message (↑ in empty box, versions) | PASS + NOT TESTED (manual) | `edit_works_on_your_messages_and_keeps_the_old_reply_as_a_version`, `editing_the_first_message_retitles_the_chat`, `s6a_tests::editing_an_earlier_question_…`, `editing_within_a_version_…`; `branches::tests` (12); `uploads::service::tests::edit_keeps_the_files_and_allows_empty_text`; ST (edit earlier question "2 / 2"); `shortcuts.test.js` (↑, static) | ↑ in an empty box opens the last question for editing |
| Regenerate (versions kept) | PASS | `regenerate_drops_the_trailing_reply_and_answers_again`, `regenerate_refuses_when_there_is_nothing_to_answer`, `s6a_tests::regenerating_repeatedly_keeps_every_reply_as_a_version`, `a_reply_kept_by_an_unfinished_regenerate_…`; ST ("2 / 2", "1 / 2") | — |
| Version switch ‹ 1/2 › | PASS + NOT TESTED (manual) | `s6a_tests::switching_versions_moves_nothing_in_the_list_and_keeps_what_was_sent_correct`, `switching_is_refused_while_busy_…`; `history.test.js` versions (4); ST | Screen reader hears "Showing version 2 of 3." once |
| Errors, failed and interrupted replies, save failures | PASS | `a_failing_ollama_saves_the_error`, `ollama_stopping_mid_turn_is_a_failed_reply_not_a_rejection`, `an_over_long_chat_gets_locals_wording_and_keeps_partial_text`; `chat::request_record::tests::a_reply_that_cannot_be_saved_reaches_the_page_with_the_reason`; `ollama::tests::error_line_mid_stream_…`, `a_stream_that_ends_without_done_fails`, `first_byte_timeout_fails_a_silent_server`, `stall_timeout_…`; `security_tests` reply size and done; `storage.test.js › "the page handles save_failed"`; `announce.test.js` error-text tests (6) | — |
| Retries (≤ 3, visible, cancel, no duplicate) | PASS + NOT TESTED (live) | `ollama::tests::busy_replies_are_retried_before_any_content`, `retries_stop_at_the_attempt_limit`, `no_policy_makes_more_than_three_attempts`, `a_first_byte_timeout_is_retried_only_once`, `a_stream_cut_after_content_is_never_retried`, `cancel_during_a_retry_wait_ends_the_turn_cancelled`, `retry_delays_grow_and_are_capped`; `s5_tests::a_busy_ollama_is_retried_visibly_and_the_message_is_not_duplicated`, `retry_after_a_failure_resends_the_same_turn_without_a_second_question`; `context.test.js › "a retry is a visible pause"`; ST `verify_retry_chat` (one 503) | What a real busy Ollama returns (S5 live check) |
| Context overflow (no silent truncation, actions) | PASS + NOT TESTED (live) | `ollama::tests::a_context_overflow_refusal_becomes_a_typed_error`, `overflow_wording_without_numbers_and_in_the_stream`; `s5_tests::an_over_long_request_is_refused_typed_and_never_truncated`, `a_prompt_evaluated_far_below_the_estimate_is_flagged`; `context.test.js` overflow (2); ST `verify_overflow_chat` | Real Ollama returns 400 for `truncate:false` (S5 live check; seen once in D14 with `stream:false`) |
| Estimate, meter, compaction (summaries, undo) | PASS | `chat::context::tests` (8); `s5_tests::a_summary_round_trip_never_touches_the_original_messages`, `the_estimate_covers_the_whole_request_…`, `the_effective_context_comes_from_the_loaded_model_never_the_trained_length`; `local_v1::tests::a_chat_with_summaries_round_trips_byte_for_byte_…`; `context.test.js` (meter, warning, ranges, summaries); ST | — |
| Reasoning block, thinking state, think toggle | PASS | `requests_carry_the_system_prompt_thinking_and_options`; `ollama::tests::blank_system_prompt_is_left_out_and_think_is_sent_when_supported`; `settings.test.js` (2); **ST** (stored reasoning) | — |
| Stats line under a reply | PASS | `ollama::tests::length_means_max_tokens_and_missing_stats_stay_none`; `settings::tests::extra_stats_follow_locals_keys`; `chat.test.js` stats (3) | — |
| Markdown rendering incl. adversarial input | PASS | `chat.test.js` blocks/streaming/raw HTML (5); `markdown.test.js` (12, incl. 100 KB < 250 ms and 1 MB < 1 s per adversarial input); ST (bold and code block) | — |
| Copy message / Copy code | NOT TESTED (manual) | none | Copy a reply and a code block; paste into Notepad: exact text |
| Links: browser, deceptive and look-alike, file-read question, menu, Copy link | PASS + NOT TESTED (manual) | `external::tests` (6); `security_tests::held_links_that_are_not_plain_web_addresses_are_never_opened`; `chat.test.js` links (2); `security.test.js` (6 incl. outbound-link question after reads); `markdown.test.js` look-alike (2) | Right-click a link → Copy link; a link click opens the default browser |
| Attachments (picker, drop, paste, chips, PDF, limits, headers fail closed) | PASS + NOT TESTED (manual) | `uploads::service::tests` (9); `security_tests::huge_pictures_and_reserved_names_are_refused`, `picture_headers_follow_the_shared_fixture_and_fail_closed`; `attach.test.js` (9); ST pdf.js worker step (PDF + CJK text) | Drag a file in, paste an image, remove a chip |
| Imported chats whose files are missing | PASS | `uploads::service::tests::imported_messages_use_uploads_that_resolve_and_name_the_rest` | — |
| Skills in chat (`/name`, chips, `load_skill`, budget) | PASS | `skills::` tests (45+); `tools.test.js` skill chips (2); **ST** (`load_skill` round) | — |
| File lookups (Coding profile): tools, limits, chips, engine | PASS | `dev::` tests; `permissions::tests` (33+, incl. `revoking_mid_reply_refuses_the_next_call`); `security_tests` lookup limits; `tools.test.js`, `polish.test.js` chips; ST `verify_lookup` (read_file end to end through the engine) | — |
| Folders bar (Add folder, attach from folders, Up) | PASS + NOT TESTED (manual) | `dev::service::tests::browse_and_attach_only_work_inside_allowed_folders`, folder add/remove/limit/refusal tests; `tools.test.js › "Developer mode comes only from the core"` | Add a folder (native confirm appears), browse, attach a file |
| Ask card (Deny / once / this chat / always for folder, countdown) | PASS + NOT TESTED (manual) | `dev::` ask tests (4); `permissions::tests` ask/rule tests; `features.test.js › "the ask card names the tool…"`; `permissions.test.js › "ask card: the scope line and buttons"` | "Always for this folder" shows the native confirmation |
| Find in chat (Ctrl+F, Enter/Shift+Enter, counter, Esc, placeholders) | PASS + NOT TESTED (manual) | `features.test.js` find (6); `history.test.js › "a placeholder counts the same matches"`; ST (find far up counts and draws the match); `shortcuts.test.js` (static) | Ctrl+F in a chat, Enter/Shift+Enter step, Esc closes |
| Side chat (open, main-chat copy, send, stop, clear, Ctrl+Shift+S) | PASS + NOT TESTED (manual) | `side_chat::service::tests` (10); `side.test.js` (3); **ST** (side reply and note); `shortcuts.test.js` (static) | Ctrl+Shift+S opens and closes it |
| HTML preview (sanitise, isolated frame, widths, copy) | PASS | `preview::check::tests` (6), `preview::service::tests` (4), `security_tests::held_the_preview_check_…`; `preview.test.js` (10); **ST** (isolation probe, corpus, hostile page vs canary) | — |
| What was sent (summary, rounds, permissions, timeline, Copy JSON) | PASS | `chat::request_record::tests` (14 incl. `growth_is_linear_not_quadratic`, `a_3000_message_chat_stays_under_10_mib_and_opens_fast`); `request_bodies_are_rebuilt_exactly_as_sent`, `…placeholders…`; `request_body::tests::placeholders_name_the_image_…`; `tools.test.js`, `features.test.js`, `context.test.js` timeline; **ST** (`chat_request_body`) | — |
| Model picker (installed models, status, narrow header) | PASS | `models_lists_local_models_only`, `models_with_nothing_listening_is_unreachable_not_an_error`, `an_empty_model_name_uses_the_default_model_from_settings`; `ollama::tests::model_list_drops_cloud_models_and_sorts_by_name`, `cloud_detection_matches_local_rules`; `chat.test.js › "model picker"`; `polish.test.js` (2); **ST** | — |
| Fit check (VRAM) | PASS | `features.test.js` fit (5) | — |
| Context meter and warnings | PASS | `settings.test.js` meter and warnings (4); `context.test.js › "the meter shows used / effective"`, `"a warning from ~85%"` | — |
| Empty state and starter chips | PASS | `polish.test.js › "Developer mode starter questions name the allowed folders"`; `tools.test.js › "Developer mode comes only from the core…"` | — |
| Jump to latest button | NOT TESTED (manual) | none | Scroll up in a long chat: "Jump to latest" appears and goes to the end |
| Long chats (thousands of messages) | PASS | `a_3000_message_chat_stays_under_10_mib_and_opens_fast`; `durability_tests::a_save_that_would_pass_the_read_limit_is_refused_and_the_file_is_unchanged`; `security_tests::listing_chats_stays_linear_in_file_size`; `history.test.js` windowing (6); ST (80-turn chat windowed) | — |
| Read-only (newer-version) chat | PASS | `chat::storage_tests::a_chat_from_a_newer_version_opens_read_only_and_is_never_rewritten`; `local_v1::tests::a_newer_chat_is_listed_read_only_…`; `storage.test.js › "a read-only chat switches the composer off"` | — |

## 3. Settings

| Item | Status | Evidence | Manual check |
|---|---|---|---|
| Custom instructions (Save, Undo) | PASS + NOT TESTED (manual) | `theme_instructions_and_reasoning_are_saved`; `skills::…the_owners_own_instructions_come_last…`; `side_chat::…the_owners_instructions_come_before_the_intro` | Type, Save, reload: kept; Undo changes restores |
| About › Log folder (Open, Copy path) | PASS | `data::folders::tests` (5); `applog::tests` (15); `polish.test.js › "Open folder next to a file"`; **ST** (`data-log-dir`) | — |
| About › Version | NOT TESTED (manual) | `release_tests::version_is_written_once_in_the_workspace` checks the source of the number, not the row | Settings › General shows the installed version (0.1.0 once bumped) |
| Model for new messages | PASS | `switching_the_default_model_checks_it_exists`; `chat.test.js › "model picker"` | — |
| About this model | PASS | `model_details_show_what_the_model_tab_needs`, `ollama_being_off_is_a_plain_error`; `ollama::tests::model_details_*` (2), `parameters_text_parses_like_local`; `settings.test.js › "model facts read plainly"` | — |
| Loaded right now + Unload (confirm) | PASS + NOT TESTED (manual) | `loaded_models_and_unload_one_model_only`; `features.test.js` | Unload asks first |
| Generation: settings for (model), think, eight options | PASS | `per_model_choices_are_written_in_locals_order`, `reset_clears_options_but_keeps_the_thinking_choice`, `generation_options_are_range_checked`, `card_defaults_fill_only_unset_values`, `model_card_values_fill_only_what_the_model_leaves_unset`; `ollama::tests::options_fail_closed`; `settings.test.js` (4) | — |
| Reset to recommended (confirm) | PASS + NOT TESTED (manual) | `reset_clears_options_but_keeps_the_thinking_choice`; `settings.test.js › "recommended values"` | Reset asks first |
| Interface: theme, text size, density, send key, hint, reasoning | PASS | `theme_instructions_and_reasoning_are_saved`, `interface_choices_and_ask_before_lookup_are_checked_and_merged`; `settings::tests::observatory_keys_are_cleaned_and_kept_out_of_locals_shape`; `settings.test.js › "theme…"`; `features.test.js` interface (3); `contrast.test.js` (4) | — |
| Profiles and permissions (replaces "Mode"), raises need native confirmation | PASS + NOT TESTED (manual) | `permissions::tests` (incl. `every_raise_prompt_names_its_exact_scope`, `the_plugins_mapping_would_turn_escape_into_a_yes_so_it_is_not_used`, `a_second_raise_while_a_dialog_is_open_is_refused_not_queued`, token tests); `settings_values_are_checked`; `permissions.test.js` (12) | **The native dialog has never been seen**: raise to Coding, check Cancel is the default and Esc/close refuse |
| Keyboard shortcuts card and dialog | PASS + NOT TESTED (manual) | `features.test.js` (`shortcutList` import), `settingssearch.test.js › "the shortcut list names the Settings search keys"`; `shortcuts.test.js` (list ↔ handlers, palette entry) | Ctrl+K → "Keyboard shortcuts" opens the dialog |
| Per-row reset to default | PASS + NOT TESTED (manual) | `defaults_are_locals`; `settings::tests::defaults_like_local`; `features.test.js › "interface settings fill defaults"`; `folder_settings_are_saved_checked_and_reset_to_the_default` | Change a row, press its Reset |
| Skills: switches, CORE.md, your skills, audit, starters | PASS + NOT TESTED (manual) | `skills::` tests (45+); `tools.test.js` skills (4) | CORE.md "Restore the original" button |
| Developer: folders, lookups limit, ask before each lookup, saved permissions | PASS | `dev::` folder tests; `security_tests::stored_folders_are_checked_again_…`, `import_cannot_allow_a_network_share`; `permissions::tests` rule list/reset; `security.test.js › "Settings › Developer names stored folders…"`; `tools.test.js`; `permissions.test.js › "saved rules"` | — |
| Usage: disk space, models folder, per-model totals, side chat counts | PASS + NOT TESTED (manual) | `data::usage::tests` (6 incl. `network_folders_are_refused_before_any_access`, `the_models_folder_saved_in_the_settings_is_the_one_measured`); `side_chat::…finished_side_replies_are_counted…`; `data.test.js` (4); `polish.test.js` sizes (3) | Side chat counts card shows after a side reply |
| Data: LOCAL folder, conflicts, dry run, smart import, progress, cancel | PASS | `data::import::tests` (incl. `a_network_folder_is_refused_for_import`, `only_a_real_local_folder_is_accepted`); smart import tests; `tests::import_*` (2); `uploads` import tests; `security_tests` import tests (4); `data.test.js` (3); `backup.test.js` smart import and progress (2) | Real LOCAL import is last on the owner's list (below) |
| Data: back up, restore (dry run, staged, rollback), trash | PASS + NOT TESTED (manual) | `data::backup::tests`, `data::restore::tests`, `data::trash`, `data::manifest`, `data::safety`, `data::picker::tests` (see `cargo test -- --list`); `permissions` restore tests (2); `backup.test.js` (11) | Choose a backup folder in the native picker; run a restore through a restart |
| Delete all chats (type DELETE ALL; to trash) | PASS + NOT TESTED (manual) | `pin_export_and_delete_all`, `delete_all_waits_for_a_running_reply`; `backup.test.js › "emptying the trash needs the words typed"` | The typed DELETE ALL dialog |
| Settings tabs, last tab remembered, search | PASS + NOT TESTED (manual) | `settingssearch.test.js` (9); ST (page renders) | Restart: the last tab opens |
| Settings load failure shown on the page | PASS + NOT TESTED (manual) | `lifecycle.test.js › "nothing is touched while the settings could not be loaded"`; S6b screenshot (banner with Try again) | — (seen headlessly only) |
| Damaged / wrong-shape / BOM / newer settings file | PASS | `settings::tests` (BOM, damaged, wrong shape, newer, two damages, concurrent); `settings::service::tests::a_damaged_or_wrong_shape_settings_file_is_named_and_copied_before_the_reset`, `a_settings_file_from_a_newer_version_is_read_but_every_save_is_refused`, `a_settings_file_with_a_byte_order_mark_keeps_its_values` | — |

## 4. Palette, shortcuts, Roadmap, shell, start-up

| Item | Status | Evidence | Manual check |
|---|---|---|---|
| Palette (matching, ranking, chats, icons, keys) | PASS + NOT TESTED (manual) | `areas.test.js` palette (4); `polish.test.js` palette (2). Running each of ~35 actions is untested | Run five actions from Ctrl+K (theme, new chat, Settings: search, log folder, shortcuts) |
| Ctrl+K, Ctrl+Shift+O, Ctrl+Shift+F, Ctrl+B, Ctrl+Shift+S, ↑, Esc | NOT TESTED (manual) for the effect; handlers present (static) | `shortcuts.test.js` (3) | Press each once in the real window |
| Ctrl+F / Enter / Shift+Enter (find and Settings search) | PASS + NOT TESTED (manual) | `features.test.js › "next and previous wrap round"`; `settingssearch.test.js`; `shortcuts.test.js` | as above |
| Roadmap page | PASS | `areas.test.js` planned areas (2) (`catalogue.rs` tested the egui pages and went with them) | — |
| Navigation and routes | PASS | `areas.test.js › "routes: known pages open"`; `history.test.js › "the shell hides only pages"`, `"pages find their own root"`; ST | — |
| Error banner, toasts, JS error capture | PASS | `applog::tests::page_errors_keep_only_type_and_location_and_are_limited_per_minute`; `announce.test.js` error text (6); **ST** (`js_errors` empty) | — |
| Log file (structured, aliased, redacted, rotation, retention, export) | PASS | `applog::tests` (15); `a_turn_is_logged_with_ids_timings_and_counts_but_never_with_any_text`, `a_failed_turn_logs_its_kind_but_not_its_message`; **ST** `verify_log` | — |
| One instance (D1) and data lock | PASS + NOT TESTED (manual) | `lifecycle::instance::tests` (3), `lifecycle::lock::tests` (4, two processes), `lifecycle::startup::tests::a_second_start_on_the_same_folder_is_refused_while_the_first_runs` | Start the app twice: one window, focused and restored (Sandbox checklist 3) |
| Start-up faults (13 cases) | PASS + NOT TESTED (manual) | `lifecycle::startup::tests` (13); `lifecycle.test.js` fault page (3) | The fault page in a real window (Sandbox checklist 7) |
| Shutdown (streams stopped, partial saved, index flushed) | PASS | `lifecycle::shutdown::tests` (3) | — |
| Durable writes and start-up sweep | PASS | `durability_tests` (10, incl. `killing_the_process_mid_save_never_damages_a_chat`); `chat::storage_tests::start_up_removes_left_over_temporary_files_…` | — |
| Paths in one module (D13) | PASS | `paths::tests` (3) | — |
| Accessibility tokens, focus, forced colours, reduced motion | PASS + NOT TESTED (manual) | `contrast.test.js` (4); `announce.test.js` (18) | NVDA/Narrator, a Windows contrast theme, reduced motion, 200 % scaling |

## 5. Tauri commands

Since S1–S6 there are **77** commands (51 in inventory 08, 26 new). Every command is declared,
registered and granted alike (`security_tests::commands_match_everywhere_and_the_page_gets_no_dialog_or_fs_permission`,
`permissions::tests::every_command_is_registered_declared_and_granted_once`), and every name the
page invokes is declared (`ipc.test.js`). No test calls a command *wrapper* through IPC with the
page's argument names except the ones the chat self-test drives through the real page; that part
stays **NOT TESTED** for the rest (07 G12, narrowed but not closed).

| Commands | Status | Service-level evidence |
|---|---|---|
| 1–6 `telemetry_snapshot`, `telemetry_history`, `selftest_report`, `selftest_mode`, `app_info`, `log_ui_error` | PASS (ST/PST drive them) | `observatory-core/tests` telemetry (16); `applog::tests::page_errors_…` |
| 7–21 chat commands (`chat_models` … `chat_lookup_answer`) | PASS at service level; wrappers through ST for `chat_models`, `chats_list`, `chat_get`, `chat_send`, `chat_edit`, `chat_regenerate`, `chat_request_body` | `chat::service::tests`, `s5_tests`, `s6a_tests`, `dev::` ask tests |
| 22–27 settings and model commands | PASS at service level | `settings::service::tests` (19) |
| 28 `open_external`, 40 `open_folder` | PASS (check only; launching is untested by design) | `external::tests` (6), `data::folders::tests` (5) |
| 29–32 upload commands | PASS at service level | `uploads::service::tests`, `security_tests` picture tests |
| 33–35 side chat, preview | PASS (ST) | `side_chat::service::tests`, `preview::*::tests` |
| 36–39 usage and import | PASS at service level, except `import_default_path` | `data::usage::tests`, `data::import::tests`, smart-import tests |
| 37 `import_default_path` | NOT TESTED (by design: tests never look at the real LOCAL folder) | — |
| 41–51 skills and dev commands | PASS at service level | `skills::`, `dev::` tests |
| New: `startup_status`, `diag_export` | PASS at service level | `lifecycle::startup::tests`, `applog::tests::the_diagnostics_export_is_redacted_again_and_never_overwrites` |
| New: `chat_version_switch`, `chats_damaged`, `chat_move_aside` | PASS (ST drives the switch) | `s6a_tests`, `chat::storage_tests`, `durability_tests` |
| New: `chat_estimate`, `chat_summarise`, `chat_summary_save`, `chat_summary_remove`, `diag_events` | PASS (ST drives overflow, retry, events) | `s5_tests`, `chat::context::tests`, `events::tests` |
| New: `import_cancel`, `backup_status`, `backup_create`, `restore_check`, `restore_stage`, `restore_cancel`, `trash_*` (5) | PASS at service level | `data::backup`, `data::restore`, `data::trash`, smart-import tests |
| New: `permissions_get`, `permission_set_profile`, `permission_set_ask`, `permission_rule_remove`, `permission_rules_reset` | PASS at service level (ST drives the lookup through the engine) | `permissions::tests` |

## Totals

Feature rows in sections 1–4: **88** (counted from the tables).

| Status | Rows |
|---|---|
| PASS (fully automated) | 41 |
| PASS + NOT TESTED (manual part named) | 39 |
| NOT TESTED (manual only) | 8: chart keyboard, Sources line, Monitor layout, collapse chat list (Ctrl+B), Copy message / Copy code, jump to latest, About › Version, the effect of the global shortcuts (their handlers are statically checked) |
| FAIL | 0 |
| BLOCKED | 0 |

Rows were merged where 08 split one behaviour across several lines (for example the Generation
tab), and rows were added for S1–S6 features (index, versions, overflow, estimate and
compaction, events, backup/restore/trash, permissions, start-up faults, durability, one
instance). No row in inventory 08 lost cover: every PARTIAL or NONE row in 08 is the same or
better here. Commands: 76 of 77 PASS at service level, `import_default_path` NOT TESTED by design.

## Final gate

`powershell -File scripts/check.ps1` on the merged code (`0c911d6`: this branch's S7b test
files plus S7a), run in this stage. Every step printed `ok`, and the run ended with **"All
checks passed."**

| Step | Result |
|---|---|
| toolchain, `cargo fmt --check` | ok |
| `cargo clippy -D warnings` | ok |
| `cargo test` | **574 passed, 0 failed, 5 ignored** (395 app, 93 chats, 42 ollama, 30 core in 5 files, the rest small suites) |
| `node --test` | **270 passed, 0 failed** (265 + 5 added in S7b) |
| release build | ok |
| plain self-test | ok, page reported after 2.7 s |
| chat self-test | ok, page after 12.1 s (chat 374 ms, context 2,081 ms, history 924 ms, monitor 2,030 ms, settings 51 ms, side chat and preview 5,636 ms); `chat_verification.ok = true` |
| third-party files | up to date; 247 crates, 38 distinct licence texts |
| installer data-safety test | 40 passed, 0 failed, 2 skipped (symbolic links need admin or Developer Mode) |

The same gate also passed before the merge (597 Rust / 5 ignored, 270 UI, both self-tests,
third-party, installer 40/0/2). Documentation edits made after this run do not affect it.
