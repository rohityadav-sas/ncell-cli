use super::{APP_VERSION, Client, models::request_header};
use crate::error::{Error, Result};
use chrono::{FixedOffset, Utc};
use serde_json::{Value, json};

pub const PAYG_BLOCK_CODE: &str = "PAYGBLOCK";

#[derive(Clone, Debug)]
pub struct SimBlockRequest {
    pub reason: String,
    pub alt_number: String,
    pub document_type: String,
    pub document_id: String,
    pub address: String,
}

#[derive(Clone, Copy, Debug)]
pub struct UnsubscribeRequest<'a> {
    pub device_id: &'a str,
    pub subscription_code: &'a str,
    pub product_name: &'a str,
    pub rate_plan: &'a str,
    pub paid_mode: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub struct DigitalVasDeactivateRequest<'a> {
    pub device_id: &'a str,
    pub subscription_code: &'a str,
    pub product_name: &'a str,
    pub vendor_id: &'a str,
    pub service_id: &'a str,
    pub rate_plan: &'a str,
    pub paid_mode: &'a str,
}

impl Client {
    pub fn subscribed_services(&self, msisdn: &str, token: &str, device_id: &str) -> Result<Value> {
        let mut header = request_header(msisdn, "MY_SERVICES");
        if !device_id.is_empty() {
            header["deviceId"] = device_id.into();
        }
        let mut response = self.post(
            "/v1.0/billingmgt/vas/subscribedproducts/query",
            &json!({
                "queryAllProductsRequest": {
                    "deviceId": device_id,
                    "msisdn": msisdn,
                    "languageCode": "1",
                },
                "requestHeader": header,
            }),
            Some(token),
        )?;
        response
            .as_object_mut()
            .and_then(|body| body.remove("queryAllProductsResponse"))
            .filter(Value::is_object)
            .ok_or(Error::InvalidResponse)
    }

    pub fn product_by_code(&self, msisdn: &str, token: &str, code: &str) -> Result<Value> {
        let mut response = self.post(
            "/v1.0/query/product/display",
            &json!({
                "productMgtQueryRequestObject": { "productCode": [code] },
                "requestHeader": request_header(msisdn, "SINGLE_PRODUCT"),
            }),
            Some(token),
        )?;
        let list = response
            .get_mut("productMgtQueryResponseObject")
            .and_then(Value::as_array_mut)
            .ok_or(Error::InvalidResponse)?;
        if list.is_empty() {
            return Err(Error::InvalidResponse);
        }
        let mut product = list.remove(0);
        // Normalize productOfferingPriceList[0] into productOfferingPrice so subscribe() works seamlessly.
        if product["productOfferingPrice"].is_null()
            && let Some(first_price) = product["productOfferingPriceList"]
                .as_array()
                .and_then(|items| items.first())
                .cloned()
        {
            product["productOfferingPrice"] = first_price;
        }
        Ok(product)
    }

    pub fn unsubscribe_product(
        &self,
        msisdn: &str,
        token: &str,
        req: &UnsubscribeRequest<'_>,
    ) -> Result<Value> {
        if req.device_id.is_empty() {
            return Err(Error::InvalidSession);
        }
        let mut header = request_header(msisdn, "MY_SERVICES");
        header["deviceId"] = req.device_id.into();
        header["appVersion"] = APP_VERSION.into();
        let (status, response) = self.post_raw(
            "/v1.0/billingmgt/product/unsubscribe",
            &json!({
                "productSubscriptionSummaryRequest": {
                    "deviceId": req.device_id,
                    "msisdn": msisdn,
                    "subscriptionCode": req.subscription_code,
                    "productName": req.product_name,
                    "languageCode": "en",
                    "medium": "APP",
                    "linkId": "00000000000000000",
                    "serviceType": if req.paid_mode.is_empty() { "prepaid" } else { req.paid_mode },
                    "tariffType": req.rate_plan,
                },
                "requestHeader": header,
            }),
            Some(token),
        )?;
        let desc_display = &response["responseHeader"]["responseDescDisplay"];
        let resp_code = &response["responseHeader"]["responseCode"];
        let ok = (200..300).contains(&status)
            && (desc_display == "BIL1001"
                || resp_code == "200"
                || resp_code == 200
                || resp_code == "00"
                || response["productSubscriptionSummaryResponse"]["status"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("success")));
        if ok {
            Ok(response)
        } else {
            Err(super::client::api_error(status, response))
        }
    }

