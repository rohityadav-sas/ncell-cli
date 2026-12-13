use mockito::{Matcher, Server};
use ncell_cli::api::{Client, LOYALTY_CLIENT_ID};
use ncell_cli::error::Error;
use serde_json::json;

#[test]
fn loyalty_encryption_token_refresh_offers_and_burn_flow() {
    let mut ncell = Server::new();
    let mut loyalty = Server::new();
    let client = Client::with_urls(&ncell.url(), &loyalty.url()).unwrap();

    let card_mock = ncell
        .mock("POST", "/v1.0/loyaltymgt/card/details")
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "loyalty": {"loyaltyTier": "Gold", "loyaltyPoints": 450}
            })
            .to_string(),
        )
        .create();

    let enc_mock = ncell
        .mock("POST", "/v1.0/utilitymgt/third-party-encryption")
        .match_body(Matcher::PartialJson(json!({
            "thirdPartyClientRequest": {"clientId": LOYALTY_CLIENT_ID},
            "requestHeader": {"msisdn": "9800000000"}
        })))
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "encryptionResponse": {"msisdn": "ENC_MSISDN_ABC"}
            })
            .to_string(),
        )
        .create();

    let token_mock = loyalty
        .mock("POST", "/oauth2/token")
        .match_header("X-API-KEY", "Loyalty-Platform")
        .match_body("grant_type=msisdn&msisdn=ENC_MSISDN_ABC")
        .with_status(200)
        .with_body(
            json!({
                "access_token": "loy-tok-1",
                "refresh_token": "loy-ref-1",
                "expires_in": 3600
            })
            .to_string(),
        )
        .create();

    let refresh_mock = loyalty
        .mock("POST", "/oauth2/token")
        .match_header("X-API-KEY", "Loyalty-Platform")
        .match_body("grant_type=refresh_token&refresh_token=loy-ref-1")
        .with_status(200)
        .with_body(
            json!({
                "access_token": "loy-tok-2",
                "refresh_token": "loy-ref-2",
                "expires_in": 3600
            })
            .to_string(),
        )
        .create();

    let details_mock = loyalty
        .mock(
            "GET",
            "/manage-account/loyaltyManagement/loyaltyProgramMember/ENC_MSISDN_ABC/loyaltyDetails",
        )
        .match_header("authorization", "Bearer loy-tok-2")
        .with_status(200)
        .with_body(json!({"availablePoints": 450, "tierName": "Gold"}).to_string())
        .create();

    let offers_mock = loyalty
        .mock(
            "GET",
            "/manage-points/loyaltyManagement/loyaltyProgramMember/ENC_MSISDN_ABC/redemptionProducts?start=0&limit=20",
        )
        .with_status(200)
        .with_body(
            json!({
                "redemptionProducts": [{
                    "offerId": 77,
                    "offerName": "1GB Reward",
                    "subOfferTypeName": "Telco",
                    "points": 150
                }]
            })
            .to_string(),
        )
        .create();

    let burn_ok_mock = loyalty
        .mock(
            "POST",
            "/manage-points/loyaltyManagement/loyaltyAccount/ENC_MSISDN_ABC/loyaltyBalance/points/loyaltyBurn",
        )
        .match_body(Matcher::PartialJson(json!({
            "burnType": "Telco",
            "productId": 77,
            "walletId": 1,
            "description": "1GB Reward"
        })))
        .with_status(200)
        .with_body(json!({"status": "SUCCESS"}).to_string())
        .create();

    let history_mock = loyalty
        .mock(
            "GET",
            "/view-transaction/loyaltyManagement/loyaltyProgramMember/history/ENC_MSISDN_ABC?transactionType=ALL&limit=20&start=0",
        )
        .with_status(200)
        .with_body(json!({"transactions": [{"transactionType": "EARN", "points": 50}]}).to_string())
        .create();

    let expiry_mock = loyalty
        .mock(
            "GET",
            "/view-transaction/loyaltyManagement/loyaltyProgramMember/expiryPoints/ENC_MSISDN_ABC?start=0&limit=20&noOfMonths=3",
        )
        .with_status(200)
        .with_body(json!({"expiryPoints": [{"points": 25}]}).to_string())
        .create();

    assert_eq!(
        client.loyalty_card("9800000000", "tok").unwrap()["loyaltyTier"],
        "Gold"
    );
    let encrypted = client.loyalty_encrypt_msisdn("9800000000", "tok").unwrap();
    let sess = client.loyalty_token(&encrypted).unwrap();
    assert!(!sess.is_expired());
    let refreshed = client
        .loyalty_refresh(
            &sess.encrypted_msisdn,
            sess.refresh_token.as_deref().unwrap(),
        )
        .unwrap();
    assert_eq!(refreshed.access_token, "loy-tok-2");
    assert_eq!(
        client.loyalty_details(&refreshed).unwrap()["tierName"],
        "Gold"
    );

    let offers = client.loyalty_offers(&refreshed, None, 0, 20).unwrap();
    let offer = &offers["redemptionProducts"][0];
    client.loyalty_redeem(&refreshed, offer).unwrap();
    client.loyalty_history(&refreshed, "ALL", 0, 20).unwrap();
    client.loyalty_expiring(&refreshed, Some(3), 0, 20).unwrap();

    // SC0008 error on HTTP 200 maps cleanly to Error::Api
    burn_ok_mock.assert();
    let _burn_err_mock = loyalty
        .mock(
            "POST",
            "/manage-points/loyaltyManagement/loyaltyAccount/ENC_MSISDN_ABC/loyaltyBalance/points/loyaltyBurn",
        )
        .with_status(200)
        .with_body(json!({"code": "SC0008", "message": "Insufficient points"}).to_string())
        .create();
    assert!(matches!(
        client.loyalty_redeem(&refreshed, offer),
        Err(Error::Api { ref code, .. }) if code == "SC0008"
    ));

    // Malformed encrypted MSISDN with path traversal characters is rejected
    let mut bad_ncell = Server::new();
    let bad_client = Client::with_urls(&bad_ncell.url(), &loyalty.url()).unwrap();
    let bad_enc = bad_ncell
        .mock("POST", "/v1.0/utilitymgt/third-party-encryption")
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "encryptionResponse": {"msisdn": "../admin"}
            })
            .to_string(),
        )
        .create();
    assert!(matches!(
        bad_client.loyalty_encrypt_msisdn("9800000000", "tok"),
        Err(Error::InvalidResponse)
    ));
    bad_enc.assert();

    card_mock.assert();
    enc_mock.assert();
    token_mock.assert();
    refresh_mock.assert();
    details_mock.assert();
    offers_mock.assert();
    history_mock.assert();
    expiry_mock.assert();
}
