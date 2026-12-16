use super::*;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}
fn ctrl(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::CONTROL)
}
fn editor(input: &str) -> Editor {
    Editor {
        input: input.into(),
        cursor: input.len(),
        ..Editor::default()
    }
}
fn completion(editor: &Editor) -> Completion {
    editor.completion(&Completer::new(), &[])
}

#[test]
fn enter_accepts_partial_then_executes_an_exact_complete_command_once() {
    let mut editor = editor("bal");
    assert_eq!(
        editor.key(key(KeyCode::Enter), &completion(&editor)),
        Action::Continue
    );
    assert_eq!(editor.input, "balance ");
    assert_eq!(
        editor.key(key(KeyCode::Enter), &completion(&editor)),
        Action::Submit
    );
    let mut editor = self::editor("balance");
    assert_eq!(
        editor.key(key(KeyCode::Enter), &completion(&editor)),
        Action::Submit
    );
    let mut editor = self::editor("game");
    assert_eq!(
        editor.key(key(KeyCode::Enter), &completion(&editor)),
        Action::Continue
    );
    assert_eq!(editor.input, "game ");
    assert!(!completion(&editor).suggestions.is_empty());
}

#[test]
fn enter_submits_an_exact_sort_completion_instead_of_reaccepting_forever() {
    let mut editor = editor("plans --sort price:asc,validity:desc");
    assert_eq!(
        editor.key(key(KeyCode::Enter), &completion(&editor)),
        Action::Submit
    );
    assert!(parse_line(&editor.input).is_ok());
}

#[test]
fn clear_empties_the_screen_without_executing() {
    let root = Completer::new().complete("", 0, true, &[]);
    assert!(root.suggestions.iter().any(|item| item.value == "clear"));
    assert!(!root.suggestions.iter().any(|item| item.value == "cls"));
    for input in ["clear", "cls", "ncell cls"] {
        let mut editor = self::editor(input);
        assert_eq!(
            editor.key(key(KeyCode::Enter), &completion(&editor)),
            Action::Clear,
            "{input}"
        );
    }
    assert!(parse_line("clear").is_err());
    assert!(parse_line("cls").is_err());
}

#[test]
fn sort_acceptance_keeps_cursor_in_value_for_comma_continuation() {
    let mut editor = editor("plans --sort pri");
    editor.key(key(KeyCode::Tab), &completion(&editor));
    assert_eq!(editor.input, "plans --sort price:asc");
    editor.insert(",v");
    assert_eq!(
        completion(&editor).suggestions[0].value,
        "price:asc,validity:asc"
    );
}

#[test]
fn escape_only_dismisses_suggestions_and_keeps_input_and_required_hint() {
    let mut editor = editor("sms send-free ");
    editor.explicit = true;
    assert!(!completion(&editor).suggestions.is_empty());
    assert_eq!(
        editor.key(key(KeyCode::Esc), &completion(&editor)),
        Action::Continue
    );
    assert_eq!(editor.input, "sms send-free ");
    assert!(completion(&editor).suggestions.is_empty());
    assert!(completion(&editor).hint.unwrap().contains("<number>"));
}

