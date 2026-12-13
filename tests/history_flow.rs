use mockito::{Matcher, Server};
use ncell_cli::api::{CdrQuery, Client, nepal_today_plus_days_check, subscriber_identity};
use serde_json::json;

#[test]
fn usage_summary_cdr_otp_with_empty_body_and_history_endpoints() {
    let mut server = Server::new();
    let client = Client::with_base_url(&server.url()).unwrap();

    let profile = json!({
        "subscriberDetail": {
            "subscriberId": "SUB123",
            "signatureId": "SIG999"
        }
    });
    let (sub_id, sig_id) = subscriber_identity(&profile).unwrap();
    assert_eq!((sub_id, sig_id), ("SUB123", "SIG999"));

    let summary_mock = server
        .mock("POST", "/v4.0/accountmgt/transaction/history/summary")
        .match_body(Matcher::PartialJson(json!({
            "transactionSummaryRequest": {
                "msisdn": "9800000000",
                "subId": "SUB123",
                "signatureId": "SIG999",
                "timeZone": "Asia/Kathmandu",
                "transactionType": "USAGE"
            }
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "transactionSummaryResponse": {"dataUsage": "1.2 GB", "totalCharge": "0.00"}
            })
            .to_string(),
        )
        .create();

    // OTP generate returns HTTP 200 with empty body on live Ncell API
    let otp_gen_mock = server
        .mock("POST", "/v1.0/accountmgt/otp/generate")
        .match_body(Matcher::PartialJson(json!({
            "generateOTPRequest": {
                "msisdn": "9800000000",
                "subId": "SUB123",
                "action": "TRAN"
            }
        })))
        .with_status(200)
        .with_body("")
        .create();

    let otp_val_mock = server
        .mock("POST", "/v1.0/accountmgt/otp/validate")
        .match_body(Matcher::PartialJson(json!({
            "validateOTPRequest": {
                "subId": "SUB123",
                "otp": "E6M91v5S7A/3zJGu1O1pGw=="
            }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": null}}).to_string())
        .create();

    let cdr_mock = server
        .mock("POST", "/v2.0/accountmgt/transaction/history/detail")
        .match_body(Matcher::PartialJson(json!({
            "transactionDetailRequest": {
                "subId": "SUB123",
                "pagination": {
                    "range": 50,
                    "start": 1,
                    "pageOffSet": 1,
                    "totalRecords": 0,
                    "originalTotalRecords": 0
                },
                "timeZone": "Asia/Kathmandu"
            },
            "requestHeader": {
                "action": "CONSENT"
            }
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "transactionDetailResponse": {
                    "transactionDetails": [{"serviceType": "DATA", "usage": "50 MB", "charge": "0"}]
                }
            })
            .to_string(),
        )
        .create();

    let missed_mock = server
        .mock("POST", "/v1.0/subscribermgt/missed-calls/details/query")
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "missedCallsDetailResponse": {"missedCallsList": [{"callingNumber": "9811111111"}]}
            })
            .to_string(),
        )
        .create();

    let packs_mock = server
        .mock("POST", "/v1.0/billingmgt/subscription/history")
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "00"},
                "productSubscriptionHistoryResponse": {"subscriptionHistoryList": [{"productName": "1GB"}]}
            })
            .to_string(),
        )
        .create();

    let recharge_hist_mock = server
        .mock("POST", "/v1.0/accountmgt/history/recharge")
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "200"}, "rechargeLogList": []}).to_string(),
        )
        .create();

    let transfer_hist_mock = server
        .mock("POST", "/v1.0/accountmgt/history/balance-transfer")
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "00"}, "balanceTransferHistoryList": []})
                .to_string(),
        )
        .create();

    let summary = client
        .usage_summary("9800000000", "tok", "dev-1", sub_id, sig_id, 7)
        .unwrap();
    assert_eq!(summary["dataUsage"], "1.2 GB");

    client
        .cdr_request_otp("9800000000", "tok", "dev-1", sub_id)
        .unwrap();
    client
        .cdr_validate_otp("9800000000", "tok", "dev-1", sub_id, "654321")
        .unwrap();
    let cdr = client
        .cdr_details(
            "9800000000",
            "tok",
            &CdrQuery {
                device_id: "dev-1",
                sub_id,
                days: 7,
                page_offset: 1,
                range: 50,
            },
        )
        .unwrap();
    assert_eq!(
        cdr["transactionDetailResponse"]["transactionDetails"][0]["serviceType"],
        "DATA"
    );
    let missed = client.missed_calls("9800000000", "tok").unwrap();
    assert_eq!(missed["missedCallsList"][0]["callingNumber"], "9811111111");
    let packs = client.pack_history("9800000000", "tok", 30, 1, 20).unwrap();
    assert_eq!(
        packs["productSubscriptionHistoryResponse"]["subscriptionHistoryList"][0]["productName"],
        "1GB"
    );
    client.recharge_history("9800000000", "tok").unwrap();
    client.transfer_history("9800000000", "tok").unwrap();

    assert!(nepal_today_plus_days_check("2020-01-01").is_some_and(|d| d > 365));
    assert!(nepal_today_plus_days_check("invalid").is_none());

    summary_mock.assert();
    otp_gen_mock.assert();
    otp_val_mock.assert();
    cdr_mock.assert();
    missed_mock.assert();
    packs_mock.assert();
    recharge_hist_mock.assert();
    transfer_hist_mock.assert();
}

