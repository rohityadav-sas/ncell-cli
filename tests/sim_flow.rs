use mockito::{Matcher, Server};
use ncell_cli::api::{
    Client, DigitalVasDeactivateRequest, PAYG_BLOCK_CODE, SimBlockRequest, UnsubscribeRequest,
};
use serde_json::json;

#[test]
fn sim_services_unsubscribe_and_payg_toggle_flow() {
    let mut server = Server::new();
    let client = Client::with_base_url(&server.url()).unwrap();

    let services_mock = server
        .mock("POST", "/v1.0/billingmgt/vas/subscribedproducts/query")
        .match_body(Matcher::PartialJson(json!({
            "queryAllProductsRequest": {
                "msisdn": "9800000000",
                "deviceId": "dev-1",
                "languageCode": "1"
            }
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "queryAllProductsResponse": {
                    "productList": [
                        {
                            "subscriptionCode": "101",
                            "productName": "Daily Tune",
                            "isDeactivationAllowed": true
                        }
                    ],
                    "digitalVASList": [
                        {
                            "subscriptionCode": "202",
                            "productName": "CloudPack",
                            "vendorId": "v1",
                            "serviceId": "s1",
                            "isDeactivationAllowed": true
                        }
                    ]
                }
            })
            .to_string(),
        )
        .create();

    let services = client
        .subscribed_services("9800000000", "tok", "dev-1")
        .unwrap();
    assert_eq!(services["productList"][0]["subscriptionCode"], "101");
    services_mock.assert();

    let unsub_mock = server
        .mock("POST", "/v1.0/billingmgt/product/unsubscribe")
        .match_body(Matcher::PartialJson(json!({
            "productSubscriptionSummaryRequest": {
                "msisdn": "9800000000",
                "subscriptionCode": "101",
                "productName": "Daily Tune"
            }
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "00", "responseDescDisplay": "BIL1001"},
                "productSubscriptionSummaryResponse": {"status": "SUCCESS"}
            })
            .to_string(),
        )
        .create();
    client
        .unsubscribe_product(
            "9800000000",
            "tok",
            &UnsubscribeRequest {
                device_id: "dev-1",
                subscription_code: "101",
                product_name: "Daily Tune",
                rate_plan: "Standard",
                paid_mode: "prepaid",
            },
        )
        .unwrap();
    unsub_mock.assert();

    let dvas_mock = server
        .mock("POST", "/v1.0/billingmgt/vas/digitalvas/deactivate")
        .match_body(Matcher::PartialJson(json!({
            "deactivateDigitalProductRequest": {
                "subscriptionCode": "202",
                "vendorId": "v1",
                "serviceId": "s1"
            }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "00"}}).to_string())
        .create();
    client
        .deactivate_digital_vas(
            "9800000000",
            "tok",
            &DigitalVasDeactivateRequest {
                device_id: "dev-1",
                subscription_code: "202",
                product_name: "CloudPack",
                vendor_id: "v1",
                service_id: "s1",
                rate_plan: "Standard",
                paid_mode: "prepaid",
            },
        )
        .unwrap();
    dvas_mock.assert();

    // Disable PAYG = subscribe PAYGBLOCK; Enable PAYG = unsubscribe PAYGBLOCK
    let payg_product = json!({
        "responseHeader": {"responseCode": "200"},
        "productMgtQueryResponseObject": [{
            "ncellName": "PAYG Block",
            "techInfo": {
                "subscriptionCode": "5014427",
                "productCode": PAYG_BLOCK_CODE
            },
            "productOfferingPriceList": [{"price": "0.00"}]
        }]
    });
    let product_mock = server
        .mock("POST", "/v1.0/query/product/display")
        .match_body(Matcher::PartialJson(json!({
            "productMgtQueryRequestObject": { "productCode": [PAYG_BLOCK_CODE] }
        })))
        .with_status(200)
        .with_body(payg_product.to_string())
        .expect(2)
        .create();
    let sub_payg_mock = server
        .mock("POST", "/v1.0/billingmgt/product/subscribe")
        .match_body(Matcher::PartialJson(json!({
            "productSubscriptionSummaryRequest": {
                "subscriptionCode": "5014427",
                "productPrice": "0.00"
            }
        })))
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "200", "responseDescDisplay": "BIL1000"}})
                .to_string(),
        )
        .create();
    let unsub_payg_mock = server
        .mock("POST", "/v1.0/billingmgt/product/unsubscribe")
        .match_body(Matcher::PartialJson(json!({
            "productSubscriptionSummaryRequest": {
                "subscriptionCode": "5014427",
                "productName": "PAYG Block",
                "tariffType": "Standard"
            }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .create();

    client
        .set_payg_enabled("9800000000", "tok", "dev-1", false, None)
        .unwrap();
    let profile = json!({
        "subscriberDetail": {"ratePlanName": "Standard"},
        "paymentDetail": {"paidMode": "Prepaid"}
    });
    client
        .set_payg_enabled("9800000000", "tok", "dev-1", true, Some(&profile))
        .unwrap();

    product_mock.assert();
    sub_payg_mock.assert();
    unsub_payg_mock.assert();
}

#[test]
fn sim_block_and_centers_flow() {
    let mut server = Server::new();
    let client = Client::with_base_url(&server.url()).unwrap();

    let sr_mock = server
        .mock("POST", "/v1.0/complaintmgt/trouble-ticket/query-sr-type")
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "srTypeList": [{"srId": "SR-42", "srTypeName": "SIM Block/UnBlock"}]
            })
            .to_string(),
        )
        .create();
    let ticket_mock = server
        .mock("POST", "/v1.0/complaintmgt/trouble-ticket")
        .match_body(Matcher::PartialJson(json!({
            "createTroubleTicketUIRequest": {
                "subsLevel": "PREPAID",
                "srid": "SR-42",
                "serviceTitle": "SIM Block/UnBlock",
                "serviceContent": "Lost phone",
                "documentType": "Citizenship",
                "documentId": "12345",
                "contactPhone1": "9811111111"
            }
        })))
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "200"}, "ticketId": "TT-1"}).to_string(),
        )
        .create();
    let centers_mock = server
        .mock("POST", "/v1.0/locationmgt/find-location")
        .match_body(Matcher::PartialJson(json!({
            "isShareLocation": false
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": null},
                "locationList": [
                    {"locationName": "Ncell Centre Lainchaur", "city": "Kathmandu"}
                ]
            })
            .to_string(),
        )
        .create();

    let sr = client.query_sr_types("9800000000", "tok").unwrap();
    assert_eq!(sr["srTypeList"][0]["srId"], "SR-42");
    let profile = json!({
        "subscriberDetail": {"firstName": "Ram", "lastName": "Thapa", "email": "ram@example.com"},
        "paymentDetail": {"paidMode": "prepaid"}
    });
    let submitted = client
        .submit_sim_block(
            "9800000000",
            "tok",
            &profile,
            "SR-42",
            &SimBlockRequest {
                reason: "Lost phone".into(),
                alt_number: "9811111111".into(),
                document_type: "Citizenship".into(),
                document_id: "12345".into(),
                address: "Kathmandu".into(),
            },
        )
        .unwrap();
    assert_eq!(submitted["ticketId"], "TT-1");
    let locs = client.centers("9800000000", "tok").unwrap();
    assert_eq!(locs["locationList"].as_array().unwrap().len(), 1);

    sr_mock.assert();
    ticket_mock.assert();
    centers_mock.assert();
}