#[test]
fn ctrl_space_null_and_arrow_keys_open_select_and_accept_suggestions() {
    let mut editor = Editor::default();
    editor.key(ctrl(KeyCode::Char(' ')), &completion(&editor));
    assert!(!completion(&editor).suggestions.is_empty());
    editor.key(key(KeyCode::Down), &completion(&editor));
    assert_eq!(editor.selected, 1);
    let value = completion(&editor).suggestions[1].value.clone();
    editor.key(key(KeyCode::Tab), &completion(&editor));
    assert!(editor.input.starts_with(&value));
    let mut editor = Editor::default();
    editor.key(key(KeyCode::Null), &completion(&editor));
    assert!(editor.explicit);
    for shortcut in [
        KeyEvent::new(
            KeyCode::Char('2'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ),
        KeyEvent::new(KeyCode::Char('\0'), KeyModifiers::CONTROL),
    ] {
        let mut editor = Editor::default();
        editor.key(shortcut, &completion(&editor));
        assert!(editor.explicit);
        assert!(!completion(&editor).suggestions.is_empty());
    }
}

#[test]
fn ctrl_a_replaces_or_deletes_the_whole_command_and_cursor_keys_preserve_it() {
    let mut editor = editor("game spin --count all");
    editor.key(ctrl(KeyCode::Char('a')), &completion(&editor));
    editor.key(key(KeyCode::Char('b')), &completion(&editor));
    assert_eq!(editor.input, "b");
    editor.key(ctrl(KeyCode::Char('a')), &completion(&editor));
    editor.key(key(KeyCode::Left), &completion(&editor));
    assert_eq!(editor.input, "b");
    assert_eq!(editor.cursor, 0);
    editor.key(ctrl(KeyCode::Char('a')), &completion(&editor));
    editor.key(key(KeyCode::Backspace), &completion(&editor));
    assert!(editor.input.is_empty());
}

#[test]
fn ctrl_backspace_and_unicode_editing_preserve_utf8_boundaries() {
    let mut editor = editor("sms send-free 9812345678 \"नमस्ते 👋\"");
    for _ in 0..4 {
        editor.key(key(KeyCode::Left), &completion(&editor));
    }
    editor.key(key(KeyCode::Backspace), &completion(&editor));
    editor.key(key(KeyCode::Delete), &completion(&editor));
    assert!(editor.input.is_char_boundary(editor.cursor));
    let mut editor = self::editor("game spin --count all");
    editor.key(ctrl(KeyCode::Backspace), &completion(&editor));
    assert_eq!(editor.input, "game spin --count ");
    editor.key(ctrl(KeyCode::Char('w')), &completion(&editor));
    assert_eq!(editor.input, "game spin ");
}

#[test]
fn history_keeps_draft_and_ignores_key_release_events() {
    let mut editor = editor("balance");
    editor.submitted();
    editor.insert("sms ");
    editor.dismissed = true;
    editor.key(key(KeyCode::Up), &completion(&editor));
    assert_eq!(editor.input, "balance");
    editor.key(key(KeyCode::Down), &completion(&editor));
    assert_eq!(editor.input, "sms ");
    editor.key(
        KeyEvent::new_with_kind(
            KeyCode::Char('x'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ),
        &completion(&editor),
    );
    assert_eq!(editor.input, "sms ");
}

#[test]
fn parsing_uses_real_clap_and_shell_free_script_tokenizer() {
    assert!(parse_line("sms send-free 9812345678 \"नमस्ते 👋\"").is_ok());
    assert!(parse_line("ncell game spin --count all").is_ok());
    for command in [
        "status; logout",
        "status | more",
        "status $(whoami)",
        "interactive",
        "ncell",
        "game claim-task 1 all",
    ] {
        assert!(
            matches!(parse_line(command), Err(ParseError::Message(_))),
            "{command}"
        );
    }
    assert!(matches!(
        parse_line("status --help"),
        Err(ParseError::Display(_))
    ));
    assert!(matches!(
        parse_line("--version"),
        Err(ParseError::Display(_))
    ));
}

#[test]
fn unicode_viewport_and_dropdown_fit_terminal_cells_and_align_descriptions() {
    let editor = editor("sms send-free 9812345678 \"नमस्ते 👋\"");
    let (offset, displayed) = viewport(&editor.input, editor.cursor, 12);
    assert!(editor.input.is_char_boundary(offset));
    assert!(width(&displayed) <= 12);
    let result = Completer::new().complete("", 0, true, &[]);
    for columns in [12, 20, 40, 80] {
        let rows = dropdown(&result, 4, "", 0, columns, 8);
        assert!(rows.len() <= 8);
        for row in rows {
            assert!(
                width(&strip_ansi(&row)) <= columns,
                "{columns}: {}",
                strip_ansi(&row)
            );
        }
    }
    let result = Completer::new().complete("game sp", 7, false, &[]);
    let rows = dropdown(&result, 0, "game sp", 0, 79, 24);
    assert!(strip_ansi(&rows[0]).starts_with(&" ".repeat(9)));
}

fn strip_ansi(input: &str) -> String {
    let mut output = String::new();
    let mut escape = false;
    for ch in input.chars() {
        if ch == '\x1b' {
            escape = true;
        } else if escape {
            if ch == 'm' {
                escape = false;
            }
        } else {
            output.push(ch);
        }
    }
    output
}

#[test]
fn production_banner_has_single_line_shortcuts_and_no_preview_status() {
    let banner = strip_ansi(&welcome(80));
    assert!(!banner.contains("interactive · live commands"));
    assert!(
        banner
            .lines()
            .any(|line| line.contains("Ctrl+Space suggest   ·   Tab / Enter accept"))
    );
    assert!(!banner.contains("preview"));
    assert!(!banner.contains("Esc"));
    assert!(!banner.contains("Ln "));
    for columns in [12, 20, 40, 80] {
        for line in strip_ansi(&welcome(columns)).lines() {
            assert!(width(line) <= columns, "{columns}: {line}");
        }
    }
}

#[test]
fn cache_invalidation_discards_values_failures_and_inflight_receiver() {
    let (sender, receiver) = mpsc::channel();
    let mut cache = CategoryCache {
        pending: Some(receiver),
        ..CategoryCache::default()
    };
    sender
        .send(CacheEvent::Finished(Ok(Loaded { values: vec![] })))
        .unwrap();
    cache.poll();
    assert!(cache.loaded.is_some());
    cache.invalidate();
    assert!(cache.loaded.is_none());
    assert!(cache.values.is_empty());
    assert!(cache.error.is_none());
}

#[test]
fn acceptance_only_reopens_subcommands_not_arguments_or_option_values() {
    for input in ["sms send-fr", "game spin --co", "log"] {
        let mut editor = self::editor(input);
        editor.key(key(KeyCode::Tab), &completion(&editor));
        let result = completion(&editor);
        assert!(result.suggestions.is_empty(), "{}", editor.input);
        assert!(result.hint.is_some(), "{}", editor.input);
        assert!(!editor.explicit);
    }
}

#[test]
fn category_loading_and_results_keep_the_same_panel_geometry() {
    let input = "plans --category ";
    let completer = Completer::new();
    let mut loading = completer.complete(input, input.len(), true, &[]);
    loading.category_status = Some("Loading categories…".into());
    let tags = super::completion::categories(&serde_json::json!({"tags":[
        {"id":50,"name":"SMS","categories":[]},
        {"id":66,"name":"Data and voice packs with a longer description","categories":[]}
    ]}))
    .unwrap();
    let loaded = completer.complete(input, input.len(), true, &tags);
    for (columns, available) in [(80, 12), (40, 8), (24, 5)] {
        let before = dropdown(&loading, 0, input, 0, columns, available);
        let after = dropdown(&loaded, 1, input, 0, columns, available);
        assert_eq!(before.len(), after.len());
        assert_eq!(before.first(), after.first());
        assert_eq!(
            width(&strip_ansi(before.last().unwrap())),
            width(&strip_ansi(after.last().unwrap()))
        );
        assert_eq!(
            before
                .iter()
                .map(|row| width(&strip_ansi(row)))
                .collect::<Vec<_>>(),
            after
                .iter()
                .map(|row| width(&strip_ansi(row)))
                .collect::<Vec<_>>()
        );
        assert!(before.iter().all(|row| width(&strip_ansi(row)) <= columns));
    }
    assert!(
        dropdown(&loading, 0, input, 0, 80, 12)
            .iter()
            .any(|row| row.contains("Loading categories…"))
    );
}

#[test]
fn category_footer_reports_total_and_scrolled_range() {
    let input = "plans --category ";
    let tags = super::completion::categories(&serde_json::json!({"tags": (1..=20).map(|id|serde_json::json!({"id":id,"name":"Category"})).collect::<Vec<_>>()})).unwrap();
    let result = Completer::new().complete(input, input.len(), true, &tags);
    assert!(
        strip_ansi(dropdown(&result, 0, input, 0, 80, 12).last().unwrap()).contains("1–10 of 20")
    );
    let last = dropdown(&result, 19, input, 0, 80, 12);
    assert!(strip_ansi(last.last().unwrap()).contains("11–20 of 20"));
    assert!(last.iter().any(|row| row.contains("20")));
}

#[test]
fn pack_cache_expires_after_five_minutes_and_acceptance_routes_sms_catalog() {
    let cache = CategoryCache {
        loaded: Some(Instant::now() - Duration::from_secs(301)),
        ..CategoryCache::default()
    };
    assert!(!cache.fresh(true));
    assert!(cache.fresh(false));
    let input = "plans subscribe 984";
    let tags = serde_json::json!({"tags":[{"id":50,"categories":[{"name":"GSM_SMS"}]}]});
    let packs = super::completion::merge_fetched_packs(
        super::completion::supported_category_ids(&tags)
            .unwrap()
            .into_iter()
            .map(|category| {
                Ok::<_, String>((
                    category,
                    serde_json::json!({"availablePackages":[{"id":"984","ncellName":"SMS pack"}]}),
                ))
            })
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap(),
    )
    .unwrap();
    let mut editor = self::editor(input);
    let mut choices = completion(&editor);
    choices.suggestions = super::completion::pack_suggestions(&packs, "984", None);
    assert_eq!(editor.key(key(KeyCode::Enter), &choices), Action::Continue);
    assert_eq!(editor.input, "plans subscribe 984 --category 50 ");
    let parsed =
        parse_line(&editor.input).unwrap_or_else(|_| panic!("Invalid accepted subscription"));
    assert!(matches!(
        parsed.0.command,
        Some(Command::Plans {
            action: Some(super::super::PlanCommand::Subscribe {
                category: Some(50),
                ..
            }),
            ..
        })
    ));
}

#[test]
fn scroll_rate_grants_every_notched_tick_but_caps_smooth_scroll_floods() {
    let start = Instant::now();
    // A notched wheel: one tick well inside every window is always granted.
    let mut rate = ScrollRate::default();
    for tick in 0..20usize {
        assert_eq!(
            rate.grant(3, start + Duration::from_millis((tick * 250) as u64)),
            3,
            "tick {tick}"
        );
    }
    // A trackpad/smooth-scroll flood within one window is capped.
    let mut rate = ScrollRate::default();
    let granted: isize = (0..40)
        .map(|event| rate.grant(3, start + Duration::from_millis(event as u64)))
        .sum();
    assert_eq!(granted, ScrollRate::BUDGET);
    // Budget refills on the next window.
    assert_eq!(
        rate.grant(3, start + ScrollRate::WINDOW + Duration::from_millis(1)),
        3
    );
    // Both directions and zero are handled.
    let mut rate = ScrollRate::default();
    assert_eq!(rate.grant(-30, start), -ScrollRate::BUDGET);
    assert_eq!(rate.grant(0, start), 0);
}

#[test]
fn smooth_scroll_glides_row_by_row_eases_page_jumps_and_reverses_immediately() {
    let start = Instant::now();
    let mut smooth = SmoothScroll::default();

    // A single notched wheel tick (+3) glides 1 line per frame over 3 steps.
    smooth.queue_wheel(3, start);
    assert_eq!(smooth.advance(start), 1);
    assert_eq!(smooth.advance(start + Duration::from_millis(4)), 0);
    assert_eq!(smooth.advance(start + SmoothScroll::FRAME), 1);
    assert_eq!(smooth.advance(start + SmoothScroll::FRAME * 2), 1);
    assert!(!smooth.is_active());

    // Reversing direction clears stale momentum instead of eating old steps first.
    smooth.queue_wheel(3, start + SmoothScroll::FRAME * 3);
    smooth.queue_wheel(-3, start + SmoothScroll::FRAME * 3);
    assert_eq!(smooth.advance(start + SmoothScroll::FRAME * 3), -1);

    // Page jumps accelerate initially and decelerate smoothly to 1-line landings.
    let mut page = SmoothScroll::default();
    page.queue_page(24);
    let mut steps = Vec::new();
    for frame in 0..40u32 {
        let s = page.advance(start + SmoothScroll::FRAME * frame);
        if s != 0 {
            steps.push(s);
        }
    }
    assert_eq!(steps.iter().sum::<isize>(), 24);
    assert!(steps[0] > 1);
    assert_eq!(steps.last().copied(), Some(1));
    assert!(!page.is_active());

    // Rapid wheel burst builds inertial fling velocity that coasts and decays smoothly to rest.
    let mut fling = SmoothScroll::default();
    let mut now = start;
    for _ in 0..5 {
        fling.queue_wheel(3, now);
        now += Duration::from_millis(20);
    }
    let mut coasted = 0isize;
    for _ in 0..80 {
        coasted += fling.advance(now);
        now += SmoothScroll::FRAME;
    }
    assert!(
        coasted > ScrollRate::BUDGET,
        "expected fling to coast beyond raw wheel budget: {coasted}"
    );
    assert!(!fling.is_active());

    // Scrolling opposite cancels active fling momentum immediately.
    let mut rev = SmoothScroll::default();
    let mut t = start;
    for _ in 0..5 {
        rev.queue_wheel(3, t);
        t += Duration::from_millis(20);
    }
    assert!(rev.velocity > 0.0);
    rev.queue_wheel(-3, t);
    assert!(rev.velocity == 0.0);
    assert_eq!(rev.advance(t), -1);
}

#[test]
fn transcript_wrap_cache_slices_and_re_wraps_when_width_changes() {
    let mut transcript = Transcript::default();
    transcript.push_str("short line\nthis is a much longer line that wraps at 20 columns\n");
    let full_40 = transcript.wrapped_lines(40, false);
    assert_eq!(transcript.wrapped_len(40, false), full_40.len());
    assert_eq!(
        transcript.copy_range(40, false, 1, full_40.len()),
        full_40[1..]
    );

    // Changing terminal width refreshes the cached wrapped lines cleanly.
    let full_20 = transcript.wrapped_lines(20, false);
    assert!(full_20.len() > full_40.len());
    assert_eq!(transcript.wrapped_len(20, false), full_20.len());
}

#[test]
fn new_command_and_option_descriptions_fit_without_clipping_at_80_columns() {
    let completer = Completer::new();
    for input in [
        "",
        "account ",
        "plans ",
        "plans subscribe 1256 ",
        "sms ",
        "game ",
        "game spin ",
        "script ",
        "sim ",
        "sim unsubscribe 101 ",
        "sim payg enable ",
        "sim block ",
        "usage ",
        "usage details ",
        "history ",
        "history packs ",
        "saapati ",
        "saapati apply 40 ",
        "transfer ",
        "transfer send 9800000001 50 ",
        "transfer request 9800000001 50 ",
        "transfer respond REQ1 accept ",
        "gift ",
        "gift list ",
        "gift send 9800000001 38 ",
        "gift activate CODE1 ",
        "gift history ",
        "recharge ",
        "recharge card 123456 ",
        "recharge online 100 ",
        "rewardz ",
        "rewardz offers ",
        "rewardz redeem 77 ",
        "rewardz history ",
        "rewardz expiring ",
    ] {
        let result = completer.complete(input, input.len(), true, &[]);
        let rendered = dropdown(&result, 0, input, 0, 80, 24)
            .into_iter()
            .map(|line| strip_ansi(&line))
            .collect::<Vec<_>>()
            .join("\n");
        for item in result.suggestions.iter().take(20) {
            if !item.description.is_empty() {
                assert!(
                    rendered.contains(&item.description),
                    "truncated on `{input}` for `{}`: `{}`\n{rendered}",
                    item.value,
                    item.description
                );
            }
        }
    }
}

#[test]
fn transcript_wraps_long_output_and_preserves_ansi_without_clipping() {
    let notice = "Spend Rs. 50 or more on eligible Ncell services within the last 30 days to become eligible for the Loyalty Program and start earning points to redeem rewards.";
    let wrapped = wrap_ansi(notice, 75);
    assert!(wrapped.len() >= 2);
    assert!(wrapped.iter().all(|(_, used)| *used <= 75));
    let rejoined: String = wrapped
        .iter()
        .map(|(line, _)| strip_ansi(line))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(rejoined, notice);

    // Colored continuation lines preserve active ANSI SGR codes across wrapped rows.
    let colored = "\x1b[38;5;79mFirst part of a very long colored status line that definitely wraps cleanly onto a second visual row\x1b[0m";
    let colored_rows = wrap_ansi(colored, 45);
    assert!(colored_rows.len() >= 2);
    assert!(colored_rows[1].0.starts_with("\x1b[38;5;79m"));
    assert!(colored_rows.iter().all(|(_, used)| *used <= 45));

    // Continuous separators or URLs wrap by display width without dropping characters.
    let url = "https://example.com/very/long/path/that/must/never/be/truncated/at/terminal/edge";
    let url_rows = wrap_ansi(url, 32);
    assert_eq!(
        url_rows
            .iter()
            .map(|(l, _)| strip_ansi(l))
            .collect::<String>(),
        url
    );

    // Transcript::scroll_by respects wrapped line count on narrow viewports.
    let mut transcript = Transcript::default();
    transcript.push_str(&format!("{notice}\n"));
    let wrapped_narrow = transcript.wrapped_lines(40, false);
    assert!(wrapped_narrow.len() >= 4);
    transcript.scroll_by(10, 40, 2);
    assert_eq!(transcript.scroll, wrapped_narrow.len() - 2);

    // Streaming new output keeps an already scrolled-up viewport pinned instead of snapping back.
    transcript.scroll = 2;
    push_running_chunk(&mut transcript, "line a\nline b\n", 40, 2, 0, 0);
    assert_eq!(transcript.scroll, 4);

    // Auto-follow mode stays at scroll = 0 when new chunks arrive.
    transcript.scroll = 0;
    push_running_chunk(&mut transcript, "line c\n", 40, 2, 0, 0);
    assert_eq!(transcript.scroll, 0);

    assert!(!update_installed(
        &[
            "Checking for updates...".into(),
            "ncell-cli is already up to date (v0.6.1).".into()
        ],
        ""
    ));
    assert!(update_installed(
        &[
            "Checking for updates...".into(),
            "Successfully updated to v0.6.2!".into()
        ],
        ""
    ));
    assert!(update_installed(
        &[r#"{"latest":"v0.6.2","status":"updated"}"#.into()],
        ""
    ));
}

#[test]
fn reserved_rows_stay_steady_across_filtering_and_command_submission() {
    let completer = Completer::new();
    let root = completer.complete("", 0, true, &[]);
    let mut reserved = 0;

    // Opening root completion expands the reserved area to hold the full popup.
    let mut rows = dropdown(&root, 0, "", 0, 90, 40);
    let root_height = rows.len();
    assert!(root_height > 15);
    apply_reserved_rows(&mut rows, &mut reserved, 43);
    assert_eq!(reserved, root_height);
    assert_eq!(rows.len(), root_height);

    // Narrowing while typing "re" keeps the same reserved block so the prompt stays put.
    let filtered = completer.complete("re", 2, false, &[]);
    let mut rows = dropdown(&filtered, 0, "re", 0, 90, 40);
    assert!(rows.len() < root_height);
    apply_reserved_rows(&mut rows, &mut reserved, 43);
    assert_eq!(reserved, root_height);
    assert_eq!(rows.len(), root_height);

    // Selecting a complete command or returning to an empty prompt after running it keeps
    // the already-taken space below the prompt so the screen never snaps down.
    let mut empty_rows = Vec::new();
    apply_reserved_rows(&mut empty_rows, &mut reserved, 43);
    assert_eq!(reserved, root_height);
    assert_eq!(empty_rows.len(), root_height);

    // Shrinking the terminal clamps reserved height safely.
    let mut rows = dropdown(&root, 0, "", 0, 90, 40);
    apply_reserved_rows(&mut rows, &mut reserved, 12);
    assert_eq!(reserved, 12);
    assert_eq!(rows.len(), 12);

    // Clipped non-category menus also display scroll pagination in the bottom border.
    let clipped_root = dropdown(&root, 0, "", 0, 80, 8);
    assert!(strip_ansi(clipped_root.last().unwrap()).contains("1–6 of"));

    // Before output fills the reserved area, it grows downward without pulling old lines down;
    // once output fills or exceeds the reserved rows, the full terminal height is used.
    assert_eq!(output_view_height(40, 9, 3), 33);
    assert_eq!(output_view_height(40, 9, 6), 36);
    assert_eq!(output_view_height(40, 9, 10), 40);
    assert_eq!(output_view_height(40, 9, 25), 40);
    assert_eq!(output_view_height(6, 10, 0), 1);
    assert_eq!(consume_reserved(9, 6), 3);
    assert_eq!(consume_reserved(9, 12), 0);
}

#[test]
fn missing_or_invalid_arguments_block_enter_and_list_required_arguments() {
    for (input, expected_parts) in [
        ("recharge online 5", &["--gateway <GATEWAY>"][..]),
        ("sms send-free", &["<NUMBER>", "<TEXT>"]),
        ("sms send-free 9800000001", &["<TEXT>"]),
        (
            "sim block",
            &[
                "--reason <REASON>",
                "--alt-number <ALT_NUMBER>",
                "--doc-type <DOC_TYPE>",
                "--doc-id <DOC_ID>",
                "--address <ADDRESS>",
            ],
        ),
        ("transfer send 9800000001", &["<AMOUNT>"]),
        ("gift send 9800000001", &["<ID>"]),
        ("recharge card", &["<PIN>"]),
        ("login", &["<NUMBER>"]),
        ("plans subscribe", &["<ID>"]),
        ("sim", &["services", "block"]),
    ] {
        match parse_line(input) {
            Err(ParseError::Message(msg)) => {
                for part in expected_parts {
                    assert!(
                        msg.contains(part),
                        "`{input}` error `{msg}` missing `{part}`"
                    );
                }
            }
            Ok(_) => panic!("`{input}` unexpectedly succeeded parse_line"),
            Err(ParseError::Display(_)) => panic!("`{input}` unexpectedly returned help"),
        }
    }

    for invalid_input in [
        "login 123",
        "sms send-free 9800000001 \"   \"",
        "recharge card 123",
        "recharge online 0 --gateway esewa",
        "transfer send 9800000001 -5",
        "gift activate \"   \"",
        "plans search \"  \"",
    ] {
        assert!(
            matches!(parse_line(invalid_input), Err(ParseError::Message(_))),
            "expected upfront validation failure for `{invalid_input}`"
        );
    }
}

fn strip_terminal_escapes(input: &str) -> String {
    let mut out = String::new();
    let mut index = 0;
    while index < input.len() {
        let rest = &input[index..];
        if let Some(seq_len) = osc_sequence_len(rest) {
            index += seq_len;
            continue;
        }
        if rest.starts_with("\x1b[") {
            let mut end = 2;
            while end < rest.len() {
                let b = rest.as_bytes()[end];
                end += 1;
                if (b'@'..=b'~').contains(&b) {
                    break;
                }
            }
            index += end;
            continue;
        }
        let ch = rest.chars().next().expect("non-empty");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

#[test]
fn wrapped_urls_preserve_full_osc8_hyperlink_across_all_rows() {
    let full_url = "https://pgw.ncell.com.np/PaymentMiddleWare/Payment?transactionPin=220b9102-eb1d-4bd3-bd68-7f8cfdf3b510";
    let mut transcript = Transcript::default();
    transcript.push_str(&format!("Payment URL: {full_url}\n"));

    let rows = transcript.wrapped_lines(87, false);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|(_, used)| *used <= 87));

    let expected_open = format!("\x1b]8;;{full_url}\x1b\\");
    for (row, _) in &rows {
        assert!(
            row.contains(&expected_open),
            "row `{row:?}` missing full OSC 8 opener `{expected_open:?}`"
        );
        assert!(
            row.ends_with("\x1b]8;;\x1b\\"),
            "row `{row:?}` did not close OSC 8 cleanly"
        );
    }
    let plain: String = rows
        .iter()
        .map(|(row, _)| strip_terminal_escapes(row))
        .collect();
    assert_eq!(plain, format!("Payment URL: {full_url}"));
}

#[test]
fn wrap_ansi_and_link_urls_handle_word_wraps_punctuation_and_existing_links() {
    let multiword = "\x1b]8;;https://example.com/pay\x1b\\Click here to open the complete payment gateway page\x1b]8;;\x1b\\";
    let rows = wrap_ansi(multiword, 30);
    assert!(rows.len() >= 2);
    assert!(rows.iter().all(|(_, used)| *used <= 30));
    for (row, _) in &rows {
        assert!(row.contains("\x1b]8;;https://example.com/pay\x1b\\"));
        assert!(row.ends_with("\x1b]8;;\x1b\\"));
    }

    assert_eq!(
        link_urls("See (https://example.com/a(1)/b).").as_ref(),
        "See (\x1b]8;;https://example.com/a(1)/b\x1b\\https://example.com/a(1)/b\x1b]8;;\x1b\\)."
    );
    assert_eq!(
        link_urls("prefix_https://example.com").as_ref(),
        "prefix_https://example.com"
    );
    let already_linked = "\x1b]8;;https://example.com\x1b\\https://example.com\x1b]8;;\x1b\\";
    assert_eq!(link_urls(already_linked).as_ref(), already_linked);

    let colored = "\x1b[32mhttps://example.com/path/to/checkout\x1b[0m";
    let colored_rows = wrap_ansi(&link_urls(colored), 22);
    assert_eq!(colored_rows.len(), 2);
    assert!(
        colored_rows[1]
            .0
            .starts_with("\x1b[32m\x1b]8;;https://example.com/path/to/checkout\x1b\\")
    );
    assert_eq!(
        colored_rows
            .iter()
            .map(|(row, _)| strip_terminal_escapes(row))
            .collect::<String>(),
        "https://example.com/path/to/checkout"
    );
}
