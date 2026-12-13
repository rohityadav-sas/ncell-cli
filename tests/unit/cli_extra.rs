use super::*;
use crate::cli::{Args, Command, run_with, validate_args};
use clap::Parser;
use ncell_cli::api::Client;
use serde_json::json;
use std::path::Path;

#[test]
fn parses_and_validates_all_new_commands_and_flags() {
    let valid_invocations: &[&[&str]] = &[
        &["ncell", "sim", "services"],
        &["ncell", "sim", "unsubscribe", "101", "--dry-run"],
        &["ncell", "sim", "payg"],
        &["ncell", "sim", "payg", "status"],
        &["ncell", "sim", "payg", "disable", "--yes"],
        &[
            "ncell",
            "sim",
            "block",
            "--reason",
            "Lost",
            "--alt-number",
            "9800000001",
            "--doc-type",
            "Citizenship",
            "--doc-id",
            "123",
            "--address",
            "Kathmandu",
            "--dry-run",
        ],
        &["ncell", "usage"],
        &["ncell", "usage", "--days", "30"],
        &[
            "ncell",
            "usage",
            "details",
            "--days",
            "7",
            "--category",
            "data",
            "--otp",
            "123456",
        ],
        &[
            "ncell", "history", "packs", "--days", "30", "--page", "1", "--limit", "20",
        ],
        &["ncell", "history", "recharge"],
        &["ncell", "history", "transfer"],
        &["ncell", "history", "missed-calls"],
        &["ncell", "saapati"],
        &["ncell", "saapati", "list", "--type", "data"],
        &[
            "ncell",
            "saapati",
            "apply",
            "40",
            "--category",
            "balance",
            "--dry-run",
        ],
        &[
            "ncell",
            "transfer",
            "send",
            "9800000001",
            "50",
            "--otp",
            "111222",
            "--yes",
        ],
        &[
            "ncell",
            "transfer",
            "request",
            "9800000001",
            "50",
            "--dry-run",
        ],
        &["ncell", "transfer", "requests"],
        &["ncell", "transfer", "respond", "REQ1", "accept", "--yes"],
        &[
            "ncell", "gift", "list", "--type", "data", "--sort", "validity", "--desc",
        ],
        &[
            "ncell",
            "gift",
            "send",
            "9800000001",
            "10",
            "--from",
            "A",
            "--message",
            "Hi",
            "--online",
            "esewa",
            "--dry-run",
        ],
        &["ncell", "gift", "vouchers"],
        &["ncell", "gift", "activate", "CODE1", "--yes"],
        &["ncell", "gift", "history", "--kind", "received", "--desc"],
        &["ncell", "recharge", "info"],
        &[
            "ncell",
            "recharge",
            "card",
            "1234567890123456",
            "--number",
            "9800000001",
            "--dry-run",
        ],
        &[
            "ncell",
            "recharge",
            "online",
            "100",
            "--gateway",
            "khalti",
            "--yes",
        ],
        &["ncell", "rewardz"],
        &["ncell", "rewardz", "status"],
        &[
            "ncell", "rewardz", "offers", "--type", "1", "--start", "0", "--limit", "50",
        ],
        &["ncell", "rewardz", "redeem", "77", "--dry-run"],
        &[
            "ncell", "rewardz", "history", "--type", "burn", "--limit", "10",
        ],
        &["ncell", "rewardz", "expiring", "--months", "3"],
        &["ncell", "centers"],
        &["ncell", "centers", "Kathmandu"],
    ];

    for argv in valid_invocations {
        let parsed = Args::try_parse_from(*argv)
            .unwrap_or_else(|e| panic!("failed to parse {:?}: {e}", argv));
        validate_args(&parsed).unwrap_or_else(|e| panic!("failed to validate {:?}: {e}", argv));
    }

    assert!(matches!(
        Args::try_parse_from(["ncell", "saapati"]).unwrap().command,
        Some(Command::Saapati { action: None })
    ));
    assert!(matches!(
        Args::try_parse_from(["ncell", "rewardz"]).unwrap().command,
        Some(Command::Rewardz { action: None })
    ));

    let invalid_ranges: &[&[&str]] = &[
        &["ncell", "usage", "--days", "0"],
        &["ncell", "usage", "--days", "31"],
        &["ncell", "usage", "details", "--page", "0"],
        &["ncell", "usage", "details", "--limit", "201"],
        &["ncell", "history", "packs", "--days", "91"],
        &["ncell", "history", "packs", "--limit", "0"],
        &["ncell", "rewardz", "offers", "--limit", "101"],
        &["ncell", "recharge", "card", "123"],
        &["ncell", "recharge", "online", "0", "--gateway", "esewa"],
        &["ncell", "transfer", "send", "123", "50"],
        &["ncell", "sim", "unsubscribe", "   "],
        &["ncell", "gift", "activate", "   "],
    ];
    for argv in invalid_ranges {
        let parsed = Args::try_parse_from(*argv).unwrap();
        assert!(
            validate_args(&parsed).is_err(),
            "expected validation failure for {:?}",
            argv
        );
    }
    assert!(Args::try_parse_from(["ncell", "recharge", "online", "5"]).is_err());
}

