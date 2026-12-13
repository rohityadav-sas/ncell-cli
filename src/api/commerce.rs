use super::{CATEGORY_TTL_SECS, Client, models::request_header};
use crate::error::{Error, Result};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Generate a numeric payment transaction ID matching Ncell's app format (`'1' + epoch_ms + counter`).
fn payment_transaction_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("1{millis}{seq}")
}

pub struct OnlineGiftRequest<'a> {
    pub device_id: &'a str,
    pub gateway_id: &'a str,
    pub product: &'a Value,
    pub giftee_msisdn: &'a str,
    pub gifter_name: &'a str,
    pub message: Option<&'a str>,
}

impl Client {
    pub fn basic_config(&self, msisdn: &str, token: &str) -> Result<Value> {
        let cache = self.config_cache.lock().map_err(|_| Error::Storage)?;
        if let Some((created, entry)) = cache.get(msisdn)
            && created.elapsed() < std::time::Duration::from_secs(CATEGORY_TTL_SECS)
        {
            return Ok(entry.clone());
        }
        drop(cache);
        let response = self.post(
            "/v1.0/utilitymgt/app-basic-config/view",
            &json!({ "requestHeader": request_header(msisdn, "HOME") }),
            Some(token),
        )?;
        self.config_cache
            .lock()
            .map_err(|_| Error::Storage)?
            .insert(
                msisdn.to_owned(),
                (std::time::Instant::now(), response.clone()),
            );
        Ok(response)
    }

