use mockito::{Matcher, Server};
use ncell_cli::api::Client;
use serde_json::json;

#[test]
fn category_plans_all_fetches_main_categories_and_maps_all_packs_tag_ids() {
    let mut server = Server::new();
    let cats = server
        .mock("POST", "/v1.0/query/category")
        .match_body(Matcher::PartialJson(json!({"roaming": false})))
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "categoryList": [
                    {"id": 56, "name": "BESTOFFERS", "displayName": "Best Offer", "tags": []},
                    {"id": 2, "name": "GSM_DATA", "displayName": "DATA & VOICE", "tags": [
                        {"id": 11, "name": "30 Days & Above"},
                        {"id": 66, "name": "All Packs"}
                    ]},
                    {"id": 1, "name": "GSM_VOICE", "displayName": "VOICE", "tags": [
                        {"id": 61, "name": "All Packs"}
                    ]},
                    {"id": 3, "name": "GSM_SMS", "displayName": "SMS", "tags": [
                        {"id": 50, "name": "All Packs"}
                    ]}
                ]
            })
            .to_string(),
        )
        .expect(1)
        .create();
    let best = server
        .mock("POST", "/v1.0/campaignmgt/campaigns/query/v2")
        .match_body(Matcher::PartialJson(
            json!({"queryCampingDto":{"campaignType":"NA","channel":"sca"}}),
        ))
        .with_body(
            json!({"responseHeader":{"responseCode":"200"},"subscriberEligibleCampaigns":[
                {
                    "offerId":"13",
                    "offerName":"Rs.30=UL Mins Ncell to Ncell-1D",
                    "price":30.0,
                    "resourceValidity":"1 Days",
                    "description":"Price: 30\nValidity: 1 Days",
                    "actions":{"params":[{"name":"optin_store_r_id","value":"5011527"}]}
                }
            ]})
            .to_string(),
        )
        .expect(1)
        .create();
    let data = server
        .mock("POST", "/v1.0/product/category-plans")
        .match_body(Matcher::PartialJson(
            json!({"categoryId": 2, "pageableDto": {"pageNumber": 0, "pageSize": 100}}),
        ))
        .with_body(
            json!({"responseHeader":{"responseCode":"200"},"availablePackages":[
                {"id":"1256","displayInfo":{"displayName":"Combo 289","description":"3 GB Data"}}
            ]})
            .to_string(),
        )
        .expect(1)
        .create();
    let voice = server
        .mock("POST", "/v1.0/product/category-plans")
        .match_body(Matcher::PartialJson(json!({"categoryId": 1})))
        .with_body(
            json!({"responseHeader":{"responseCode":"200"},"availablePackages":[
                {"id":"1256","displayInfo":{"displayName":"Combo 289"}},
                {"id":"856","displayInfo":{"displayName":"Day - Unlimited Call"}}
            ]})
            .to_string(),
        )
        .expect(1)
        .create();
    let sms = server
        .mock("POST", "/v1.0/product/category-plans")
        .match_body(Matcher::PartialJson(json!({"categoryId": 3})))
        .with_body(
            json!({"responseHeader":{"responseCode":"200"},"availablePackages":[
                {"id":"984","displayInfo":{"displayName":"1 Day: 100 All Net SMS"}}
            ]})
            .to_string(),
        )
        .expect(1)
        .create();

    let response = Client::with_base_url(&server.url())
        .unwrap()
        .category_plans_all("9812345678", "test-token", |_, _, _| {})
        .unwrap();
    let packages = response["availablePackages"].as_array().unwrap();
    assert_eq!(packages.len(), 3);
    assert_eq!(packages[0]["id"], "1256");
    assert_eq!(packages[0]["categoryId"], 66);
    assert_eq!(packages[0]["categoryName"], "DATA & VOICE");
    assert_eq!(packages[1]["id"], "856");
    assert_eq!(packages[1]["categoryId"], 61);
    assert_eq!(packages[1]["categoryName"], "VOICE");
    assert_eq!(packages[2]["id"], "984");
    assert_eq!(packages[2]["categoryId"], 50);
    assert_eq!(packages[2]["categoryName"], "SMS");

    assert_eq!(response["bestOffers"].as_array().unwrap().len(), 1);
    for mock in [cats, best, data, voice, sms] {
        mock.assert();
    }
}
