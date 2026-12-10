# Review 08: regression inventory

*2026-12-09. Read-only. Every user-visible feature and every Tauri command, with the automated
tests that cover it today. This is the regression checklist for every later stage: a stage may
not lower any row's status, and each stage adds tests to move rows up.*

Baseline on this commit (`0339a23`): `cargo test --workspace --locked --offline` **321 passed,
0 failed, 3 ignored** (the live-Ollama tests); `node --test app/ui/tests/*.test.js` **134
passed**. The self-tests were not run for this report (see 07, "What I did not verify").

## How to read the tables

**Status**
- **COVERED**: the behaviour (Rust service or core) *and* what the page shows for it (a Node
  formatter test, or the chat self-test) are tested. DOM wiring itself may still be untested.
- **PARTIAL**: one layer is tested, or an important branch is not (named in Gaps).
- **NONE**: no automated test.

**E2E**: exercised by the **chat self-test** (`OBSERVATORY_SELFTEST_CHAT=1`, real UI in the
real WebView2 against the fake Ollama; checks in `diag/selftest.rs::verify*` and
`diag/selftest_preview.rs::verify`) — `ST`; or by the **plain self-test** report (Monitor fields
recorded, asserted by the operator, not by code) — `PST`.

**Test references**
- Rust: `module::test_name`. Paths: `chat::service::tests` = `app/src-tauri/src/chat/service/tests.rs`,
  `security` = `app/src-tauri/src/security_tests.rs`, `chats::tests` = `crates/observatory-chats/src/tests.rs`,
  `ollama::tests` = `crates/observatory-ollama/src/tests.rs`, `egui:` = root crate `tests/*.rs`
  (due for removal; ~53 tests that cover `observatory-core`, plan 4.6 moves them).
- Node: `file.test.js › "start of test name"` in `app/ui/tests/`.

Totals at the end.

---

## 1. Monitor

| Feature | Rust tests | Node tests | E2E | Status | Gaps |
|---|---|---|---|---|---|
| CPU / RAM cards (values, binary units, missing = dash) | `egui:telemetry_contract` (5), `egui:telemetry_units` (4), `egui:readings` (7) | `format.test.js` (all 6) | ST (waits for live fields), PST | COVERED | Core tests live in the egui crate |
| GPU / VRAM cards (usage, VRAM, temp, power, multi-GPU, starting/unavailable) | `gpu::parses_a_sample_nvidia_smi_line`, `unsupported_fields_are_none_not_zero`, `impossible_values_are_dropped`, `non_data_lines_are_rejected`, `stale_readings_are_unavailable`, `missing_tool_is_reported_in_plain_words` | `gpu.test.js` (all 5) | PST | COVERED | |
| `nvidia-smi` supervised, stopped on drop | `gpu::reads_lines_from_a_fake_tool_and_stops_cleanly`, `child::closing_the_job_kills_its_processes`, `child::supervised_children_join_the_process_job` | — | — | COVERED | Pause while hidden (plan 2.10) untested |
| Freshness / status line ("stale at 3 s") | `egui:readings::freshness_*`, `a_sample_from_the_future_counts_as_zero_age` | `format.test.js › "freshness"` | PST | COVERED | |
| Sampler lifecycle (never early, survives a panicking collector) | `egui:sampler_lifecycle` (8), `egui:live_app` (4) | — | — | COVERED | egui crate |
| History window picker (1 / 5 / 15 min) + palette actions | — (`telemetry_history` clamp 10 s–15 min untested) | `areas.test.js › "history window labels"` | ST/PST (chart points) | PARTIAL | Clamp and window switch untested |
| Charts (bucketing, gaps, ticks, scale labels, hover nearest) | `egui:history` (8) | `chart.test.js` (all 9), `polish.test.js › "the chart labels both ends"` | PST (chart_points) | COVERED | |
| Chart Fit toggle (remembered per chart) | — | `chart.test.js › "fixed scale is 0–100; fit hugs"` | — | PARTIAL | Persistence in `localStorage` untested |
| Chart keyboard (←/→/Home/End/Esc) | — | — | — | NONE | |
| Sources line under the charts | — | — | — | NONE | |
| Loaded models card (where, unload time, Unload, refresh only while visible) | `settings::service::tests::loaded_models_and_unload_one_model_only`, `ollama::tests::loaded_models_and_unload` | `features.test.js › "loaded models say where they sit"` | — | PARTIAL | Visible-only refresh untested |

## 2. Chat