    pub fn deactivate_digital_vas(
        &self,
        msisdn: &str,
        token: &str,
        req: &DigitalVasDeactivateRequest<'_>,
    ) -> Result<Value> {
        if req.device_id.is_empty() {
            return Err(Error::InvalidSession);
        }
        let mut header = request_header(msisdn, "MY_SERVICES");
        header["deviceId"] = req.device_id.into();
        header["appVersion"] = APP_VERSION.into();
        self.post_accepting(
            "/v1.0/billingmgt/vas/digitalvas/deactivate",
            &json!({
                "deactivateDigitalProductRequest": {
                    "deviceId": req.device_id,
                    "msisdn": msisdn,
                    "subscriptionCode": req.subscription_code,
                    "productName": req.product_name,
                    "languageCode": "en",
                    "medium": "APP",
                    "linkId": "00000000000000000",
                    "serviceType": if req.paid_mode.is_empty() { "prepaid" } else { req.paid_mode },
                    "tariffType": req.rate_plan,
                    "vendorId": req.vendor_id,
                    "serviceId": req.service_id,
                },
                "requestHeader": header,
            }),
            Some(token),
            false,
        )
    }

    pub fn set_payg_enabled(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        enable_payg: bool,
        profile: Option<&Value>,
    ) -> Result<Value> {
        let product = self.product_by_code(msisdn, token, PAYG_BLOCK_CODE)?;
        if enable_payg {
            let code = product["techInfo"]["subscriptionCode"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(Error::InvalidResponse)?;
            let name = product["ncellName"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(Error::InvalidResponse)?;
            let owned;
            let prof = match profile {
                Some(p) => p,
                None => {
                    owned = self.profile(msisdn, token)?;
                    &owned
                }
            };
            let rate_plan = prof["subscriberDetail"]["ratePlanName"]
                .as_str()
                .unwrap_or_default();
            let paid_mode = prof["paymentDetail"]["paidMode"]
                .as_str()
                .unwrap_or("prepaid");
            self.unsubscribe_product(
                msisdn,
                token,
                &UnsubscribeRequest {
                    device_id,
                    subscription_code: code,
                    product_name: name,
                    rate_plan,
                    paid_mode,
                },
            )
        } else {
            self.subscribe(msisdn, token, device_id, &product)
        }
    }

    pub fn query_sr_types(&self, msisdn: &str, token: &str, device_id: &str) -> Result<Value> {
        let mut header = request_header(msisdn, "TROUBLE_TICKETS");
        if !device_id.is_empty() {
            header["deviceId"] = device_id.into();
        }
        header["deviceModel"] = "Android".into();
        header["networkType"] = "WIFI".into();
        header["appVersion"] = APP_VERSION.into();
        self.post_accepting(
            "/v1.0/complaintmgt/trouble-ticket/query-sr-type",
            &json!({
                "querySRTypesRequest": {},
                "requestHeader": header,
            }),
            Some(token),
            false,
        )
    }

    pub fn submit_sim_block(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        profile: &Value,
        sr_type_id: &str,
        params: &SimBlockRequest,
    ) -> Result<Value> {
        let first = profile["subscriberDetail"]["firstName"]
            .as_str()
            .unwrap_or_default()
            .trim();
        let last = profile["subscriberDetail"]["lastName"]
            .as_str()
            .unwrap_or_default()
            .trim();
        let contact_person = format!("{first} {last}").trim().to_owned();
        let email = profile["subscriberDetail"]["email"]
            .as_str()
            .unwrap_or_default();
        let subs_level = profile["paymentDetail"]["paidMode"]
            .as_str()
            .unwrap_or("prepaid")
            .to_ascii_lowercase();
        let paid_level = if subs_level.contains("post") {
            "POSTPAID"
        } else {
            "PREPAID"
        };
        let mut header = request_header(msisdn, "TROUBLE_TICKETS");
        if !device_id.is_empty() {
            header["deviceId"] = device_id.into();
        }
        header["deviceModel"] = "Android".into();
        header["networkType"] = "WIFI".into();
        header["appVersion"] = APP_VERSION.into();
        if let Some(rp) = profile["subscriberDetail"]["ratePlanName"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            header["ratePlanName"] = rp.into();
        }
        if let Some(rp_id) = profile["subscriberDetail"]["ratePlanId"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            header["ratePlanId"] = rp_id.into();
        }
        let now_ts = Utc::now()
            .with_timezone(&FixedOffset::east_opt(5 * 3600 + 45 * 60).expect("valid NPT offset"))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let subs_name = if contact_person.is_empty() {
            msisdn
        } else {
            &contact_person
        };
        self.post_accepting(
            "/v1.0/complaintmgt/trouble-ticket",
            &json!({
                "createTroubleTicketUIRequest": {
                    "subsNumber": msisdn,
                    "subsName": subs_name,
                    "subsLevel": paid_level,
                    "contactPerson": subs_name,
                    "contactPhone1": params.alt_number,
                    "address": params.address,
                    "email": email,
                    "problemSinceDate": now_ts,
                    "serviceTitle": "SIM Block/UnBlock",
                    "acceptTime": now_ts,
                    "serviceContent": params.reason,
                    "remark": params.reason,
                    "expectFeedbackTime": now_ts,
                    "contactNo": params.alt_number,
                    "location": { "latitude": "", "longitude": "" },
                    "srid": sr_type_id,
                    "document_type": params.document_type,
                    "document_id": params.document_id,
                },
                "requestHeader": header,
            }),
            Some(token),
            false,
        )
    }

    pub fn centers(&self, msisdn: &str, token: &str) -> Result<Value> {
        let response = self.post_accepting(
            "/v1.0/locationmgt/find-location",
            &json!({
                "isShareLocation": false,
                "userLocation": { "latitude": "", "longitude": "" },
                "requestHeader": request_header(msisdn, "ONBOARDING"),
            }),
            Some(token),
            true,
        )?;
        if !response["locationList"].is_array() {
            return Err(Error::InvalidResponse);
        }
        Ok(response)
    }

    pub fn dnd_status(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/dvasmgt/query/global-dnd/status",
            &json!({
                "msisdn": msisdn,
                "requestHeader": request_header(msisdn, "DVAS"),
            }),
            Some(token),
            true,
        )
    }

    pub fn set_dnd_enabled(&self, msisdn: &str, token: &str, enable: bool) -> Result<Value> {
        if enable {
            self.post_accepting(
                "/v1.0/dvasmgt/add/global-dnd",
                &json!({
                    "addDNDRequest": {
                        "msisdn": msisdn,
                        "operatorId": 2,
                        "status": "1",
                        "reason": "MSISDN Add to global DND",
                    },
                    "requestHeader": request_header(msisdn, "DVAS"),
                }),
                Some(token),
                true,
            )
        } else {
            self.post_accepting(
                "/v1.0/dvasmgt/delete/global-dnd",
                &json!({
                    "deleteDNDRequest": { "msisdn": msisdn },
                    "requestHeader": request_header(msisdn, "DVAS"),
                }),
                Some(token),
                true,
            )
        }
    }

    pub fn pin_puk_instructions(&self, msisdn: &str, token: &str) -> Result<Value> {
        let mut response = self.post_accepting(
            "/v1.0/subscribermgt/pin-puk/instructions-view",
            &json!({
                "requestHeader": request_header(msisdn, "PINPUK_INSTRUCTIONS"),
            }),
            Some(token),
            true,
        )?;
        Ok(response
            .as_object_mut()
            .and_then(|body| body.remove("PinPukDetailResponse"))
            .filter(Value::is_object)
            .unwrap_or(response))
    }

    pub fn volte_eligibility(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/simtypemgt/volte/eligibility",
            &json!({
                "volteEligibilityRequest": { "msisdn": msisdn },
                "requestHeader": request_header(msisdn, "VOLTE"),
            }),
            Some(token),
            true,
        )
    }