#[test]
fn validation_and_formatting_helpers_cover_edge_cases() {
    assert_eq!(parse_positive_amount(" 50.5 ").unwrap(), "50.5");
    for bad in ["0", "-5", "abc", "1e5", "+10", "NaN"] {
        assert!(parse_positive_amount(bad).is_err(), "{bad}");
    }
    assert_eq!(mask_pin("123456789012"), "********9012");
    assert_eq!(mask_pin("123"), "***");

    assert_eq!(
        loyalty_cache_path(Path::new("/tmp/cache"), "+977-9800000000").unwrap(),
        Path::new("/tmp/cache/loyalty-9779800000000.json")
    );
    assert!(loyalty_cache_path(Path::new("/tmp/cache"), "no-digits").is_none());

    let profile = json!({
        "status": "B01",
        "simType": "USIM",
        "subscriberDetail": {
            "firstName": "Ram",
            "middleName": "B",
            "lastName": "Thapa",
            "ratePlanDisplayName": null,
            "ratePlanName": "Education  Plan",
            "email": "ram@example.com",
            "dateOfBirth": "2000-01-01",
            "registerDate": "2020-01-01"
        },
        "paymentDetail": {"paidMode": "PREPAID", "loanAmount": "40"},
        "pinPukDetails": {"pin1": "1234", "puk1": "99998888"},
        "supplementaryNumberList": [{"msisdn": "9800000002", "status": "Active"}],
        "linkedAccountList": [{"msisdn": "9800000003", "gatewayName": "eSewa"}]
    });
    assert_eq!(profile_full_name(&profile), "Ram B Thapa");
    print_profile("9800000000", &profile);
}