| Feature | Rust tests | Node tests | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Chat list: groups Today/Yesterday/7/30 days/month, newest first | `chats::tests::list_is_newest_first`, `list_skips_damaged_files_and_strangers` | `chat.test.js › "chat list groups follow LOCAL"`, `"groupChats keeps the newest-first order"` | ST (title appears) | COVERED | Damaged chats silent (02 D5) |
| Pinned chats first, pin/unpin | `chats::tests::pinning_adds_one_key_keeps_the_time_and_unpinning_restores_the_bytes`, `chat::service::tests::pin_export_and_delete_all` | `features.test.js › "pinned chats come first"` | — | COVERED | |
| New chat (button, Ctrl+Shift+O, palette) | `chat::service::tests::list_get_create_rename_and_delete` | — | ST (implicit) | PARTIAL | Shortcut untested |
| Search chats (sidebar box, Ctrl+Shift+F, palette) | `chats::tests::search_matches_title_or_message_with_snippet`, `snippet_counts_like_javascript` | `polish.test.js › "palette: chats are found by title"` | — | PARTIAL | Stale searches not cancelled (04); UI wiring untested |
| Rename (header pencil, list, dialog) | `chat::service::tests::list_get_create_rename_and_delete`, `a_title_the_user_chose_is_kept` | — | — | PARTIAL | Dialog untested |
| Delete one chat (confirm) | `chat::service::tests::deleting_a_chat_stops_its_reply_first`, `chats::tests::delete_and_delete_all` | — | — | PARTIAL | Confirmation untested |
| Collapse chat list (Ctrl+B, remembered) | — | — | — | NONE | |
| Export Markdown / JSON, Open folder | `chat::service::tests::pin_export_and_delete_all`, `extras::export_names_are_safe_and_dated` | `features.test.js › "export dates are UTC"`, `"a chat exports as readable Markdown"`, `"an empty chat still exports"`; `polish.test.js › "Open folder next to a file"` | — | COVERED | |
| Send (stream, title, save in LOCAL's shape) | `chat::service::tests::send_creates_a_chat_titles_it_streams_and_saves_locals_shape`, `send_rejects_bad_input_before_saving_anything`, `history_follows_locals_rules`, `requests_carry_the_system_prompt_thinking_and_options`, `defaults_send_no_system_prompt_thinking_off_and_no_options`; `ollama::tests::streams_text_and_reasoning_split_anywhere_including_inside_utf8` | `chat.test.js › "a full turn"` | **ST** | COVERED | |
| Send key (Enter vs Ctrl+Enter) and key hint | — | `features.test.js › "the send key follows the setting"` | ST (click only) | PARTIAL | Keydown handler untested |
| Stop (button, Esc) | `chat::service::tests::stop_mid_stream_keeps_the_partial_reply`; `ollama::tests::cancel_mid_stream_finishes_cancelled_promptly`, `cancelled_before_start_still_finishes_once` | `chat.test.js › "a failed turn without an error event … cancel keeps the text as stopped"` | — | PARTIAL | Esc untested; stop on window close not implemented (01 F4) |
| One reply per chat at a time | `chat::service::tests::a_busy_chat_rejects_new_turns_but_other_chats_still_run`, `delete_all_waits_for_a_running_reply` | — | — | COVERED | Per process only (plan 2.2) |
| Edit last message (pencil, ↑ in empty box) | `chat::service::tests::edit_works_only_on_the_last_user_message_and_drops_its_reply`, `editing_the_first_message_retitles_the_chat`; `uploads::tests::edit_keeps_the_files_and_allows_empty_text`; `skills::tests::edit_and_regenerate_apply_slash_name_again` | — | — | PARTIAL | ↑ shortcut and inline editor untested |
| Regenerate | `chat::service::tests::regenerate_drops_the_trailing_reply_and_answers_again`, `regenerate_refuses_when_there_is_nothing_to_answer` | — | — | PARTIAL | Button untested |
| Errors, failed and interrupted replies | `chat::service::tests::a_failing_ollama_saves_the_error`, `ollama_stopping_mid_turn_is_a_failed_reply_not_a_rejection`, `an_over_long_chat_gets_locals_wording_and_keeps_partial_text`; `ollama::tests::error_line_mid_stream_fails_the_turn_with_its_message`, `a_stream_that_ends_without_done_fails`, `first_byte_timeout_fails_a_silent_server`, `stall_timeout_fires_only_after_the_stream_has_started`; `security::a_streamed_reply_has_a_total_size_limit`, `a_reply_ends_when_ollama_says_done` | `chat.test.js › "retryable errors are a pause"`, `"unknown and empty events change nothing"` | — | PARTIAL | Save failures reach only the log (02 D6); "interrupted" reason missing |
| Retries | `ollama::tests::busy_replies_are_retried_before_any_content`, `retries_stop_at_the_attempt_limit`, `other_http_errors_are_not_retried`, `nothing_listening_fails_at_once_without_retry`, `retry_delays_grow_and_are_capped` | `chat.test.js › "retryable errors are a pause"` | — | PARTIAL | Retries are silent (03 F2): no test that one is shown |
| Reasoning block, "thinking" state, header think toggle | `chat::service::tests::requests_carry_the_system_prompt_thinking_and_options`; `ollama::tests::blank_system_prompt_is_left_out_and_think_is_sent_when_supported` | `settings.test.js › "hidden reasoning still says the model is thinking"`, `"the thinking claim is only made for the model it was tested on"` | **ST** (stored reasoning) | COVERED | |
| Stats line under a reply | `ollama::tests::length_means_max_tokens_and_missing_stats_stay_none`, `chats` `extra_stats_follow_locals_keys` | `chat.test.js › "stats: stored camelCase and live snake_case"`, `"stats line"`, `"seconds and rate formatting"` | — | COVERED | |
| Markdown rendering (headings, lists, tables, code, quotes, streaming) | — | `chat.test.js › "blocks: heading, list, code, table, quote"`, `"a code fence still being streamed"`, `"streaming prefixes parse to stable earlier blocks"`, `"raw HTML stays literal text"`, `"chat code never uses HTML-string APIs"` | ST (bold + code block rendered) | PARTIAL | No adversarial-size test (07 G1) |
| Copy message / Copy code | — | — | — | NONE | |
| Links: open in browser, deceptive question, right-click menu, Copy link | `external::web_links_pass_unchanged`, `other_schemes_are_refused`, `unsafe_characters_are_refused`, `malformed_addresses_are_refused`, `length_is_capped`, `commas_are_escaped_for_explorer`; `security::held_links_that_are_not_plain_web_addresses_are_never_opened` | `chat.test.js › "links: only http(s)"`, `"links and bare URLs become link nodes"`; `security.test.js` (first 3); `settings.test.js › "links for the browser: apostrophes"` | — | PARTIAL | Menu untested; bare-link homographs (07 G5) |
| Attachments: picker, drag/drop, paste, chips, PDF progress, remove, 8 files, 20 MiB, vision note | `uploads::tests::file_names_are_cleaned_as_local_does`, `uploads_are_typed_by_their_bytes_with_locals_errors`, `pdf_text_from_the_page_is_stored_where_local_stores_it`, `text_image_and_delete_follow_local_routes`, `new_attachments_are_checked_like_locals_resolve`, `send_with_text_image_and_pdf_builds_locals_request_and_stores_public_meta`, `files_alone_title_the_chat_and_images_reach_only_models_that_see`, `an_image_alone_for_a_seeing_model_is_sent_with_locals_placeholder_text`, `unsent_uploads_older_than_a_day_are_cleaned_and_sent_ones_kept`; `uploads_tests` (all 10); `security::huge_pictures_and_reserved_names_are_refused` | `attach.test.js` (all 7) | — | PARTIAL | Drop/paste/remove wiring untested; header-less images (07 G2) |
| Imported chats whose files are missing ("no longer on this PC") | `uploads::tests::imported_messages_use_uploads_that_resolve_and_name_the_rest` | — | — | COVERED | |
| Skills in chat: `/name`, chips, `load_skill`, budget | `skills::tests` (45, incl. `slash_python_loads_that_skill…`, `slash_name_is_refused_before_anything_is_saved`, `at_most_3_skills_per_reply…`, `budget_*` (5)) | `tools.test.js › "skill chips say how a skill came"`, `"stream: skill and lookup events become chips"` | **ST** (`load_skill` round, skill cost) | COVERED | |
| Developer lookups: tools offered, run, limits, chips | `dev::tests::developer_mode_offers_tools_runs_a_lookup_and_the_reply_keeps_what_was_read`, `lookups_per_reply_are_limited_then_it_must_answer_without_tools`, `a_tool_call_after_the_limit_is_told_to_answer_and_never_run`, `chat_mode_never_offers_tools_even_with_folders_allowed`, `unknown_tools_write_run_fetch_are_refused`, `read_file_…`, `list_folder_…`, `search_text_and_find_files_…`, `hidden_files_and_hard_links_are_never_read`; `security::unknown_tool_calls_are_bounded_by_the_lookup_limit`, `tool_calls_are_capped_and_cut_to_size_before_anything_is_recorded`, `a_search_stops_early_in_a_tree_of_folders`, `short_names_*`, `held_odd_windows_paths_stay_inside_the_folder`, `held_case_folding_…` | `tools.test.js › "lookup chips"`, `"Developer mode state, folders and the lookup limit"`; `polish.test.js › "a refused lookup chip is short"` | — | COVERED | Symlink tests can skip silently (03 F8) |
| Developer bar: Add folder, Attach from folders browser, Up | `dev::tests::browse_and_attach_only_work_inside_allowed_folders`, `folders_are_added_and_removed`, `at_most_twenty_folders`, `whole_drives_the_home_folder_system_folders_links_and_relative_paths_are_refused` | `polish.test.js › "a refused file is one short line"`, `"Developer mode starter questions name the allowed folders"` | — | PARTIAL | Bar UI untested; refused folders still shown as chips (03 F7) |
| Ask card (Allow / Deny, countdown, timeout = deny) | `dev::tests::ask_before_lookup_allow_runs_it`, `ask_before_lookup_deny_sends_a_refusal_and_never_reads`, `ask_before_lookup_times_out_as_a_deny`, `ask_before_lookup_stop_ends_the_wait_and_the_reply` | `features.test.js › "the ask card names the tool and every argument, and counts down"` | — | COVERED | `chat_lookup_answer` wrapper untested |
| Find in chat (Ctrl+F, Enter/Shift+Enter, counter, Esc) | — | `features.test.js` find tests (6: ignore case, plain text not a pattern, trims, offsets, wrap, "3 of 12") | — | PARTIAL | Shortcut and highlight DOM untested |
| Side chat (open, see main chat, send, stop, clear, close, Ctrl+Shift+S) | `side_chat::tests` (all 8) | `side.test.js` (all 3) | **ST** (side reply and note) | COVERED | Shortcut untested; no request check (03 F13) |
| HTML preview (sanitise, isolated frame, device widths, reload, copy code, "left out" note) | `preview::check_tests` (6), `preview::service_tests` (4), `security::held_the_preview_check_refuses_pages_that_could_call_out` | `preview.test.js` (all 10) | **ST** (isolation probe, 15-case corpus, hostile page vs canary) | COVERED | |
| What was sent (summary, messages, rounds, trimmed, Copy request JSON) | `request_record_tests` (6), `chat::service::tests::request_bodies_are_rebuilt_exactly_as_sent`, `request_bodies_show_images_as_placeholders_never_their_data`, `dev::tests::request_bodies_with_lookups_are_rebuilt_exactly_round_by_round`, `request_body::placeholders_name_the_image_and_its_size_never_its_data` | `tools.test.js › "\"What was sent\": summary, messages, rounds"`, `"trimmed records and refusals"`; `features.test.js › "what came back is listed per request"` | **ST** (`chat_request_body`, record rounds) | COVERED | Quadratic growth (plan 2.1) has no size test yet |
| Model picker in the header (installed models, status, narrow header) | `chat::service::tests::models_lists_local_models_only`, `models_with_nothing_listening_is_unreachable_not_an_error`, `an_empty_model_name_uses_the_default_model_from_settings`; `ollama::tests::model_list_drops_cloud_models_and_sorts_by_name`, `cloud_detection_matches_local_rules` | `chat.test.js › "model picker"`; `polish.test.js › "Chat status: Ollama’s state from chat_models"`, `"a narrow chat header lists model names only"` | **ST** (selects the model) | COVERED | |
| Fit check (will it fit in VRAM) | — (data from `models_details`, `telemetry_snapshot`) | `features.test.js › "KV cache per token"`, `"the context is your setting"`, `"free memory counts what the model already holds"`, `"fits, tight and will not fit"`, `"without a shape the rough rule"` | — | COVERED | |
| Context meter | — | `settings.test.js › "context meter: last reply prompt + output"`, `"context meter: no replies, unknown limits"` | — | PARTIAL | Overflow honesty (03 F1) untested |
| Context warnings banner | — | `settings.test.js › "context warnings follow LOCAL"`, `"the context warning reads the real graphics card"` | — | COVERED | |
| Empty state and suggestion chips | — | `polish.test.js › "Developer mode starter questions name the allowed folders"` | — | PARTIAL | Third Developer-mode source (07 G10) |
| Jump to latest button | — | — | — | NONE | |
| Long chats (many messages) | `security::listing_chats_stays_linear_in_file_size`, `a_chat_file_over_the_size_limit_counts_as_damaged` | — | — | PARTIAL | 850-message break (plan 2.1) has no test |

## 3. Settings

### General
| Row | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Custom instructions (Save, Undo changes) | `settings::service::tests::theme_instructions_and_reasoning_are_saved`; `skills::tests::the_owners_own_instructions_come_last_and_are_marked_as_winning_over_skills`; `side_chat::tests::the_owners_instructions_come_before_the_intro` | — | — | PARTIAL | Editor untested |
| About › Log folder (Open, Copy path) | `data::folders` (all 5); `applog` (all 5) | `polish.test.js › "Open folder next to a file"` | **ST** (waits for `data-log-dir`) | COVERED | |
| About › Version | — | — | ST (page renders) | NONE | Version text not asserted |

### Model
| Row | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Model for new messages | `settings::service::tests::switching_the_default_model_checks_it_exists` | `chat.test.js › "model picker"` | — | COVERED | |
| About this model | `settings::service::tests::model_details_show_what_the_model_tab_needs`, `ollama_being_off_is_a_plain_error`; `ollama::tests::model_details_read_capabilities_context_and_parameters`, `model_details_refuse_cloud_models`, `parameters_text_parses_like_local` | `settings.test.js › "model facts read plainly"` | — | COVERED | |
| Loaded right now + Unload (confirm) | `settings::service::tests::loaded_models_and_unload_one_model_only` | `features.test.js › "loaded models say where they sit"` | — | COVERED | |

### Generation
| Row | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Settings for (model) | `settings::service::tests::per_model_choices_are_written_in_locals_order`; `chats::settings_tests::model_prefs_read_like_resolve_model` | `settings.test.js › "per-model choices"` | — | COVERED | |
| Think before answering | `settings::service::tests::reset_clears_options_but_keeps_the_thinking_choice` | `settings.test.js › "the thinking claim is only made for the model it was tested on"` | — | COVERED | |
| Max response tokens, Context window limit, Temperature, Top P, Top K, Min P, Repetition penalty, Presence penalty | `settings::service::tests::generation_options_are_range_checked`, `card_defaults_fill_only_unset_values`; `chat::service::tests::model_card_values_fill_only_what_the_model_leaves_unset`; `ollama::tests::options_fail_closed` | `settings.test.js › "fields cover LOCAL’s eight options"`, `"recommended values"`, `"option input"` | — | COVERED | |
| Reset to recommended (confirm) | `settings::service::tests::reset_clears_options_but_keeps_the_thinking_choice` | `settings.test.js › "recommended values"` | — | PARTIAL | Dialog untested |
| Context warnings on this tab | — | `settings.test.js › "context warnings follow LOCAL"` | — | COVERED | |

### Interface
| Row | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Theme (System / Dark / Light; cached before load) | `settings::service::tests::theme_instructions_and_reasoning_are_saved` | `settings.test.js › "theme: only dark and light are kept"` | — | COVERED | Contrast (05) |
| Text size, Density | `settings::service::tests::interface_choices_and_ask_before_lookup_are_checked_and_merged`; `chats::settings_tests::observatory_keys_are_cleaned_and_kept_out_of_locals_shape` | `features.test.js › "interface settings fill defaults and ignore odd values"`, `"options use plain names"` | — | COVERED | |
| Send key, Show the key hint | same | `features.test.js › "the send key follows the setting"` | — | COVERED | |
| Show the model’s reasoning | `settings::service::tests::theme_instructions_and_reasoning_are_saved` | `settings.test.js › "hidden reasoning still says the model is thinking"` | — | COVERED | |
| Mode (Chat / Developer) + "Folders and limits…" | `settings::service::tests::settings_values_are_checked` | `tools.test.js › "Developer mode state, folders and the lookup limit"` | — | PARTIAL | Raising authority unconfirmed (03 F4) |
| Keyboard shortcuts card | — | — | — | NONE | |
| Per-row reset to default (`resetrow.js`) | `settings::service::tests::defaults_are_locals`; `chats::settings_tests::defaults_like_local` | `features.test.js › "interface settings fill defaults"` | — | PARTIAL | Reset button untested |

### Skills
| Row | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Use skills (master switch), group and skill switches, reset switches | `skills::tests::master_group_and_skill_switches_are_saved_applied_from_the_next_message_and_audited`, `the_reset_switch_turns_everything_back_on`, `switch_input_is_checked_one_field_valid_names_only`, `with_the_master_switch_off_nothing_about_skills_is_sent`, `turned_off_skills_and_groups_are_left_out…` | `tools.test.js › "skills grouped and the switch defaults"` | — | COVERED | |
| CORE.md: Size, View, Edit, Restore the original | `skills::tests::core_can_be_edited_and_the_change_applies_from_the_next_message`, `the_skills_list_reports_the_cost_of_core_the_list_and_each_skill_separately` | — | — | PARTIAL | Restore untested in UI |
| Your skills: Add, View, Edit/rename, Delete (typed name) | `skills::tests::add_a_skill_saved_inside_the_folder…`, `edit_and_rename_keep_the_skill_inside…`, `saving_refuses_bad_names_paths_headers…`, `delete_needs_the_name_repeated…`, `names_with_dots_slashes_spaces_or_capitals_are_refused…`, link and junction tests (3) | `tools.test.js › "the skill editor checks what the core checks"` | — | COVERED | |
| Recent activity (audit) | `skills::tests::the_audit_log_records_each_load_and_refusal_but_no_chat_text`, `the_audit_log_rotates_past_512_kb_keeping_one_old_copy` | `tools.test.js › "audit lines for loads, refusals and changes"` | — | COVERED | |
| Starter skills seeded once | `skills::tests::the_starter_skills_load_core_plus_the_7_skills_with_no_problems`, `seeding_never_touches_an_existing_folder`, `no_starter_skill_tells_the_model_to_run_commands…` | — | — | COVERED | |

### Developer
| Row | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Mode | `settings::service::tests::settings_values_are_checked`; `skills::tests::developer_mode_keeps_its_four_read_only_tools_and_adds_only_load_skill` | `tools.test.js › "Developer mode state…"` | — | COVERED | |
| Folders the model can read (Add, Remove, Remove all, refused folders note) | `dev::tests::folders_are_added_and_removed`, `at_most_twenty_folders`, `whole_drives_…_refused`; `security::stored_folders_are_checked_again_when_a_turn_starts_and_when_settings_load`, `import_cannot_allow_a_network_share` | `security.test.js › "Settings › Developer names stored folders the rules refuse"` | — | COVERED | Remove all untested |
| Most lookups in one reply | `dev::tests::lookups_per_reply_are_limited…`; `chats::settings_tests::invalid_values_fall_back_like_local` | `tools.test.js › "Developer mode state, folders and the lookup limit"` | — | COVERED | |
| Approving lookups › Ask before each lookup | `settings::service::tests::interface_choices_and_ask_before_lookup_are_checked_and_merged`; `dev::tests::ask_before_lookup_*` (4) | `features.test.js › "the ask card…"` | — | COVERED | Unconfirmed switch-off (03 F4) |

### Usage
| Row | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Disk space: five folders with Open / Copy path, Measure again, one-minute cache | `data::usage_tests::folders_are_measured_with_their_paths_and_cached_for_a_minute`, `open_roots_are_the_app_folders_and_the_measured_models_folder`; `data::folders` (5) | `data.test.js › "folders say how big they are"`, `"the measured line says whether the numbers came from the one-minute cache"`; `polish.test.js` size formatter tests (3) | — | COVERED | |
| Models folder (path, Save, Use the default) | `data::usage_tests::a_chosen_models_folder_is_measured_instead_and_bad_paths_are_refused` | — | — | PARTIAL | Stored only in `localStorage`; UNC accepted (07 G4, G7) |
| Tokens and time per model | `data::usage_tests::per_model_totals_come_from_the_saved_statistics` | `data.test.js › "model rows show totals"`, `"long durations read as seconds, minutes or hours"` | — | COVERED | |
| Side chat counts | `side_chat::tests::finished_side_replies_are_counted_in_memory_and_logged_without_text` | — | — | PARTIAL | Card untested |

### Data
| Row | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| LOCAL’s data folder (path, Use the default) | `data::import_tests::only_a_real_local_folder_is_accepted` | — | — | PARTIAL | Default path command untested by design; path only in `localStorage` |
| When both apps changed a setting | `data::import_tests::use_locals_takes_locals_value_for_conflicts` | `data.test.js › "settings rows name each key…; conflicts are marked"` | — | COVERED | |
| Check first (dry run) and report | `data::import_tests::a_dry_run_reports_counts_and_conflicts_and_writes_nothing`; `chats::tests::import_dry_run_reports_without_writing`; `security::import_report_names_every_folder_and_shows_the_start_of_the_prompt` | `data.test.js › "the report headline"`, `"every file is listed"`, `"settings rows"` | — | COVERED | No progress/cancel (02 D9) |
| Import | `data::import_tests::import_copies_merges_is_idempotent_and_never_touches_the_source`, `damaged_or_missing_parts_are_reported_and_the_rest_still_imports`; `chats::tests::import_copies_skips_existing_and_damaged_and_leaves_source_alone`; `uploads_tests::import_copies_sent_uploads_byte_for_byte…`; `security::import_never_follows_links`, `import_cannot_allow_a_whole_drive_or_turn_developer_mode_on` | `data.test.js` (above) | — | COVERED | Same-id-differs (02 D8) |
| Delete all chats (type DELETE ALL) | `chat::service::tests::pin_export_and_delete_all`, `delete_all_waits_for_a_running_reply` | — | — | PARTIAL | Typed-confirmation dialog untested |

### Settings page in general
| Feature | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Tabs, last tab remembered | — | — | ST (page renders) | PARTIAL | |
| Settings load failure shown on the page | — | — | — | NONE | 07 G6 |
| Damaged / wrong-shape settings file | `chats::settings_tests::a_damaged_file_reads_as_defaults_and_is_set_aside`, `unknown_keys_survive_a_save`, `concurrent_updates_all_land` | — | — | PARTIAL | Wrong-shape and BOM (07 G3); newer versions (02 D3) |

## 4. Palette, shortcuts, Roadmap, shell

| Feature | Rust | Node | E2E | Status | Gaps |
|---|---|---|---|---|---|
| Palette (Ctrl+K): matching, ranking, pages → actions → planned areas, chats by title, icons, key labels | — | `areas.test.js › "palette matching…"` (3), `"palette lists pages, page actions, then planned areas"`; `polish.test.js › "palette: chats are found by title"`, `"palette: every result has an icon"` | — | COVERED | Running each action untested (≈ 35 actions: `chat:*` 8, `settings:*` 13, `theme:*` 3, `app:log-folder`, `help:shortcuts`, Monitor windows) |
| Ctrl+K | — | — | — | NONE | |
| Ctrl+Shift+O (new chat) | — | — | — | NONE | |
| Ctrl+Shift+F (search all chats) | — | — | — | NONE | |
| Ctrl+F (find), Enter / Shift+Enter in find | — | `features.test.js › "next and previous wrap round"` | — | PARTIAL | |
| Ctrl+B (chat list) | — | — | — | NONE | |
| Ctrl+Shift+S (side chat) | — | — | — | NONE | |
| ↑ (edit last message) | — | — | — | NONE | |
| Esc (stop reply; close dialog, palette, find; link menu) | — | — | — | NONE | |
| Enter / Ctrl+Enter send | — | `features.test.js › "the send key follows the setting"` | — | PARTIAL | |
| Keyboard shortcuts dialog | — | — | — | NONE | |
| Roadmap page (working now / planned, phase order) | `egui:catalogue` (3, egui only) | `areas.test.js › "planned areas never appear as navigation"`, `"planned areas are listed in phase order"` | — | COVERED | |
| Navigation and routes (unknown → Monitor) | — | `areas.test.js › "routes: known pages open"` | ST (opens Chat, Settings) | COVERED | |
| Error banner, toasts, JS error capture (`diag.js` → `log_ui_error`) | `applog::page_errors_are_limited_per_minute_and_length_capped`, `a_message_cannot_fake_a_second_line_and_long_ones_are_cut`, `an_unwritable_log_never_fails_the_caller` | — | **ST** (`js_errors` must be empty) | PARTIAL | Banner untested |
| Log file (startup line, turns, no message text, rotation) | `applog` (5); `chat::service::tests::a_turn_is_logged_with_ids_timings_and_counts_but_never_with_any_text`, `a_failed_turn_logs_its_kind_but_not_its_message` | — | **ST** (startup line, turn line, no text, side chat) | COVERED | Paths in log (03 F10) |

## 5. The 51 Tauri commands

No test calls the `#[tauri::command]` wrappers through IPC; all Rust tests call the services.
Argument names and serde shapes are therefore covered only for the commands the chat
self-test drives (07 G12).

| # | Command | Rust tests (service level) | E2E | Status |
|---|---|---|---|---|
| 1 | `telemetry_snapshot` | `egui:telemetry_contract`, `egui:telemetry_units` | ST, PST | PARTIAL |
| 2 | `telemetry_history` | `egui:history` (window clamp untested) | ST, PST | PARTIAL |
| 3 | `selftest_report` | — (is the self-test) | ST, PST | PARTIAL |
| 4 | `selftest_mode` | — | ST | PARTIAL |
| 5 | `app_info` | — | ST | PARTIAL |
| 6 | `log_ui_error` | `applog::page_errors_are_limited_per_minute_and_length_capped` | — | PARTIAL |
| 7 | `chat_models` | `chat::service::tests::models_lists_local_models_only`, `models_with_nothing_listening_is_unreachable_not_an_error` | ST | COVERED |
| 8 | `chats_list` | `chat::service::tests::list_get_create_rename_and_delete`; `chats::tests::list_*` | ST | COVERED |
| 9 | `chat_get` | `chat::service::tests::list_get_create_rename_and_delete` | ST (saved reply rendered) | COVERED |
| 10 | `chat_create` | same | — | PARTIAL |
| 11 | `chat_rename` | same, `a_title_the_user_chose_is_kept` | — | PARTIAL |
| 12 | `chat_delete` | `deleting_a_chat_stops_its_reply_first` | — | PARTIAL |
| 13 | `chat_send` | `send_*`, `history_*`, `requests_*`, uploads and skills send tests | ST | COVERED |
| 14 | `chat_edit` | `edit_works_only_on_the_last_user_message_and_drops_its_reply`, `editing_the_first_message_retitles_the_chat` | — | PARTIAL |
| 15 | `chat_regenerate` | `regenerate_*` (2) | — | PARTIAL |
| 16 | `chat_stop` | `stop_mid_stream_keeps_the_partial_reply` | — | PARTIAL |
| 17 | `chat_pin` | `pin_export_and_delete_all` | — | PARTIAL |
| 18 | `chat_export` | `pin_export_and_delete_all`, `export_names_are_safe_and_dated` | — | PARTIAL |
| 19 | `chats_delete_all` | `pin_export_and_delete_all`, `delete_all_waits_for_a_running_reply` | — | PARTIAL |
| 20 | `chat_request_body` | `request_bodies_are_rebuilt_exactly_as_sent`, `request_bodies_show_images_as_placeholders_never_their_data` | ST | COVERED |
| 21 | `chat_lookup_answer` | `dev::tests::ask_before_lookup_*` (4) | — | PARTIAL |
| 22 | `settings_get` | `settings::service::tests::defaults_are_locals`; `security::stored_folders_are_checked_again…` | ST | COVERED |
| 23 | `settings_save` | `settings_values_are_checked`, `interface_choices_and_ask_before_lookup_are_checked_and_merged`, `theme_instructions_and_reasoning_are_saved`, `switching_the_default_model_checks_it_exists` | — | PARTIAL |
| 24 | `settings_save_model` | `generation_options_are_range_checked`, `reset_clears_options_but_keeps_the_thinking_choice`, `per_model_choices_are_written_in_locals_order` | — | PARTIAL |
| 25 | `models_details` | `model_details_show_what_the_model_tab_needs`, `ollama_being_off_is_a_plain_error`, `card_defaults_fill_only_unset_values` | — | PARTIAL |
| 26 | `models_loaded` | `loaded_models_and_unload_one_model_only` | — | PARTIAL |
| 27 | `models_unload` | same | — | PARTIAL |
| 28 | `open_external` | `external` (6), `security::held_links_that_are_not_plain_web_addresses_are_never_opened` (check only; launching untested by design) | — | PARTIAL |
| 29 | `upload_add` | `uploads::tests::uploads_are_typed_by_their_bytes_with_locals_errors`, `file_names_are_cleaned_as_local_does`, `pdf_text_from_the_page_is_stored_where_local_stores_it`; `security::huge_pictures_and_reserved_names_are_refused` | — | PARTIAL |
| 30 | `upload_text` | `text_image_and_delete_follow_local_routes` | — | PARTIAL |
| 31 | `upload_image` | same | — | PARTIAL |
| 32 | `upload_delete` | same | — | PARTIAL |
| 33 | `side_chat_send` | `side_chat::tests` (7 of 8) | ST | COVERED |
| 34 | `side_chat_stop` | `stop_keeps_the_partial_reply_one_at_a_time_and_counted_only_when_finished` | — | PARTIAL |
| 35 | `preview_create` | `preview::service_tests` (4), `preview::check_tests` (6) | ST | COVERED |
| 36 | `usage_get` | `data::usage_tests` (4) | — | PARTIAL |
| 37 | `import_default_path` | — (tests deliberately never look at LOCAL's real folder, `import_tests.rs:363`) | — | NONE |
| 38 | `import_preview` | `a_dry_run_reports_counts_and_conflicts_and_writes_nothing` | — | PARTIAL |
| 39 | `import_run` | `import_copies_merges_is_idempotent…`, `use_locals_takes_locals_value_for_conflicts`, `damaged_or_missing_parts_…`, `only_a_real_local_folder_is_accepted`; security import tests (4) | — | PARTIAL |
| 40 | `open_folder` | `data::folders` (5; launching untested by design) | — | PARTIAL |
| 41 | `skills_list` | `the_skills_list_reports_the_cost_of_core_the_list_and_each_skill_separately` | — | PARTIAL |
| 42 | `skills_audit` | `the_audit_log_records_each_load_and_refusal_but_no_chat_text` | — | PARTIAL |
| 43 | `skills_switch` | `master_group_and_skill_switches_are_saved…`, `the_reset_switch_turns_everything_back_on`, `switch_input_is_checked_one_field_valid_names_only` | — | PARTIAL |
| 44 | `skills_save` | `add_a_skill_saved_inside_the_folder…`, `edit_and_rename_keep_the_skill_inside…`, `saving_refuses_bad_names…` | — | PARTIAL |
| 45 | `skills_delete` | `delete_needs_the_name_repeated…` | — | PARTIAL |
| 46 | `skills_core` | `core_can_be_edited_and_the_change_applies_from_the_next_message` | — | PARTIAL |
| 47 | `dev_folder_add` | `folders_are_added_and_removed`, `at_most_twenty_folders`, `whole_drives_…_refused` | — | PARTIAL |
| 48 | `dev_folder_remove` | `folders_are_added_and_removed` | — | PARTIAL |
| 49 | `dev_browse` | `browse_and_attach_only_work_inside_allowed_folders` | — | PARTIAL |
| 50 | `dev_attach` | same | — | PARTIAL |
| 51 | `dev_pdf_bytes` | inside `dev::tests` (a non-PDF is refused, `dev/tests.rs:651`) | — | PARTIAL |

Commands: **COVERED 8, PARTIAL 42, NONE 1.** The command lists in `main.rs:86-140`,
`build.rs` and `capabilities/default.json` agree today (03); no test enforces it (plan 4.6).

## 6. Totals and what to add first

| Group | Rows | COVERED | PARTIAL | NONE |
|---|---|---|---|---|
| Monitor | 11 | 6 | 3 | 2 |
| Chat | 38 | 17 | 18 | 3 |
| Settings (all tabs and the general table) | 39 | 25 | 11 | 3 |
| Palette, shortcuts, Roadmap, shell | 15 | 4 | 3 | 8 |
| **Features total** | **103** | **52** | **35** | **16** |
| Commands | 51 | 8 | 42 | 1 |

Counts are of the rows above; recount when rows change.

Highest-value additions (each closes several PARTIAL/NONE rows):

1. **IPC contract test** over all 51 commands with the JS argument names (07 R-G12): moves the
   command table from PARTIAL to COVERED for wrapper drift.
2. **Keyboard map test** (Node + a tiny DOM shim, or a headless-Edge preview run already used by
   reports 04/05): one table-driven test over the shortcut list in `settings/interfacefmt.js` (the 9 NONE/PARTIAL shortcut rows) plus chart keys.
3. **Adversarial Markdown and image fixtures** (07 R-G1, R-G2).
4. **Start-up fault matrix test** (07 R-G6).
5. Move the `egui:` core tests into `observatory-core` before the egui crate is deleted
   (plan 4.6), or this inventory loses 53 tests.

## Manual checklist (until automated)

Copy, Copy code, Copy link, Copy path; drag-and-drop and paste of a file; the delete,
delete-all and reset confirmations; the Version row; the jump-to-latest button; the shortcuts
dialog; chart keyboard navigation; Sources line; Settings load-failure message. Each needs the
owner's real-window check in Stage 6 until a test exists.