    pub fn trouble_tickets(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/complaintmgt/trouble-ticket/query-list",
            &json!({
                "queryListTroubleTicketRequest": { "subsNumber": msisdn },
                "requestHeader": request_header(msisdn, "TROUBLE_TICKETS"),
            }),
            Some(token),
            true,
        )
    }

    pub fn zero_balance_eligibility(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/paymentmgt/zero-balance/claim/eligibility",
            &json!({
                "requestHeader": request_header(msisdn, "ZERO_BALANCE_CLAIM_ELIGIBILITY"),
            }),
            Some(token),
            true,
        )
    }

    pub fn claim_zero_balance(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/paymentmgt/zero-balance/claim",
            &json!({
                "action": "CLAIM",
                "requestHeader": request_header(msisdn, "CLAIM_ZERO_BALANCE_RESOURCE"),
            }),
            Some(token),
            true,
        )
    }

    pub fn roaming_countries(
        &self,
        msisdn: &str,
        token: &str,
        rate_plan: &str,
        paid_mode: &str,
    ) -> Result<Value> {
        self.post_accepting(
            "/v1.0/query/countries",
            &json!({
                "countryListRequest": {
                    "ratePlan": rate_plan,
                    "paidMode": if paid_mode.is_empty() { "PREPAID" } else { paid_mode },
                },
                "requestHeader": request_header(msisdn, "SHOP"),
            }),
            Some(token),
            true,
        )
    }

    pub fn roaming_rates(
        &self,
        msisdn: &str,
        token: &str,
        country_id: &str,
        is_prepaid: bool,
    ) -> Result<Value> {
        self.post_accepting(
            "/v1.0/query/product/tariff-roaming-country",
            &json!({
                "countryId": country_id,
                "isPrepaid": is_prepaid,
                "requestHeader": request_header(msisdn, "ROAMING"),
            }),
            Some(token),
            true,
        )
    }
}
