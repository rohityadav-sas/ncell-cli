use super::*;
use serde_json::json;

fn options(input: &str, explicit: bool) -> Completion {
    Completer::new().complete(input, input.len(), explicit)
}
fn values(completion: &Completion) -> Vec<&str> {
    completion
        .suggestions
        .iter()
        .map(|item| item.value.as_str())
        .collect()
}

#[test]
fn root_is_hidden_until_typing_or_explicit_shortcut_and_schema_stays_authoritative() {
    assert!(options("", false).suggestions.is_empty());
    assert_eq!(values(&options("ga", false)), ["game"]);
    assert_eq!(values(&options("up", false)), ["update"]);
    let all = options("", true);
    assert!(values(&all).contains(&"login"));
    assert!(values(&all).contains(&"exit"));
    assert!(!values(&all).contains(&"interactive"));
    for child in Completer::new().root.get_subcommands() {
        if child.get_name() != "help" {
            assert!(
                values(&all).contains(&child.get_name()),
                "{}",
                child.get_name()
            );
        }
    }
}

#[test]
fn suggestions_follow_subcommands_and_global_options_without_invalid_reordering() {
    assert_eq!(values(&options("game sp", false)), ["spin"]);
    assert_eq!(values(&options("game spin --co", false)), ["--count"]);
    assert_eq!(values(&options("--json game sp", false)), ["spin"]);
    assert_eq!(values(&options("account --json a", false)), ["add"]);
    assert!(
        options("account --json --help add ", true)
            .suggestions
            .is_empty()
    );
    assert!(options("-- game sp", false).suggestions.is_empty());
    assert!(options("invalid game sp", false).suggestions.is_empty());
}

#[test]
fn flags_prioritize_action_options_and_hide_flags_already_used() {
    let result = options("plans --", false);
    assert_eq!(values(&result), ["--sort", "--refresh", "--json", "--help"]);
    assert_eq!(result.suggestions[0].description, "Sort by a column");
    let result = options("login 9812345678 --verify --", false);
    assert!(!values(&result).contains(&"--verify"));
    assert!(values(&result).contains(&"--help"));
    assert!(
        options("login 9812345678 --verify --verify --", false)
            .suggestions
            .is_empty()
    );
}

#[test]
fn pending_options_offer_values_and_preserve_equals_form() {
    assert_eq!(values(&options("game spin --count ", true)), ["all"]);
    assert_eq!(
        values(&options("game spin --count=a", false)),
        ["--count=all"]
    );
    assert_eq!(
        values(&options("plans --sort i", false)),
        ["id:asc", "id:desc"]
    );
    assert_eq!(
        values(&options("plans --sort p", false)),
        ["price:asc", "price:desc"]
    );
    assert_eq!(
        values(&options("plans --sort=validity:", false)),
        ["--sort=validity:asc", "--sort=validity:desc"]
    );
    assert!(
        options("game spin --count oops --", false)
            .suggestions
            .is_empty()
    );
}

#[test]
fn sorting_completes_comma_values_and_keeps_the_discovery_hint() {
    let result = options("plans --sort price:asc,v", false);
    assert_eq!(
        values(&result),
        ["price:asc,validity:asc", "price:asc,validity:desc"]
    );
    assert_eq!(
        result.hint.as_deref(),
        Some("add , for another field (id:asc,price:asc,validity:asc)")
    );
    assert!(result.sort_hint);
    assert_eq!(
        values(&options("plans --sort price:asc,validity:desc", false)),
        ["price:asc,validity:desc"]
    );
}

#[test]
fn duplicate_nonrepeatable_inline_values_are_not_suggested() {
    assert!(
        options("game spin --count 1 --count=a", false)
            .suggestions
            .is_empty()
    );
}

#[test]
fn required_hints_advance_after_complete_numbers_and_closed_quotes() {
    assert!(
        options("sms send-free ", false)
            .hint
            .unwrap()
            .starts_with("<number> <text>")
    );
    for number in ["9812345678", "+9779812345678"] {
        assert!(
            options(&format!("sms send-free {number}"), false)
                .hint
                .unwrap()
                .starts_with("<text>")
        );
        assert!(
            options(&format!("sms send-free {number} \""), false)
                .hint
                .unwrap()
                .starts_with("<text>")
        );
        assert!(
            options(&format!("sms send-free {number} \"hello\""), false)
                .hint
                .is_none()
        );
    }
    assert!(options("login 9812345678", false).hint.is_none());
}

