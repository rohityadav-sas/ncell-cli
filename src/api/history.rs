use super::{Client, models::request_header};
use crate::error::{Error, Result};
use chrono::{Duration, FixedOffset, NaiveDateTime, Utc};
use serde_json::{Value, json};

pub const NEPAL_TZ: &str = "Asia/Kathmandu";

fn nepal_offset() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600 + 45 * 60).expect("valid Nepal UTC+05:45 offset")
}

pub struct CdrQuery<'a> {
    pub device_id: &'a str,
    pub sub_id: &'a str,
    pub days: u64,
    pub page_offset: u64,
    pub range: u64,
}

/// Extract `(subscriberId, signatureId)` from `querySubscriberProfileResponse`.
pub fn subscriber_identity(profile: &Value) -> Result<(&str, &str)> {
    let sub_id = profile["subscriberDetail"]["subscriberId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::InvalidResponse)?;
    let sig_id = profile["subscriberDetail"]["signatureId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::InvalidResponse)?;
    Ok((sub_id, sig_id))
}

fn nepal_date_bounds(days: u64) -> Result<(String, String, String, String)> {
    let days = i64::try_from(days.saturating_sub(1))
        .map_err(|_| Error::InvalidInput("Days out of range"))?;
    let today = Utc::now().with_timezone(&nepal_offset()).date_naive();
    let start_date = today - Duration::days(days);
    let from_iso = format!("{start_date}T00:00:00.000Z");
    let to_iso = format!("{today}T23:59:59.000Z");
    Ok((
        start_date.format("%Y-%m-%d").to_string(),
        today.format("%Y-%m-%d").to_string(),
        from_iso,
        to_iso,
    ))
}

impl Client {
    pub fn usage_summary(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        sub_id: &str,
        signature_id: &str,
        days: u64,
    ) -> Result<Value> {
        let (_, _, from, to) = nepal_date_bounds(days)?;
        let mut header = request_header(msisdn, "CONSENT");
        if !device_id.is_empty() {
            header["deviceId"] = device_id.into();
        }
        let mut response = self.post(
            "/v4.0/accountmgt/transaction/history/summary",
            &json!({
                "transactionSummaryRequest": {
                    "msisdn": msisdn,
                    "deviceId": device_id,
                    "subId": sub_id,
                    "action": "TRAN",
                    "dateRange": { "from": from, "to": to },
                    "transactionType": "USAGE",
                    "timeZone": NEPAL_TZ,
                    "signatureId": signature_id,
                },
                "requestHeader": header,
            }),
            Some(token),
        )?;
        response
            .as_object_mut()
            .and_then(|body| body.remove("transactionSummaryResponse"))
            .filter(Value::is_object)
            .ok_or(Error::InvalidResponse)
    }

    pub fn cdr_request_otp(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        sub_id: &str,
    ) -> Result<()> {
        let mut header = request_header(msisdn, "TRANSACTION");
        if !device_id.is_empty() {
            header["deviceId"] = device_id.into();
        }
        let (status, response) = self.post_raw(
            "/v1.0/accountmgt/otp/generate",
            &json!({
                "generateOTPRequest": {
                    "msisdn": msisdn,
                    "deviceId": device_id,
                    "subId": sub_id,
                    "action": "TRAN",
                },
                "requestHeader": header,
            }),
            Some(token),
        )?;
        if !(200..300).contains(&status) {
            return Err(super::client::api_error(status, response));
        }
        Ok(())
    }

    pub fn cdr_validate_otp(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        sub_id: &str,
        otp: &str,
    ) -> Result<Value> {
        let mut header = request_header(msisdn, "TRANSACTION");
        if !device_id.is_empty() {
            header["deviceId"] = device_id.into();
        }
        self.post_accepting(
            "/v1.0/accountmgt/otp/validate",
            &json!({
                "validateOTPRequest": {
                    "msisdn": msisdn,
                    "deviceId": device_id,
                    "subId": sub_id,
                    "action": "TRAN",
                    "otp": super::otp_crypto::encrypt_otp(otp),
                },
                "requestHeader": header,
            }),
            Some(token),
            true,
        )
    }

    pub fn cdr_details(&self, msisdn: &str, token: &str, query: &CdrQuery<'_>) -> Result<Value> {
        let (_, _, from, to) = nepal_date_bounds(query.days)?;
        let mut header = request_header(msisdn, "CONSENT");
        if !query.device_id.is_empty() {
            header["deviceId"] = query.device_id.into();
        }
        let start = query
            .page_offset
            .saturating_sub(1)
            .saturating_mul(query.range)
            .saturating_add(1);
        let v2_result = self.post_accepting(
            "/v2.0/accountmgt/transaction/history/detail",
            &json!({
                "transactionDetailRequest": {
                    "msisdn": msisdn,
                    "deviceId": query.device_id,
                    "subId": query.sub_id,
                    "action": "TRAN",
                    "dateRange": { "from": from, "to": to },
                    "transactionType": "USAGE",
                    "pagination": {
                        "range": query.range,
                        "start": start,
                        "pageOffSet": query.page_offset,
                        "totalRecords": 0,
                        "originalTotalRecords": 0,
                    },
                    "timeZone": NEPAL_TZ,
                },
                "requestHeader": header,
            }),
            Some(token),
            false,
        );
        match v2_result {
            Err(Error::Api { ref code, .. }) if code != "LGN2001" && code != "ACM2010" => {
                let mut v3_header = request_header(msisdn, "CONSENT");
                if !query.device_id.is_empty() {
                    v3_header["deviceId"] = query.device_id.into();
                }
                self.post_accepting(
                    "/v3.0/accountmgt/transaction/history/detail",
                    &json!({
                        "transactionDetailRequest": {
                            "msisdn": msisdn,
                            "deviceId": query.device_id,
                            "subId": query.sub_id,
                            "action": "TRAN",
                            "dateRange": { "from": from, "to": to },
                            "transactionType": "ACTIVITY",
                            "activityCategory": "ALL",
                            "timeZone": NEPAL_TZ,
                        },
                        "requestHeader": v3_header,
                    }),
                    Some(token),
                    true,
                )
            }
            other => other,
        }
    }

    pub fn missed_calls(&self, msisdn: &str, token: &str) -> Result<Value> {
        let mut response = self.post(
            "/v1.0/subscribermgt/missed-calls/details/query",
            &json!({ "requestHeader": request_header(msisdn, "MISSED_CALL") }),
            Some(token),
        )?;
        response
            .as_object_mut()
            .and_then(|body| body.remove("missedCallsDetailResponse"))
            .filter(Value::is_object)
            .ok_or(Error::InvalidResponse)
    }

    pub fn pack_history(
        &self,
        msisdn: &str,
        token: &str,
        days: u64,
        page: u64,
        page_size: u64,
    ) -> Result<Value> {
        let (start_date, end_date, _, _) = nepal_date_bounds(days)?;
        self.post_accepting(
            "/v1.0/billingmgt/subscription/history",
            &json!({
                "productSubscriptionHistoryRequest": {
                    "msisdn": msisdn,
                    "pageNumber": page,
                    "startDate": start_date,
                    "endDate": end_date,
                    "category": null,
                    "pageSize": page_size,
                },
                "msisdn": msisdn,
                "requestHeader": request_header(msisdn, "HISTORY"),
            }),
            Some(token),
            false,
        )
    }

    pub fn recharge_history(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/accountmgt/history/recharge",
            &json!({
                "queryRechargeLogRequest": { "msisdn": msisdn },
                "requestHeader": request_header(msisdn, "RECHARGE_LOG_ACTION"),
            }),
            Some(token),
            false,
        )
    }

    pub fn transfer_history(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/accountmgt/history/balance-transfer",
            &json!({
                "balanceTransferHistoryRequest": { "msisdn": msisdn },
                "requestHeader": request_header(msisdn, "BALANCE_TRANSFER"),
            }),
            Some(token),
            false,
        )
    }
}

pub fn nepal_today_plus_days_check(date_str: &str) -> Option<i64> {
    let reg = NaiveDateTime::parse_from_str(&format!("{date_str} 00:00:00"), "%Y-%m-%d %H:%M:%S")
        .ok()?
        .date();
    let today = Utc::now().with_timezone(&nepal_offset()).date_naive();
    Some((today - reg).num_days())
}
