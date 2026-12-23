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
                "subsNumber": "9800000000",
                "subsLevel": "PREPAID",
                "srid": "SR-42",
                "serviceTitle": "SIM Block/UnBlock",
                "serviceContent": "Lost phone",
                "document_type": "Citizenship",
                "document_id": "12345",
                "contactPhone1": "9811111111",
                "location": {"latitude": "", "longitude": ""}
            },
            "requestHeader": {
                "deviceId": "dev1",
                "deviceModel": "Android"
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

    let sr = client.query_sr_types("9800000000", "tok", "dev1").unwrap();
    assert_eq!(sr["srTypeList"][0]["srId"], "SR-42");
    let profile = json!({
        "subscriberDetail": {"firstName": "Ram", "lastName": "Thapa", "email": "ram@example.com"},
        "paymentDetail": {"paidMode": "prepaid"}
    });
    let submitted = client
        .submit_sim_block(
            "9800000000",
            "tok",
            "dev1",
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

#[test]
fn sim_dnd_and_pin_puk_flow() {
    let mut server = Server::new();
    let client = Client::with_base_url(&server.url()).unwrap();

    let status_mock = server
        .mock("POST", "/v1.0/dvasmgt/query/global-dnd/status")
        .match_body(Matcher::PartialJson(json!({ "msisdn": "9800000000" })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "dndMode": false
            })
            .to_string(),
        )
        .create();
    let add_mock = server
        .mock("POST", "/v1.0/dvasmgt/add/global-dnd")
        .match_body(Matcher::PartialJson(json!({
            "addDNDRequest": {
                "msisdn": "9800000000",
                "operatorId": 2,
                "status": "1",
                "reason": "MSISDN Add to global DND"
            }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .create();
    let del_mock = server
        .mock("POST", "/v1.0/dvasmgt/delete/global-dnd")
        .match_body(Matcher::PartialJson(json!({
            "deleteDNDRequest": { "msisdn": "9800000000" }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .create();
    let instr_mock = server
        .mock("POST", "/v1.0/subscribermgt/pin-puk/instructions-view")
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "PinPukDetailResponse": {
                    "uploadedTitleDetail": {"contentEnglish": "How to change PIN/PUK"},
                    "uploadedInstructionsList": [
                        {"contentEnglish": "Dial **04*OLD_PIN*NEW_PIN*NEW_PIN#"}
                    ]
                }
            })
            .to_string(),
        )
        .create();

    let st = client.dnd_status("9800000000", "tok").unwrap();
    assert_eq!(st["dndMode"], false);
    client.set_dnd_enabled("9800000000", "tok", true).unwrap();
    client.set_dnd_enabled("9800000000", "tok", false).unwrap();
    let ins = client.pin_puk_instructions("9800000000", "tok").unwrap();
    assert_eq!(
        ins["uploadedTitleDetail"]["contentEnglish"],
        "How to change PIN/PUK"
    );

    status_mock.assert();
    add_mock.assert();
    del_mock.assert();
    instr_mock.assert();
}

#[test]
fn secondary_accounts_volte_favorites_tickets_roaming_and_zero_balance_flow() {
    let mut server = Server::new();
    let client = Client::with_base_url(&server.url()).unwrap();

    let switch_mock = server
        .mock("POST", "/v1.0/user/number/change")
        .match_body(Matcher::PartialJson(json!({
            "numberChangeRequest": {
                "deviceId": "dev-1",
                "primaryNumber": "9829493372",
                "fromNumber": "9829493372",
                "toNumber": "9821808283"
            }
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "numberChangeResponse": {
                    "msisdn": "9821808283",
                    "accessToken": "new-tok",
                    "refreshToken": "new-ref"
                }
            })
            .to_string(),
        )
        .create();
    let link_mock = server
        .mock("POST", "/v1.0/subscriber/supplementary/number/add")
        .match_body(Matcher::PartialJson(json!({
            "supplementaryNumberRequest": {
                "msisdn": "9829493372",
                "supplementaryNum": "9821808283",
                "action": "ADD_NEW_SIM"
            }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .create();
    let unlink_mock = server
        .mock("POST", "/v1.0/subscribermgt/supplementary/number/delete")
        .match_body(Matcher::PartialJson(json!({
            "deleteSupplementaryNumberRequest": { "supplementaryNum": "9821808283" }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .create();
    let rename_mock = server
        .mock("POST", "/v1.0/subscriber/account-name/update")
        .match_body(Matcher::PartialJson(json!({
            "editAccountNameRequest": { "msisdn": "9829493372", "accountName": "Rohit" }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .create();
    let volte_mock = server
        .mock("POST", "/v1.0/simtypemgt/volte/eligibility")
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "200"}, "voLteEligible": true}).to_string(),
        )
        .create();
    let fav_mock = server
        .mock("POST", "/v1.0/favorite/fetch")
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "200"}, "favoriteProductList": []})
                .to_string(),
        )
        .create();
    let tickets_mock = server
        .mock("POST", "/v1.0/complaintmgt/trouble-ticket/query-list")
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "200"}, "troubleTicketList": []}).to_string(),
        )
        .create();
    let zb_mock = server
        .mock("POST", "/v1.0/paymentmgt/zero-balance/claim/eligibility")
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "200"}, "eligible": false}).to_string(),
        )
        .create();
    let roam_mock = server
        .mock("POST", "/v1.0/query/countries")
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}, "countryList": [{"countryId": "91", "countryName": "India"}]}).to_string())
        .create();

    let sw = client
        .switch_number("9829493372", "tok", "dev-1", "9829493372", "9821808283")
        .unwrap();
    assert_eq!(sw["accessToken"], "new-tok");
    client
        .add_supplementary_number("9829493372", "tok", "dev-1", "9821808283")
        .unwrap();
    client
        .delete_supplementary_number("9829493372", "tok", "9821808283")
        .unwrap();
    client
        .edit_account_name("9829493372", "tok", "Rohit")
        .unwrap();
    assert_eq!(
        client.volte_eligibility("9829493372", "tok").unwrap()["voLteEligible"],
        true
    );
    client.favorites("9829493372", "tok").unwrap();
    client.trouble_tickets("9829493372", "tok").unwrap();
    client
        .zero_balance_eligibility("9829493372", "tok")
        .unwrap();
    let rc = client
        .roaming_countries("9829493372", "tok", "Education", "PREPAID")
        .unwrap();
    assert_eq!(rc["countryList"][0]["countryName"], "India");

    switch_mock.assert();
    link_mock.assert();
    unlink_mock.assert();
    rename_mock.assert();
    volte_mock.assert();
    fav_mock.assert();
    tickets_mock.assert();
    zb_mock.assert();
    roam_mock.assert();
}