#[test]
fn service_sr_and_gateway_matchers_work_safely() {
    let services = json!({
        "productList": [
            {"subscriptionCode": "101", "productName": "Ringtone Pack", "isDeactivationAllowed": true},
            {"subscriptionCode": "102", "productName": "Core Plan", "isDeactivationAllowed": false}
        ],
        "digitalVASList": [
            {"subscriptionCode": "202", "productName": "Cloud Drive", "vendorId": "V", "serviceId": "S"}
        ]
    });
    let (item, is_dig) = find_subscribed_service(&services, "101").unwrap();
    assert_eq!(item["productName"], "Ringtone Pack");
    assert!(!is_dig);
    let (item, is_dig) = find_subscribed_service(&services, "cloud").unwrap();
    assert_eq!(item["subscriptionCode"], "202");
    assert!(is_dig);
    assert!(find_subscribed_service(&services, "missing").is_err());
    assert!(deactivation_allowed(&json!(1)));
    assert!(deactivation_allowed(&json!(true)));
    assert!(!deactivation_allowed(&json!(0)));
    assert!(!deactivation_allowed(&json!(false)));
    assert!(is_payg_block_item(&json!({"subscriptionCode": "5014427"})));
    assert!(is_payg_block_item(&json!({"name": "Mobile Data PAYG"})));
    assert!(!is_payg_block_item(
        &json!({"subscriptionCode": "9822", "name": "Missed Call"})
    ));

    let sr = json!({"srTypeList": [{"srId": "99", "srTypeName": "SIM Block/UnBlock"}]});
    assert_eq!(find_sim_block_sr_id(&sr).unwrap(), "99");
    let live_sr = json!({
        "srTypeInfo": [
            {"id": 6, "srTypeId": "Complaint", "srTypeName": "Complaint"},
            {"id": 8, "srTypeId": "SIM Block/UnBlock", "srTypeName": "SIM Block/UnBlock"}
        ]
    });
    assert_eq!(find_sim_block_sr_id(&live_sr).unwrap(), "SIM Block/UnBlock");
    assert!(find_sim_block_sr_id(&json!({"srTypeInfo": []})).is_err());

    assert_eq!(
        collapse_ws("One Mall\nNear   Museum "),
        "One Mall Near Museum"
    );
    assert_eq!(format_saapati_amount("1".into(), "GB"), "1 GB");
    assert_eq!(
        format_saapati_amount("Unlimited Ncell - Ncell MINS".into(), "MINS"),
        "Unlimited Ncell - Ncell MINS"
    );

    let gateways = json!({
        "responseData": [{
            "paymentGateways": [
                {"paymentGatewayIdentifier": "81", "displayName": "eSewa", "name": "eSewa"},
                {"paymentGatewayIdentifier": "44", "displayName": "Khalti", "name": "Khalti"}
            ]
        }]
    });
    assert_eq!(resolve_gateway_id(&gateways, Some("esewa")).unwrap(), "81");
    assert_eq!(resolve_gateway_id(&gateways, Some("44")).unwrap(), "44");
    assert!(resolve_gateway_id(&gateways, None).is_err());
    assert!(resolve_gateway_id(&gateways, Some("unknown")).is_err());
}

