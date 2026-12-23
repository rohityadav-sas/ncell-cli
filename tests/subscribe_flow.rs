use mockito::{Matcher, Server};
use ncell_cli::{api::Client, error::Error};
use serde_json::{Value, json};

#[test]
fn subscribe_uses_saved_device_and_catalog_metadata_and_never_retries_rejection() {
    let mut server = Server::new();
    let plan = json!({"techInfo":{"subscriptionCode":"5021027"},"ncellName":"FREE 100MB_NcellApp","productOfferingPrice":{"price":"0.00"}});
    let client = Client::with_base_url(&server.url()).unwrap();
    for (reply, success) in [
        (
            json!({"responseHeader":{"responseCode":"07","responseDescDisplay":"PSU2001"},"productSubscriptionSummaryResponse":{"status":"error"}}),
            false,
        ),
        (
            json!({"responseHeader":{"responseCode":"08","responseDescDisplay":"BIL2006","responseDesc":"Duplicate subscription request. Please wait before retrying.","requestId":"captured-request","timestamp":"2026-10-11T22:58:43.995"},"productSubscriptionSummaryResponse":{"product":"5021027","status":"error"}}),
            false,
        ),
        (
            json!({"responseHeader":{"responseCode":"00","responseDescDisplay":"BIL1000"},"productSubscriptionSummaryResponse":{"product":"5021027","status":"success"}}),
            true,
        ),
        (
            json!({"responseHeader":{"responseCode":"200"},"productSubscriptionSummaryResponse":{"status":"success"}}),
            true,
        ),
    ] {
        let request = server.mock("POST", "/v1.0/billingmgt/product/subscribe")
            .match_header("authorization", "Bearer test-token")
            .match_header("user-agent", Matcher::Missing)
            .match_header("connection", Matcher::Missing)
            .match_body(Matcher::PartialJson(json!({
                "productSubscriptionSummaryRequest":{
                    "deviceId":"saved-device", "msisdn":"9812345678", "subscriptionCode":"5021027",
                    "productName":"FREE 100MB_NcellApp", "ncellProductName":"FREE 100MB_NcellApp", "productPrice":"0.00"
                },
                "requestHeader":{"action":"SUBSCRIBE","deviceId":"saved-device","appVersion":"8.4.0.0"}
            })))
            .with_status(if reply["responseHeader"]["responseDescDisplay"] == "BIL2006" { 400 } else { 200 })
            .with_body(reply.to_string()).expect(1).create();
        let result = client.subscribe("9812345678", "test-token", "saved-device", &plan);
        if success {
            assert_eq!(
                result.unwrap()["productSubscriptionSummaryResponse"]["status"],
                "success"
            );
        } else {
            let Err(Error::Api {
                code,
                response,
                status,
            }) = result
            else {
                panic!("Expected API rejection")
            };
            assert_eq!(code, reply["responseHeader"]["responseDescDisplay"]);
            assert_eq!(*response, reply);
            assert_eq!(status, if code == "BIL2006" { 400 } else { 200 });
        }
        request.assert();
    }
    assert!(
        client
            .subscribe("9812345678", "test-token", "saved-device", &Value::Null)
            .is_err()
    );
    assert!(
        client
            .subscribe("9812345678", "test-token", "", &plan)
            .is_err()
    );
}

#[test]
fn billing_success_code_does_not_override_http_errors_or_other_endpoints() {
    let mut server = Server::new();
    let plan = json!({"techInfo":{"subscriptionCode":"5021027"},"ncellName":"Test","productOfferingPrice":{"price":"0.00"}});
    let client = Client::with_base_url(&server.url()).unwrap();
    let response = r#"{"responseHeader":{"responseCode":"00","responseDescDisplay":"BIL1000"},"productSubscriptionSummaryResponse":{"status":"success"}}"#;
    let subscribe = server
        .mock("POST", "/v1.0/billingmgt/product/subscribe")
        .with_status(400)
        .with_body(response)
        .create();
    assert!(
        client
            .subscribe("9812345678", "token", "device", &plan)
            .is_err()
    );
    subscribe.assert();
    let balance = server
        .mock("POST", "/v1.0/accountmgt/balance/query")
        .with_status(200)
        .with_body(response)
        .create();
    assert!(client.balance("9812345678", "token").is_err());
    balance.assert();
}

