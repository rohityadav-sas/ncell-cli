use mockito::{Matcher, Server};
use ncell_cli::api::{Client, OnlineGiftRequest, config_str};
use serde_json::json;

#[test]
fn saapati_transfer_gift_and_recharge_flows() {
    let mut server = Server::new();
    let client = Client::with_base_url(&server.url()).unwrap();

    // Basic config cached across repeated calls
    let cfg_mock = server
        .mock("POST", "/v1.0/utilitymgt/app-basic-config/view")
        .with_status(200)
        .with_body(
            json!({
                "responseHeader": {"responseCode": "200"},
                "configList": [{"configKey": "loaneligibledate", "configValue": "90"}]
            })
            .to_string(),
        )
        .expect(1)
        .create();
    let cfg1 = client.basic_config("9800000000", "tok").unwrap();
    let cfg2 = client.basic_config("9800000000", "tok").unwrap();
    assert_eq!(config_str(&cfg1, "loaneligibledate"), Some("90"));
    assert_eq!(config_str(&cfg2, "missing"), None);
    cfg_mock.assert();

    // Saapati options & both apply endpoints ("00" accepted)
    let loan_opts_mock = server
        .mock("POST", "/v1.0/utilitymgt/apps-util/apply-loan/values")
        .match_body(Matcher::PartialJson(json!({"loanType": "BALANCE"})))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}, "loanValues": [{"id": "1", "loanAmount": "40"}]}).to_string())
        .create();
    let bal_loan_mock = server
        .mock("POST", "/v1.0/accountmgt/apply-loan")
        .match_body(Matcher::PartialJson(json!({
            "creditLoanInfo": {"loanAmount": "40", "loanCategory": "BALANCE"}
        })))
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "00", "responseDescDisplay": "CL1003"}})
                .to_string(),
        )
        .create();
    let res_loan_mock = server
        .mock("POST", "/v1.0/accountmgt/apply-loan/resource")
        .match_body(Matcher::PartialJson(json!({
            "resourceLoanInfo": {"loanAmount": "100", "loanCategory": "DATA"}
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "00"}}).to_string())
        .create();
    assert_eq!(
        client.loan_options("9800000000", "tok", "BALANCE").unwrap()["loanValues"][0]["loanAmount"],
        "40"
    );
    client
        .apply_loan("9800000000", "tok", "40", "BALANCE")
        .unwrap();
    client
        .apply_loan("9800000000", "tok", "100", "data")
        .unwrap();
    loan_opts_mock.assert();
    bal_loan_mock.assert();
    res_loan_mock.assert();

    // Balance transfer & Credit Me
    let bt_gen_mock = server
        .mock("POST", "/v1.0/accountmgt/balance-transfer")
        .match_body(Matcher::PartialJson(json!({
            "balanceTransferInfo": {
                "receiver": "9811111111",
                "amount": "50",
                "otpDetails": {"otpState": "OTP_GENERATE", "otp": ""}
            }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .create();
    let bt_val_mock = server
        .mock("POST", "/v1.0/accountmgt/balance-transfer")
        .match_body(Matcher::PartialJson(json!({
            "balanceTransferInfo": {
                "otpDetails": {"otpState": "OTP_VALIDATE", "otp": "DtzsVX07zqrilNE7mf/rKw=="}
            }
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "00"}}).to_string())
        .create();
    let bt_bad_otp_mock = server
        .mock("POST", "/v1.0/accountmgt/balance-transfer")
        .match_body(Matcher::PartialJson(json!({
            "balanceTransferInfo": {
                "otpDetails": {"otpState": "OTP_VALIDATE", "otp": "E6M91v5S7A/3zJGu1O1pGw=="}
            }
        })))
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "00", "responseDescDisplay": "BTF2006"}})
                .to_string(),
        )
        .create();
    let req_bal_mock = server
        .mock("POST", "/v1.0/accountmgt/request-for-balance")
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .create();
    let reqs_mock = server
        .mock("POST", "/v1.0/accountmgt/request-for-balance/query")
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "200"}, "requestForBalanceList": []})
                .to_string(),
        )
        .create();
    let cb_mock = server
        .mock("POST", "/v1.0/accountmgt/request-for-balance/callback")
        .match_body(Matcher::PartialJson(json!({
            "requestForBalanceCallbackInfo": {"requestForBalanceId": "REQ1", "accept": true}
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}}).to_string())
        .create();
    client
        .balance_transfer("9800000000", "tok", "dev-1", "9811111111", "50", None)
        .unwrap();
    client
        .balance_transfer(
            "9800000000",
            "tok",
            "dev-1",
            "9811111111",
            "50",
            Some("123456"),
        )
        .unwrap();
    let err = client
        .balance_transfer(
            "9800000000",
            "tok",
            "dev-1",
            "9811111111",
            "50",
            Some("654321"),
        )
        .unwrap_err();
    assert!(matches!(err, ncell_cli::error::Error::Api { ref code, .. } if code == "BTF2006"));
    client
        .request_balance("9800000000", "tok", "9811111111", "50")
        .unwrap();
    client.balance_requests("9800000000", "tok").unwrap();
    client
        .respond_balance_request("9800000000", "tok", "REQ1", true)
        .unwrap();
    bt_gen_mock.assert();
    bt_val_mock.assert();
    bt_bad_otp_mock.assert();
    req_bal_mock.assert();
    reqs_mock.assert();
    cb_mock.assert();

    // Gift a pack + vouchers + recharge
    let gift_prods_mock = server
        .mock("POST", "/v1.0/giftingmgt/query/products")
        .with_status(200)
        .with_body(json!({
            "responseHeader": {"responseCode": "200"},
            "queryProductsResponse": {"products": [{"id": "G1", "name": "1GB Gift", "totalPrice": "30"}]}
        }).to_string())
        .create();
    let gift_buy_mock = server
        .mock("POST", "/v1.0/giftingmgt/gift/purchase")
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "00"}}).to_string())
        .create();
    let gift_hist_mock = server
        .mock("POST", "/v1.0/giftingmgt/query/gift/history")
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}, "queryGiftHistoryResponse": {"giftHistoryList": []}}).to_string())
        .create();
    let vouchers_mock = server
        .mock("POST", "/v1.0/giftingmgt/query/received/vouchers")
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "200"}, "queryReceivedVouchersResponse": {"voucherList": []}}).to_string())
        .create();
    let activate_mock = server
        .mock("POST", "/v1.0/giftingmgt/voucher/activate")
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "00"}}).to_string())
        .create();
    let rates_mock = server
        .mock("POST", "/v1.0/paymentmgt/admin/recharge/query-rates")
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "00"}, "minAmount": "10"}).to_string())
        .create();
    let quick_mock = server
        .mock("POST", "/v1.0/offermgt/recharge-quick-amount")
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": "200"}, "quickAmountList": [50, 100]})
                .to_string(),
        )
        .create();
    // Gateway details returns null responseCode
    let gw_mock = server
        .mock("POST", "/v1.0/paymentmgt/payment-gateway-details")
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": null}, "paymentGatewayList": [{"paymentGatewayIdentifier": "ESEWA", "gatewayName": "eSewa"}]}).to_string())
        .create();
    let pin_mock = server
        .mock("POST", "/v1.0/accountmgt/manual-recharge")
        .match_body(Matcher::PartialJson(json!({
            "manualRechargeInfo": {"cardPinNumber": "1234567890123456", "rechargeMode": "PIN"}
        })))
        .with_status(200)
        .with_body(json!({"responseHeader": {"responseCode": "00"}}).to_string())
        .create();
    let online_mock = server
        .mock("POST", "/v1.0/paymentmgt/online-payment/initiate")
        .match_body(Matcher::Regex(r#""transactionId":"1[0-9]{12,}""#.into()))
        .match_body(Matcher::Regex(r#""description":"[^"]+""#.into()))
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": null}, "paymentUrl": "https://pay.example"})
                .to_string(),
        )
        .expect(1)
        .create();
    let online_recharge_mock = server
        .mock("POST", "/v1.0/paymentmgt/online-payment/initiate")
        .match_body(Matcher::PartialJson(json!({
            "paymentGatewayIdentifier": "ESEWA",
            "rechargeTo": "9800000000",
            "description": "Recharge Action for 9800000000",
            "amount": "100",
        })))
        .match_request(|request| {
            let body: serde_json::Value = serde_json::from_slice(request.body().unwrap()).unwrap();
            body["subscriptionCode"].is_null()
                && body["offer"].is_null()
                && body["msisdn"].is_null()
                && body["transactionId"]
                    .as_str()
                    .is_some_and(|tx| tx.starts_with('1') && tx.bytes().all(|b| b.is_ascii_digit()))
        })
        .with_status(200)
        .with_body(
            json!({"responseHeader": {"responseCode": null}, "paymentUrl": "https://pay.example"})
                .to_string(),
        )
        .expect(1)
        .create();

    let prods = client
        .gift_products("9800000000", "tok", "dev-1", "ALL", None, "PRICE")
        .unwrap();
    client
        .gift_purchase(
            "9800000000",
            "tok",
            "G1",
            "9811111111",
            "Sender",
            Some("Hi"),
        )
        .unwrap();
    client
        .initiate_online_gift(
            "9800000000",
            "tok",
            &OnlineGiftRequest {
                device_id: "dev-1",
                gateway_id: "ESEWA",
                product: &prods["products"][0],
                giftee_msisdn: "9811111111",
                gifter_name: "Sender",
                message: None,
            },
        )
        .unwrap();
    client
        .gift_history("9800000000", "tok", "dev-1", "SENT", "DESC", "DATE")
        .unwrap();
    client.gift_vouchers("9800000000", "tok", "dev-1").unwrap();
    client
        .activate_voucher("9800000000", "tok", "dev-1", "VOUCH1")
        .unwrap();
    client.recharge_rates("9800000000", "tok").unwrap();
    client.recharge_quick_amounts("9800000000", "tok").unwrap();
    client.payment_gateways("9800000000", "tok").unwrap();
    client
        .manual_recharge(
            "9800000000",
            "tok",
            "dev-1",
            "9800000000",
            "1234567890123456",
        )
        .unwrap();
    let online = client
        .initiate_online_recharge("9800000000", "tok", "ESEWA", "100", "9800000000")
        .unwrap();
    assert_eq!(online["paymentUrl"], "https://pay.example");

    gift_prods_mock.assert();
    gift_buy_mock.assert();
    gift_hist_mock.assert();
    vouchers_mock.assert();
    activate_mock.assert();
    rates_mock.assert();
    quick_mock.assert();
    gw_mock.assert();
    pin_mock.assert();
    online_mock.assert();
    online_recharge_mock.assert();
}