    pub fn loan_options(&self, msisdn: &str, token: &str, loan_type: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/utilitymgt/apps-util/apply-loan/values",
            &json!({
                "requestHeader": request_header(msisdn, "CREDIT_LOAN"),
                "loanType": loan_type,
            }),
            Some(token),
            false,
        )
    }

    pub fn apply_loan(
        &self,
        msisdn: &str,
        token: &str,
        loan_amount: &str,
        loan_category: &str,
    ) -> Result<Value> {
        let is_balance = loan_category.eq_ignore_ascii_case("BALANCE");
        let (path, payload) = if is_balance {
            (
                "/v1.0/accountmgt/apply-loan",
                json!({
                    "creditLoanInfo": {
                        "msisdn": msisdn,
                        "loanAmount": loan_amount,
                        "loanCategory": "BALANCE",
                    },
                    "requestHeader": request_header(msisdn, "CREDIT_LOAN"),
                }),
            )
        } else {
            (
                "/v1.0/accountmgt/apply-loan/resource",
                json!({
                    "resourceLoanInfo": {
                        "msisdn": msisdn,
                        "loanAmount": loan_amount,
                        "loanCategory": loan_category.to_ascii_uppercase(),
                    },
                    "requestHeader": request_header(msisdn, "CREDIT_LOAN"),
                }),
            )
        };
        let (status, response) = self.post_raw(path, &payload, Some(token))?;
        let code = &response["responseHeader"]["responseCode"];
        let desc = &response["responseHeader"]["responseDescDisplay"];
        let ok = (200..300).contains(&status)
            && (code == "200" || code == 200 || code == "00" || desc == "CL1003");
        if ok {
            Ok(response)
        } else {
            Err(super::client::api_error(status, response))
        }
    }

    pub fn balance_transfer(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        receiver: &str,
        amount: &str,
        otp: Option<&str>,
    ) -> Result<Value> {
        let mut header = request_header(msisdn, "BALANCE_TRANSFER");
        if !device_id.is_empty() {
            header["deviceId"] = device_id.into();
        }
        let otp_state = if otp.is_some() {
            "OTP_VALIDATE"
        } else {
            "OTP_GENERATE"
        };
        let encrypted_otp = otp.map(super::otp_crypto::encrypt_otp);
        let response = self.post_accepting(
            "/v1.0/accountmgt/balance-transfer",
            &json!({
                "balanceTransferInfo": {
                    "sender": msisdn,
                    "receiver": receiver,
                    "amount": amount,
                    "deviceId": device_id,
                    "otpDetails": {
                        "otpState": otp_state,
                        "otp": encrypted_otp.as_deref().unwrap_or(""),
                    },
                },
                "requestHeader": header,
            }),
            Some(token),
            false,
        )?;
        if matches!(
            response["responseHeader"]["responseDescDisplay"].as_str(),
            Some("BTF2006" | "OTP2002")
        ) {
            return Err(super::client::api_error(200, response));
        }
        Ok(response)
    }

    pub fn request_balance(
        &self,
        msisdn: &str,
        token: &str,
        request_to: &str,
        amount: &str,
    ) -> Result<Value> {
        self.post_accepting(
            "/v1.0/accountmgt/request-for-balance",
            &json!({
                "balanceRequest": {
                    "requestTo": request_to,
                    "amount": amount,
                },
                "requestHeader": request_header(msisdn, "BALANCE_TRANSFER_REQUEST"),
            }),
            Some(token),
            false,
        )
    }

    pub fn balance_requests(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/accountmgt/request-for-balance/query",
            &json!({ "requestHeader": request_header(msisdn, "BALANCE_TRANSFER_REQUEST") }),
            Some(token),
            false,
        )
    }

    pub fn respond_balance_request(
        &self,
        msisdn: &str,
        token: &str,
        request_id: &str,
        accept: bool,
    ) -> Result<Value> {
        self.post_accepting(
            "/v1.0/accountmgt/request-for-balance/callback",
            &json!({
                "requestForBalanceCallbackInfo": {
                    "requestForBalanceId": request_id,
                    "accept": accept,
                },
                "requestHeader": request_header(msisdn, "BALANCE_TRANSFER"),
            }),
            Some(token),
            false,
        )
    }

    pub fn gift_products(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        gift_type: &str,
        sort_type: Option<&str>,
        sort_by: &str,
    ) -> Result<Value> {
        let mut response = self.post(
            "/v1.0/giftingmgt/query/products",
            &json!({
                "queryProductsRequest": {
                    "msisdn": msisdn,
                    "deviceId": device_id,
                    "type": gift_type,
                    "sortType": sort_type,
                    "sortBy": sort_by,
                },
                "requestHeader": request_header(msisdn, "GIFTING"),
            }),
            Some(token),
        )?;
        response
            .as_object_mut()
            .and_then(|body| body.remove("queryProductsResponse"))
            .filter(Value::is_object)
            .ok_or(Error::InvalidResponse)
    }

    pub fn gift_purchase(
        &self,
        msisdn: &str,
        token: &str,
        product_id: &str,
        giftee_msisdn: &str,
        gifter_name: &str,
        message: Option<&str>,
    ) -> Result<Value> {
        let mut req = json!({
            "productId": product_id,
            "gifterMsisdn": msisdn,
            "gifteeMsisdn": giftee_msisdn,
            "gifterName": gifter_name,
        });
        if let Some(msg) = message.filter(|m| !m.trim().is_empty()) {
            req["message"] = msg.trim().into();
        }
        self.post_accepting(
            "/v1.0/giftingmgt/gift/purchase",
            &json!({
                "giftPurchaseRequest": req,
                "requestHeader": request_header(msisdn, "GIFTING"),
            }),
            Some(token),
            false,
        )
    }

    pub fn gift_history(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        history_type: &str,
        sort_type: &str,
        sort_by: &str,
    ) -> Result<Value> {
        let mut response = self.post(
            "/v1.0/giftingmgt/query/gift/history",
            &json!({
                "queryGiftHistoryRequest": {
                    "msisdn": msisdn,
                    "deviceId": device_id,
                    "type": history_type,
                    "sortType": sort_type,
                    "sortBy": sort_by,
                    "filterBy": null,
                },
                "requestHeader": request_header(msisdn, "GIFTING"),
            }),
            Some(token),
        )?;
        response
            .as_object_mut()
            .and_then(|body| body.remove("queryGiftHistoryResponse"))
            .filter(Value::is_object)
            .ok_or(Error::InvalidResponse)
    }

    pub fn gift_vouchers(&self, msisdn: &str, token: &str, device_id: &str) -> Result<Value> {
        let response = self.post_accepting(
            "/v1.0/giftingmgt/query/received/vouchers",
            &json!({
                "queryReceivedVouchersRequest": {
                    "msisdn": msisdn,
                    "deviceId": device_id,
                },
                "requestHeader": request_header(msisdn, "GIFTING"),
            }),
            Some(token),
            false,
        )?;
        Ok(response
            .get("queryReceivedVouchersResponse")
            .cloned()
            .unwrap_or(response))
    }

    pub fn activate_voucher(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        voucher_code: &str,
    ) -> Result<Value> {
        self.post_accepting(
            "/v1.0/giftingmgt/voucher/activate",
            &json!({
                "voucherActivateRequest": {
                    "msisdn": msisdn,
                    "deviceId": device_id,
                    "voucherCode": voucher_code,
                },
                "requestHeader": request_header(msisdn, "GIFTING"),
            }),
            Some(token),
            false,
        )
    }

    pub fn recharge_rates(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/paymentmgt/admin/recharge/query-rates",
            &json!({ "requestHeader": request_header(msisdn, "RECHARGE_RATES_ACTION") }),
            Some(token),
            false,
        )
    }

    pub fn recharge_quick_amounts(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post(
            "/v1.0/offermgt/recharge-quick-amount",
            &json!({ "requestHeader": request_header(msisdn, "RECHARGE_RATES_ACTION") }),
            Some(token),
        )
    }

    pub fn payment_gateways(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/paymentmgt/payment-gateway-details",
            &json!({ "requestHeader": request_header(msisdn, "LINK_ACCOUNT_ACTION") }),
            Some(token),
            true,
        )
    }

    pub fn manual_recharge(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        target_msisdn: &str,
        pin: &str,
    ) -> Result<Value> {
        let mut header = request_header(msisdn, "MANUAL_RECHARGE");
        if !device_id.is_empty() {
            header["deviceId"] = device_id.into();
        }
        self.post_accepting(
            "/v1.0/accountmgt/manual-recharge",
            &json!({
                "manualRechargeInfo": {
                    "msisdn": target_msisdn,
                    "deviceId": device_id,
                    "cardPinNumber": pin,
                    "rechargeMode": "PIN",
                },
                "requestHeader": header,
            }),
            Some(token),
            false,
        )
    }

    pub fn initiate_online_recharge(
        &self,
        msisdn: &str,
        token: &str,
        gateway_id: &str,
        amount: &str,
        target_msisdn: &str,
    ) -> Result<Value> {
        let tx_id = payment_transaction_id();
        self.post_accepting(
            "/v1.0/paymentmgt/online-payment/initiate",
            &json!({
                "transactionId": tx_id,
                "paymentGatewayIdentifier": gateway_id,
                "rechargeTo": target_msisdn,
                "description": format!("Recharge Action for {target_msisdn}"),
                "amount": amount,
                "requestHeader": request_header(msisdn, "ONLINE_PAYMENT_INITIATE"),
            }),
            Some(token),
            true,
        )
    }

    pub fn initiate_online_gift(
        &self,
        msisdn: &str,
        token: &str,
        req: &OnlineGiftRequest<'_>,
    ) -> Result<Value> {
        let tx_id = payment_transaction_id();
        let product_id = req.product["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(Error::InvalidResponse)?;
        let product_name = req.product["name"].as_str().unwrap_or("Gift Pack");
        let total_price = req.product["totalPrice"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| req.product["price"].as_str())
            .unwrap_or("0");
        let mut gift_info = json!({
            "transactionId": tx_id,
            "msisdn": msisdn,
            "productId": product_id,
            "productName": product_name,
            "gifteeMsisdn": req.giftee_msisdn,
            "gifterName": req.gifter_name,
            "deviceId": req.device_id,
        });
        if let Some(msg) = req.message.filter(|m| !m.trim().is_empty()) {
            gift_info["message"] = msg.trim().into();
        }
        self.post_accepting(
            "/v1.0/paymentmgt/online-payment/initiate",
            &json!({
                "transactionId": tx_id,
                "paymentGatewayIdentifier": req.gateway_id,
                "subscriptionCode": "35",
                "msisdn": msisdn,
                "amount": total_price,
                "offer": {
                    "amount": total_price,
                    "description": format!("{product_name} for {}", req.giftee_msisdn),
                    "productName": format!("{product_name} for {}", req.giftee_msisdn),
                },
                "giftInfo": gift_info,
                "requestHeader": request_header(msisdn, "ONLINE_PAYMENT_INITIATE"),
            }),
            Some(token),
            true,
        )
    }
}

pub fn config_str<'a>(config: &'a Value, key: &str) -> Option<&'a str> {
    config["configList"]
        .as_array()?
        .iter()
        .find(|item| item["configKey"].as_str() == Some(key))
        .and_then(|item| item["configValue"].as_str())
}