#[test]
fn dry_run_and_script_compatibility_never_trigger_network_or_fail_validation() {
    let mut mock = mockito::Server::new();
    let _no_calls = mock.mock("POST", mockito::Matcher::Any).expect(0).create();
    let mut rt = Runtime {
        client: Some(Client::with_base_url(&mock.url()).unwrap()),
        game: None,
    };

    for argv in [
        vec!["ncell", "sim", "payg", "disable", "--dry-run", "--json"],
        vec![
            "ncell",
            "sim",
            "block",
            "--reason",
            "Lost",
            "--alt-number",
            "9800000001",
            "--doc-type",
            "Citizenship",
            "--doc-id",
            "123",
            "--address",
            "KTM",
            "--dry-run",
            "--json",
        ],
        vec!["ncell", "saapati", "apply", "40", "--dry-run", "--json"],
        vec![
            "ncell",
            "transfer",
            "send",
            "9800000001",
            "50",
            "--dry-run",
            "--json",
        ],
        vec![
            "ncell",
            "transfer",
            "request",
            "9800000001",
            "50",
            "--dry-run",
            "--json",
        ],
        vec![
            "ncell",
            "transfer",
            "respond",
            "REQ1",
            "accept",
            "--dry-run",
            "--json",
        ],
        vec!["ncell", "gift", "activate", "V1", "--dry-run", "--json"],
        vec![
            "ncell",
            "recharge",
            "card",
            "1234567890123456",
            "--dry-run",
            "--json",
        ],
    ] {
        let args = Args::try_parse_from(argv).unwrap();
        run_with(args, &mut rt).unwrap();
    }

    // Deterministic confirmation tests independent of test-runner TTY state
    use crate::cli::confirm_action_with;
    assert!(confirm_action_with(true, false, || unreachable!(), "no tty", "cancelled").is_ok());
    assert!(confirm_action_with(false, false, || unreachable!(), "no tty", "cancelled").is_err());
    assert!(confirm_action_with(false, true, || Ok("yes\n".into()), "no tty", "cancelled").is_ok());
    assert!(confirm_action_with(false, true, || Ok("no\n".into()), "no tty", "cancelled").is_err());

    let saapati_resp = json!({
        "loanAmount": [
            {"id": 1, "amount": "1", "amountUom": "GB", "price": "47", "pricePlanCode": "S5002826"},
            {"id": 13, "amount": "Unlimited Ncell - Ncell MINS", "amountUom": "MINS", "price": "50"}
        ]
    });
    let loan_list = loan_items(&saapati_resp).unwrap();
    assert_eq!(loan_list.len(), 2);
    assert_eq!(
        format_saapati_amount(
            first_non_empty(&loan_list[0], &["loanAmount", "amount", "value"]),
            &first_non_empty(&loan_list[0], &["amountUom"])
        ),
        "1 GB"
    );
    assert_eq!(
        format_saapati_amount(
            first_non_empty(&loan_list[1], &["loanAmount", "amount", "value"]),
            &first_non_empty(&loan_list[1], &["amountUom"])
        ),
        "Unlimited Ncell - Ncell MINS"
    );

    let wrapped_info = format_wrapped_prefixed(
        "  Info: ",
        "You are in BRONZE Tier!\nYour SILVER tier gives lower points.\nSpend more to reach SILVER.",
        Some(50),
    );
    assert!(wrapped_info.len() >= 2);
    assert!(wrapped_info[0].starts_with("  Info: "));
    assert!(wrapped_info[1].starts_with("        "));
    assert!(wrapped_info.iter().all(|line| line.chars().count() <= 50));

    let gift_rows = vec![vec![
        "68".into(),
        "RS 22 Day Unlimited Voice".into(),
        "Rs. 22.0".into(),
        "Instant".into(),
        "Gift unlimited calls within Ncell network and 100 SMS valid for 1 day".into(),
    ]];
    let wrapped_table = format_table_lines(
        &["ID", "Name", "Price", "Method", "Description"],
        &gift_rows,
        Some(78),
    );
    assert!(wrapped_table.len() > 3);
    assert_eq!(wrapped_table[1].chars().count(), 78);
    assert!(wrapped_table.iter().all(|line| line.chars().count() <= 78));
    let unwrapped_table = format_table_lines(
        &["ID", "Name", "Price", "Method", "Description"],
        &gift_rows,
        None,
    );
    assert_eq!(unwrapped_table.len(), 3);
}

#[test]
fn cdr_record_extraction_and_formatting_cover_v2_and_v3_shapes() {
    let v2 = json!({
        "transactionDetailResponse": {
            "productDetailList": [{
                "date": "2026-12-13",
                "time": "20:27:00",
                "duration": {"value": "13s"},
                "product": {"name": "Outgoing calls", "value": "9801112233", "type": "VOICESMS"},
                "usage": {"uom": "Rs", "amount": "0.55"}
            }]
        }
    });
    let v2_records = extract_cdr_records(&v2);
    assert_eq!(v2_records.len(), 1);
    assert_eq!(
        cdr_row(&v2_records[0]),
        vec![
            "2026-12-13 08:27 PM",
            "Outgoing calls",
            "9801112233",
            "13s",
            "Rs 0.55",
        ]
    );

    let v3 = json!({
        "activityResponse": {
            "recentActivities": {
                "rows": [{
                    "date": "Dec 12, 2026",
                    "time": "03:50",
                    "title": "Data",
                    "category": "DATA",
                    "directionLabel": "Internet",
                    "volume": {"displayText": "0.35 GB"},
                    "amount": {"displayText": "Rs 0.00"}
                }]
            }
        }
    });
    let v3_records = extract_cdr_records(&v3);
    assert_eq!(v3_records.len(), 1);
    assert_eq!(
        cdr_row(&v3_records[0]),
        vec![
            "2026-12-12 03:50 AM",
            "Data",
            "Internet",
            "0.35 GB",
            "Rs 0.00",
        ]
    );
}
