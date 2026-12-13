use super::{Client, LOYALTY_CLIENT_ID, models::request_header};
use crate::error::{Error, Result};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

const LOYALTY_API_KEY: &str = "Loyalty-Platform";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoyaltySession {
    pub encrypted_msisdn: String,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at_unix: u64,
}

impl LoyaltySession {
    pub fn is_expired(&self) -> bool {
        unix_now() + 30 >= self.expires_at_unix
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn extract_encrypted_msisdn(response: &Value) -> Result<&str> {
    let encrypted = response["encryptionResponse"]["msisdn"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::InvalidResponse)?;
    if encrypted.contains("..")
        || !encrypted
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"%-._~".contains(&b))
    {
        return Err(Error::InvalidResponse);
    }
    Ok(encrypted)
}

impl Client {
    pub fn loyalty_card(&self, msisdn: &str, token: &str) -> Result<Value> {
        let mut response = self.post(
            "/v1.0/loyaltymgt/card/details",
            &json!({ "requestHeader": request_header(msisdn, "HOME") }),
            Some(token),
        )?;
        response
            .as_object_mut()
            .and_then(|body| body.remove("loyalty"))
            .filter(Value::is_object)
            .ok_or(Error::InvalidResponse)
    }

    pub fn loyalty_encrypt_msisdn(&self, msisdn: &str, token: &str) -> Result<String> {
        let response = self.post(
            "/v1.0/utilitymgt/third-party-encryption",
            &json!({
                "thirdPartyClientRequest": { "clientId": LOYALTY_CLIENT_ID },
                "requestHeader": { "msisdn": msisdn },
            }),
            Some(token),
        )?;
        Ok(extract_encrypted_msisdn(&response)?.to_owned())
    }

    pub fn loyalty_token(&self, encrypted_msisdn: &str) -> Result<LoyaltySession> {
        let form = format!("grant_type=msisdn&msisdn={encrypted_msisdn}");
        self.fetch_loyalty_token(encrypted_msisdn, &form)
    }

    pub fn loyalty_refresh(
        &self,
        encrypted_msisdn: &str,
        refresh_token: &str,
    ) -> Result<LoyaltySession> {
        let form = format!("grant_type=refresh_token&refresh_token={refresh_token}");
        self.fetch_loyalty_token(encrypted_msisdn, &form)
    }