#[test]
fn cdr_details_falls_back_to_v3_activity_when_v2_rejects() {
    let mut server = Server::new();
    let client = Client::with_base_url(&server.url()).unwrap();

    let v2_reject = server
        .mock("POST", "/v2.0/accountmgt/transaction/history/detail")
        .with_status(400)
        .with_body(
            json!({
                "responseHeader": {
                    "responseCode": "ACM2002",
                    "responseDesc": "Meaning unavailable for this response code"
                }
            })
            .to_string(),
        )
        .create();

    let v3_ok = server
        .mock("POST", "/v3.0/accountmgt/transaction/history/detail")
        .match_body(Matcher::PartialJson(json!({
            "transactionDetailRequest": {
                "msisdn": "9800000000",
                "deviceId": "dev-1",
                "subId": "SUB123",
                "action": "TRAN",
                "transactionType": "ACTIVITY",
                "activityCategory": "ALL",
                "timeZone": "Asia/Kathmandu"
            },
            "requestHeader": {
                "action": "CONSENT",
                "deviceId": "dev-1"
            }
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": null},
                "activityResponse": {
                    "recentActivities": {
                        "rows": [
                            {
                                "date": "2026-12-13",
                                "time": "20:27",
                                "title": "Outgoing calls within Ncell network",
                                "category": "VOICE",
                                "direction": "DEBIT",
                                "directionLabel": "9801112233",
                                "amount": {"displayText": "Rs 0.55"}
                            }
                        ]
                    }
                }
            })
            .to_string(),
        )
        .create();

    let response = client
        .cdr_details(
            "9800000000",
            "tok",
            &CdrQuery {
                device_id: "dev-1",
                sub_id: "SUB123",
                days: 7,
                page_offset: 1,
                range: 50,
            },
        )
        .unwrap();
    assert_eq!(
        response["activityResponse"]["recentActivities"]["rows"][0]["category"],
        "VOICE"
    );
    v2_reject.assert();
    v3_ok.assert();
}

#[test]
fn cdr_details_does_not_mask_expired_token_or_otp_errors() {
    for (status, code) in [(401, "LGN2001"), (400, "ACM2010")] {
        let mut server = Server::new();
        let client = Client::with_base_url(&server.url()).unwrap();
        let v2_err = server
            .mock("POST", "/v2.0/accountmgt/transaction/history/detail")
            .with_status(status)
            .with_body(json!({"responseHeader": {"responseCode": code}}).to_string())
            .create();
        let v3_unreached = server
            .mock("POST", "/v3.0/accountmgt/transaction/history/detail")
            .expect(0)
            .create();

        let err = client
            .cdr_details(
                "9800000000",
                "tok",
                &CdrQuery {
                    device_id: "dev-1",
                    sub_id: "SUB123",
                    days: 7,
                    page_offset: 1,
                    range: 50,
                },
            )
            .unwrap_err();
        assert!(matches!(
            err,
            ncell_cli::error::Error::Api {
                code: ref actual, ..
            } if actual == code
        ));
        v2_err.assert();
        v3_unreached.assert();
    }
}