#[test]
fn shake_offers_subscribe_and_log_match_ncell_api() {
    let mut server = Server::new();
    let client = Client::with_base_url(&server.url()).unwrap();

    let offer = json!({
        "shakeOfferId": "SHK-42",
        "offerTitle": "Surprise 1GB Data",
        "discountedPrice": 0,
        "queryDataPackage": {
            "ncellName": "1GB Shake Data",
            "techInfo": { "subscriptionCode": "5029999", "validity": "1", "validityUom": "Day" },
            "productOfferingPriceList": [{ "price": "25.00" }],
            "productOfferingTerms": [{ "name": "inapp_loyalty" }]
        }
    });

    let fetch = server
        .mock("POST", "/v1.0/query/product/shake-offers")
        .match_header("authorization", "Bearer tok")
        .match_body(Matcher::PartialJson(json!({
            "languageCode": "en",
            "msisdn": "9812345678",
            "requestHeader": { "action": "PROFILE", "msisdn": "9812345678" }
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": { "responseCode": "200" },
                "availableShakeOffers": [offer.clone()]
            })
            .to_string(),
        )
        .expect(1)
        .create();
    let fetched = client.shake_offers("9812345678", "tok").unwrap();
    assert_eq!(fetched["availableShakeOffers"][0]["shakeOfferId"], "SHK-42");
    fetch.assert();

    let sub = server
        .mock("POST", "/v1.0/billingmgt/product/subscribe")
        .match_body(Matcher::PartialJson(json!({
            "productSubscriptionSummaryRequest": {
                "deviceId": "dev-1",
                "msisdn": "9812345678",
                "subscriptionCode": "5029999",
                "productName": "1GB Shake Data",
                "productPrice": "0",
                "medium": "SHAKE",
                "linkId": "00000000000000000",
                "termCode": 1
            }
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": { "responseCode": "00", "responseDescDisplay": "BIL1000" },
                "productSubscriptionSummaryResponse": { "status": "success" }
            })
            .to_string(),
        )
        .expect(1)
        .create();
    let res = client
        .subscribe_shake_offer("9812345678", "tok", "dev-1", &offer)
        .unwrap();
    assert_eq!(
        res["productSubscriptionSummaryResponse"]["status"],
        "success"
    );
    sub.assert();

    let log = server
        .mock("POST", "/v1.0/query/product/log-subscription-shake-offers")
        .match_body(Matcher::PartialJson(json!({
            "purchaseStatus": "PURCHASED",
            "shakeOfferId": "SHK-42",
            "requestHeader": { "action": "PROFILE", "msisdn": "9812345678" }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .expect(1)
        .create();
    client
        .log_shake_offer_subscription("9812345678", "tok", "SHK-42")
        .unwrap();
    log.assert();

    // Deeplink-backed Shake offer (queryDataPackage == null, deeplink 302 -> /product/<code>)
    let dl_offer = json!({
        "shakeOfferId": 12,
        "offerTitle": "FREE 50 SMS",
        "queryDataPackage": null,
        "discountedPrice": null,
        "deeplink": format!("{}/8KC8Ec", server.url())
    });
    let redir = server
        .mock("HEAD", "/8KC8Ec")
        .with_status(302)
        .with_header(
            "location",
            "https://ncellapplication.ncell.com.np/17831575757460.976/product/S5022137P00?id=2521",
        )
        .expect(1)
        .create();
    let display = server
        .mock("POST", "/v1.0/query/product/display")
        .match_body(Matcher::PartialJson(json!({
            "productMgtQueryRequestObject": { "productCode": ["S5022137P00"] },
            "requestHeader": { "action": "SINGLE_PRODUCT" }
        })))
        .with_status(200)
        .with_body(json!({
            "responseHeader": { "responseCode": "200" },
            "productMgtQueryResponseObject": [{
                "ncellName": "FREE 50 SMS",
                "techInfo": { "subscriptionCode": "5022137", "validity": "24", "validityUom": "Hours" },
                "productOfferingPrice": { "price": "0.00" }
            }]
        }).to_string())
        .expect(1)
        .create();
    let dl_sub = server
        .mock("POST", "/v1.0/billingmgt/product/subscribe")
        .match_body(Matcher::PartialJson(json!({
            "productSubscriptionSummaryRequest": {
                "subscriptionCode": "5022137",
                "productName": "FREE 50 SMS",
                "productPrice": "0.00",
                "medium": "LINK",
                "linkId": "17831575757460.976",
                "deeplinkClickId": ""
            }
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": { "responseCode": "00", "responseDescDisplay": "BIL1000" },
                "productSubscriptionSummaryResponse": { "status": "success" }
            })
            .to_string(),
        )
        .expect(1)
        .create();
    let dl_res = client
        .subscribe_shake_offer("9812345678", "tok", "dev-1", &dl_offer)
        .unwrap();
    assert_eq!(
        dl_res["productSubscriptionSummaryResponse"]["status"],
        "success"
    );
    redir.assert();
    display.assert();
    dl_sub.assert();
}