    fn fetch_loyalty_token(&self, encrypted_msisdn: &str, form: &str) -> Result<LoyaltySession> {
        let url = self.loyalty_url("/oauth2/token");
        let (status, value) = self.external_json(
            Method::POST,
            &url,
            None,
            &[("X-API-KEY", LOYALTY_API_KEY)],
            Some(form),
            None,
        )?;
        if !(200..300).contains(&status) {
            return Err(super::client::api_error(status, value));
        }
        let access_token = value["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(Error::InvalidResponse)?
            .to_owned();
        let refresh_token = value["refresh_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let expires_in = value["expires_in"].as_u64().unwrap_or(300);
        Ok(LoyaltySession {
            encrypted_msisdn: encrypted_msisdn.to_owned(),
            access_token,
            refresh_token,
            expires_at_unix: unix_now().saturating_add(expires_in),
        })
    }

    fn loyalty_get(&self, path: &str, token: &str, headers: &[(&str, &str)]) -> Result<Value> {
        let url = self.loyalty_url(path);
        let (status, value) =
            self.external_json(Method::GET, &url, Some(token), headers, None, None)?;
        check_loyalty_response(status, value)
    }

    pub fn loyalty_details(&self, session: &LoyaltySession) -> Result<Value> {
        let corr = trace_id();
        self.loyalty_get(
            &format!(
                "/manage-account/loyaltyManagement/loyaltyProgramMember/{}/loyaltyDetails",
                session.encrypted_msisdn
            ),
            &session.access_token,
            &[
                ("channel", "MobileApp"),
                ("X-LANGUAGE", "EN"),
                ("X-CORRELATION-ID", &corr),
            ],
        )
    }

    pub fn loyalty_offers(
        &self,
        session: &LoyaltySession,
        offer_type: Option<u64>,
        start: u64,
        limit: u64,
    ) -> Result<Value> {
        let corr = trace_id();
        let mut qs = format!("start={start}&limit={limit}");
        if let Some(kind) = offer_type {
            qs.push_str(&format!("&offerType={kind}"));
        }
        self.loyalty_get(
            &format!(
                "/manage-points/loyaltyManagement/loyaltyProgramMember/{}/redemptionProducts?{qs}",
                session.encrypted_msisdn
            ),
            &session.access_token,
            &[
                ("channel", "MobileApp"),
                ("X-LANGUAGE", "EN"),
                ("X-CORRELATION-ID", &corr),
                ("Content-Type", "application/json"),
            ],
        )
    }

    pub fn loyalty_redeem(&self, session: &LoyaltySession, offer: &Value) -> Result<Value> {
        let offer_id = offer["offerId"].as_u64().ok_or(Error::InvalidResponse)?;
        let burn_type = offer["subOfferTypeName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| offer["offerTypeName"].as_str())
            .unwrap_or_default();
        let description = offer["offerName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| offer["offerDescription"].as_str())
            .unwrap_or("Telco offer redemption");
        let url = self.loyalty_url(&format!(
            "/manage-points/loyaltyManagement/loyaltyAccount/{}/loyaltyBalance/points/loyaltyBurn",
            session.encrypted_msisdn
        ));
        let body = json!({
            "burnType": burn_type,
            "productId": offer_id,
            "walletId": 1,
            "description": description,
        });
        let trace = trace_id();
        let (status, value) = self.external_json(
            Method::POST,
            &url,
            Some(&session.access_token),
            &[
                ("channel", "MobileApp"),
                ("X-LANGUAGE", "en"),
                ("X-Trace-Id", &trace),
                ("CREATE-USER", "admin"),
                ("entityId", "1"),
            ],
            None,
            Some(&body),
        )?;
        let code = value["code"].as_str().unwrap_or_default();
        if matches!(code, "SC0007" | "SC0008") {
            return Err(Error::Api {
                status: if status == 200 { 400 } else { status },
                code: code.to_owned(),
                response: Box::new(value),
            });
        }
        check_loyalty_response(status, value)
    }

    pub fn loyalty_history(
        &self,
        session: &LoyaltySession,
        transaction_type: &str,
        start: u64,
        limit: u64,
    ) -> Result<Value> {
        let trace = trace_id();
        self.loyalty_get(
            &format!(
                "/view-transaction/loyaltyManagement/loyaltyProgramMember/history/{}?transactionType={transaction_type}&limit={limit}&start={start}",
                session.encrypted_msisdn
            ),
            &session.access_token,
            &[
                ("channel", "MobileApp"),
                ("X-LANGUAGE", "EN"),
                ("X-Trace-Id", &trace),
                ("entityId", "201"),
            ],
        )
    }

    pub fn loyalty_expiring(
        &self,
        session: &LoyaltySession,
        months: Option<u64>,
        start: u64,
        limit: u64,
    ) -> Result<Value> {
        let trace = trace_id();
        let mut qs = format!("start={start}&limit={limit}");
        if let Some(m) = months {
            qs.push_str(&format!("&noOfMonths={m}"));
        }
        self.loyalty_get(
            &format!(
                "/view-transaction/loyaltyManagement/loyaltyProgramMember/expiryPoints/{}?{qs}",
                session.encrypted_msisdn
            ),
            &session.access_token,
            &[
                ("channel", "MobileApp"),
                ("X-LANGUAGE", "EN"),
                ("X-Trace-Id", &trace),
                ("entityId", "201"),
            ],
        )
    }
}

fn trace_id() -> String {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string()
}

fn check_loyalty_response(status: u16, value: Value) -> Result<Value> {
    if !(200..300).contains(&status) {
        let code = value["code"]
            .as_str()
            .filter(|s| s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric()))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("HTTP{status}"));
        return Err(Error::Api {
            status,
            code,
            response: Box::new(value),
        });
    }
    Ok(value)
}