#[test]
fn variadic_task_ids_do_not_offer_all_after_an_id_or_more_after_all() {
    assert_eq!(values(&options("game claim-task a", false)), ["all"]);
    assert!(options("game claim-task 1 a", false).suggestions.is_empty());
    assert!(
        options("game claim-task all a", false)
            .suggestions
            .is_empty()
    );
}

#[test]
fn cursor_completion_replaces_whole_current_word_including_suffix() {
    let input = "game spxxxxx --count 1";
    let result = Completer::new().complete(input, 7, false);
    assert_eq!(values(&result), ["spin"]);
    assert_eq!(&input[result.replace], "spxxxxx");
}

#[test]
fn file_completions_reflect_real_edit_delete_and_run_scopes() {
    let base = std::env::temp_dir().join(format!("ncell-completion-{}", uuid::Uuid::new_v4()));
    let library = base.join("library");
    let cwd = base.join("cwd");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::create_dir_all(cwd.join("nested")).unwrap();
    std::fs::create_dir_all(cwd.join("nested/folder name")).unwrap();
    std::fs::write(library.join("daily.ncell"), "status").unwrap();
    std::fs::write(cwd.join("local script.ncell"), "status").unwrap();
    std::fs::write(cwd.join("readme.txt"), "ignored").unwrap();
    std::fs::write(cwd.join("nested/inside.ncell"), "status").unwrap();
    assert_eq!(
        file_suggestions("", false, &cwd, Some(&library))
            .iter()
            .map(|item| item.value.as_str())
            .collect::<Vec<_>>(),
        ["daily.ncell"]
    );
    assert_eq!(
        file_suggestions("", true, &cwd, Some(&library))
            .iter()
            .map(|item| item.value.as_str())
            .collect::<Vec<_>>(),
        ["\"local script.ncell\"", "daily.ncell"]
    );
    assert!(
        file_suggestions("nested/", true, &cwd, Some(&library))
            .iter()
            .any(|item| item.value == "nested/inside.ncell")
    );
    let directory = file_suggestions("nested/folder", true, &cwd, Some(&library)).remove(0);
    assert!(!directory.append_space);
    assert!(directory.value.starts_with('"'));
    assert!(!directory.value.ends_with('"'));
    assert!(file_suggestions("nested/", false, &cwd, Some(&library)).is_empty());
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn required_values_precede_options_until_every_argument_is_complete() {
    for input in [
        "sms send-free ",
        "sms send-free 9829493372",
        "sms send-free 9829493372 ",
        "sms send-free 9829493372 \"hello",
        "login ",
    ] {
        let result = options(input, true);
        assert!(!values(&result).contains(&"--json"), "{input}");
    }
    assert_eq!(values(&options("sms send-free ", true)), ["--help"]);
    assert!(values(&options("sms send-free 9829493372 \"hello\" ", true)).contains(&"--json"));
    assert!(values(&options("login 9829493372 ", true)).contains(&"--verify"));
}

#[test]
fn argument_and_option_slots_stay_quiet_until_typing_or_explicit_request() {
    for input in [
        "sms send-free ",
        "login ",
        "script run ",
        "game spin --count ",
        "plans --sort ",
        "balance ",
    ] {
        let result = options(input, false);
        assert!(result.suggestions.is_empty(), "{input}");
    }
    assert!(options("sms send-free ", false).hint.is_some());
    assert_eq!(values(&options("sms send-free ", true)), ["--help"]);
    assert_eq!(values(&options("game spin --count a", false)), ["all"]);
}

#[test]
fn subscribe_catalog_lists_unique_packs_including_best_offers() {
    let catalog = json!({
        "availablePackages": [
            {"id":"984","ncellName":"SMS pack","productOfferingPrice":{"price":"15.00"}},
            {"id":"856","ncellName":"Voice pack","productOfferingPrice":{"price":"25.00"}},
            {"id":"856","ncellName":"Duplicate pack"}
        ],
        "bestOffers": [
            {"id":"13","ncellName":"Best voice offer","productOfferingPrice":{"price":"30.00"}}
        ]
    });
    let packs = packs_from_catalog(&catalog).unwrap();
    assert_eq!(packs.len(), 3);
    assert_eq!(pack_suggestions(&packs, "SMS")[0].value, "984");
    assert_eq!(pack_suggestions(&packs, "Best")[0].value, "13");
    assert!(packs_from_catalog(&json!({})).is_err());
    let request = options("plans subscribe ", true);
    assert!(request.needs_packs);
    assert!(!options("plans subscribe ", false).needs_packs);
}

#[test]
fn new_commands_and_enum_options_complete_without_plan_pack_crosstalk() {
    let opts = options("", true);
    let root = values(&opts);
    for expected in [
        "sim", "usage", "history", "saapati", "transfer", "gift", "recharge", "rewardz", "centers",
    ] {
        assert!(root.contains(&expected), "missing root command {expected}");
    }
    let payg = options("sim payg ", true);
    let payg_vals = values(&payg);
    for expected in [
        "status",
        "enable",
        "disable",
        "--yes",
        "--dry-run",
        "--help",
    ] {
        assert!(
            payg_vals.contains(&expected),
            "missing {expected} in {payg_vals:?}"
        );
    }
    assert_eq!(
        values(&options("gift list --sort ", true)),
        ["price", "validity", "name"]
    );
    let saapati_cat = options("saapati apply 40 --category ", true);
    assert_eq!(values(&saapati_cat), ["balance", "data", "voice", "sms"]);
    assert!(!options("gift send 9812345678 ", true).needs_packs);
    assert!(options("gift send 9812345678 ", false).hint.is_some());

    let online_hint = options("recharge online 5 ", false).hint.unwrap();
    assert!(online_hint.contains("--gateway <GATEWAY>"));
    assert!(online_hint.contains("Required"));
    assert_eq!(
        values(&options("recharge online 5 ", true))
            .first()
            .copied(),
        Some("--gateway")
    );
    let block_hint = options("sim block ", false).hint.unwrap();
    assert!(block_hint.contains("--reason <REASON>"));
    assert!(block_hint.contains("--address <ADDRESS>"));
    assert!(block_hint.contains("Required"));

    assert_eq!(
        values(&options("recharge online 5 --gateway ", true)),
        ["esewa", "khalti", "connectips"]
    );
    assert_eq!(
        values(&options("recharge online 5 --gateway e", false)),
        ["esewa"]
    );
    assert_eq!(
        values(&options("recharge online 5 --gateway=8", false)),
        ["--gateway=81"]
    );
    assert_eq!(
        values(&options("gift send 9812345678 38 --online k", false)),
        ["khalti"]
    );
    assert_eq!(
        values(&options("recharge online ", true)),
        ["100", "150", "200", "500", "1000", "--help"]
    );
    assert_eq!(
        values(&options("sim block --doc-type ", true)),
        ["Citizenship", "Passport"]
    );
    assert_eq!(
        values(&options("sim block --doc-type p", false)),
        ["Passport"]
    );
    assert_eq!(
        values(&options("usage --days ", true)),
        ["1", "7", "14", "30"]
    );
    assert_eq!(
        values(&options("history packs --days ", true)),
        ["1", "7", "14", "30", "60", "90"]
    );
    assert!(options("usage --days 45 --", false).suggestions.is_empty());
    let saved = account_suggestions(
        "98",
        &["9800000001".into(), "9811111111".into()],
        Some("9800000001"),
        Some("9822222222"),
    );
    assert_eq!(
        saved
            .iter()
            .map(|s| (s.value.as_str(), s.description.as_str()))
            .collect::<Vec<_>>(),
        [
            ("9800000001", "Active saved account"),
            ("9811111111", "Saved account"),
            ("9822222222", "Pending OTP login"),
        ]
    );
}
