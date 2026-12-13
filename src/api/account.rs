use super::{APP_VERSION, CATEGORY_TTL_SECS, Client, GAME_CLIENT_ID, models::request_header};
use crate::error::{Error, Result};
use serde_json::{Value, json};

impl Client {
    pub fn check_in_url(&self, msisdn: &str, token: &str) -> Result<String> {
        let response = self.post(
            "/v1.0/utilitymgt/third-party-encryption",
            &json!({
                "thirdPartyClientRequest": {"clientId": GAME_CLIENT_ID},
                "requestHeader": {"msisdn": msisdn},
            }),
            Some(token),
        )?;
        let encrypted = required_text(&response["encryptionResponse"]["msisdn"])?;
        // The API already URL-encodes this value; encoding it again breaks authentication.
        if !encrypted
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"%-._~".contains(&b))
        {
            return Err(Error::InvalidResponse);
        }
        Ok(format!(
            "{}?MSISDN={encrypted}",
            super::game_endpoint("index.php")
        ))
    }

    pub fn send_free_sms(
        &self,
        msisdn: &str,
        token: &str,
        destination: &str,
        content: &str,
    ) -> Result<Value> {
        let destination = crate::auth::normalize_number(destination)?;
        if content.trim().is_empty() {
            return Err(Error::InvalidInput("SMS text cannot be empty"));
        }
        let response = self.post(
            "/v1.0/smsmgt/free/sms/send",
            &json!({
                "sendSMSFreeRequest": {
                    "destination": destination, "content": content, "isConfirm": 0,
                },
                "requestHeader": request_header(msisdn, "MY_SERVICES"),
            }),
            Some(token),
        )?;
        if response["sendFreeSMSResponse"]["status"] != "success" {
            return match response["sendFreeSMSResponse"]["statusCode"].as_str() {
                Some("1") => Err(Error::InvalidInput("Insufficient balance for SMS")),
                Some("2") => Err(Error::InvalidInput(
                    "Free SMS is only supported for Ncell numbers",
                )),
                Some("3") => Err(Error::InvalidInput(
                    "Daily free SMS quota exhausted (extra SMS cost NPR 1.28 each)",
                )),
                Some("99") => Err(Error::InvalidInput(
                    "Ncell SMS service failed; try again later",
                )),
                _ => Err(Error::InvalidResponse),
            };
        }
        Ok(response)
    }

    pub fn subscribe(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        plan: &Value,
    ) -> Result<Value> {
        let code = required_text(&plan["techInfo"]["subscriptionCode"])?;
        let name = required_text(&plan["ncellName"])?;
        let price = plan["productOfferingPrice"]["price"]
            .as_str()
            .ok_or(Error::InvalidResponse)?;
        if device_id.is_empty() {
            return Err(Error::InvalidSession);
        }
        let mut header = request_header(msisdn, "SUBSCRIBE");
        header["deviceId"] = device_id.into();
        header["appVersion"] = APP_VERSION.into();
        let (status, response) = self.post_raw(
            "/v1.0/billingmgt/product/subscribe",
            &json!({
                "productSubscriptionSummaryRequest": {
                    "deviceId": device_id, "msisdn": msisdn, "subscriptionCode": code,
                    "productName": name, "productPrice": price, "ncellProductName": name,
                    "medium": "APP", "linkId": "00000000000000000", "termCode": 0,
                    "useCoupon": false, "deeplinkClickId": "",
                },
                "requestHeader": header,
            }),
            Some(token),
        )?;
        // Success is judged here, not in the HTTP layer: Ncell answers
        // subscriptions with BIL1000 instead of the usual code 200.
        // An HTTP error still wins over a success-looking body.
        let subscribed = (200..300).contains(&status)
            && (response["responseHeader"]["responseDescDisplay"] == "BIL1000"
                || response["productSubscriptionSummaryResponse"]["status"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("success")));
        if subscribed {
            Ok(response)
        } else {
            Err(super::client::api_error(status, response))
        }
    }

    pub fn categories(&self, msisdn: &str, token: &str) -> Result<Value> {
        let cache = self.categories_cache.lock().map_err(|_| Error::Storage)?;
        if let Some((created, entry)) = cache.get(msisdn)
            && created.elapsed() < std::time::Duration::from_secs(CATEGORY_TTL_SECS)
        {
            return Ok(entry.clone());
        }
        // Release the mutex before the slow request, then re-lock only to store.
        drop(cache);
        let header = request_header(msisdn, "N/A");
        let response = self.post(
            "/v1.0/product-catalog/tags",
            &json!({"requestHeader": header}),
            Some(token),
        )?;
        if !response["tags"].is_array() {
            return Err(Error::InvalidResponse);
        }
        self.categories_cache
            .lock()
            .map_err(|_| Error::Storage)?
            .insert(
                msisdn.to_owned(),
                (std::time::Instant::now(), response.clone()),
            );
        Ok(response)
    }

    /// Category IDs arrive as numbers from some endpoints and as strings from
    /// others; accept both so a string ID never reports "unknown category".
    fn category_id_matches(value: &Value, category: u64) -> bool {
        value.as_u64().is_some_and(|id| id == category)
            || value
                .as_str()
                .is_some_and(|id| id.parse::<u64>().is_ok_and(|parsed| parsed == category))
    }

    fn parse_category_id(value: &Value) -> Option<u64> {
        value
            .as_u64()
            .or_else(|| value.as_str().and_then(|id| id.parse::<u64>().ok()))
    }

    fn catalog_for_categories(categories: &[Value]) -> Option<&'static str> {
        [
            ("GSM_DATA", "data"),
            ("GSM_VOICE", "voice"),
            ("GSM_SMS", "sms"),
        ]
        .into_iter()
        .find(|(name, _)| categories.iter().any(|c| c["name"] == *name))
        .map(|(_, catalog)| catalog)
    }

    fn search_plans_in_catalog(
        &self,
        msisdn: &str,
        token: &str,
        category: u64,
        catalog: &str,
        keyword: &str,
    ) -> Result<Value> {
        let mut body = json!({
            "msisdn": msisdn,
            "languageCode": "1",
            "tagId": category,
            "sortby": {"name": "price", "isDescending": false},
            "requestHeader": request_header(msisdn, "SHOP"),
        });
        if !keyword.is_empty() {
            body["keyword"] = keyword.into();
        }
        let response = self.post(
            &format!("/v1.0/product/{catalog}-plans"),
            &body,
            Some(token),
        )?;
        if !response["availablePackages"].is_array() {
            return Err(Error::InvalidResponse);
        }
        Ok(response)
    }

    pub fn search_plans(
        &self,
        msisdn: &str,
        token: &str,
        category: u64,
        keyword: &str,
    ) -> Result<Value> {
        let catalog = if category == super::DEFAULT_PLAN_CATEGORY {
            "data"
        } else {
            let tags = self.categories(msisdn, token)?;
            let tags = tags["tags"].as_array().ok_or(Error::InvalidResponse)?;
            let categories = tags
                .iter()
                .find(|t| Self::category_id_matches(&t["id"], category))
                .and_then(|t| t["categories"].as_array())
                .ok_or(Error::InvalidInput("Unknown category ID"))?;
            Self::catalog_for_categories(categories)
                .ok_or(Error::InvalidInput("Unsupported category type"))?
        };
        self.search_plans_in_catalog(msisdn, token, category, catalog, keyword)
    }

    pub fn query_categories(&self, msisdn: &str, token: &str) -> Result<Value> {
        let response = self.post(
            "/v1.0/query/category",
            &json!({
                "requestHeader": request_header(msisdn, "SHOP"),
                "roaming": false,
            }),
            Some(token),
        )?;
        if !response["categoryList"].is_array() {
            return Err(Error::InvalidResponse);
        }
        Ok(response)
    }

    pub fn category_plans(
        &self,
        msisdn: &str,
        token: &str,
        category_id: u64,
        keyword: &str,
    ) -> Result<Value> {
        let response = self.post(
            "/v1.0/product/category-plans",
            &json!({
                "languageCode": "1",
                "keyword": keyword,
                "pageableDto": {"pageNumber": 0, "pageSize": 100},
                "sortby": {"name": "price", "isDescending": false},
                "categoryId": category_id,
                "msisdn": msisdn,
                "requestHeader": request_header(msisdn, "SHOP"),
            }),
            Some(token),
        )?;
        if !response["availablePackages"].is_array() {
            return Err(Error::InvalidResponse);
        }
        Ok(response)
    }

    pub fn best_offers(&self, msisdn: &str, token: &str) -> Result<Value> {
        let response = self.post(
            "/v1.0/campaignmgt/campaigns/query/v2",
            &json!({
                "queryCampingDto": {
                    "campaignStatus": "",
                    "campaignType": "NA",
                    "channel": "sca",
                    "msisdn": msisdn,
                    "sortCriteria": "price",
                    "isDescending": false,
                },
                "requestHeader": request_header(msisdn, "CAMPAIGN"),
            }),
            Some(token),
        )?;
        if !response["subscriberEligibleCampaigns"].is_array() {
            return Err(Error::InvalidResponse);
        }
        Ok(response)
    }

    fn normalize_best_offer(
        campaign: &Value,
        code_to_id: &std::collections::HashMap<String, String>,
    ) -> Value {
        let sub_code = campaign["actions"]["params"]
            .as_array()
            .and_then(|params| {
                params
                    .iter()
                    .find(|p| p["name"] == "optin_store_r_id")
                    .or_else(|| params.first())
                    .and_then(|p| p["value"].as_str())
            })
            .or_else(|| campaign["subscriptionCode"].as_str())
            .unwrap_or("");
        let id = code_to_id
            .get(sub_code)
            .cloned()
            .or_else(|| campaign["offerId"].as_str().map(str::to_owned))
            .or_else(|| campaign["offerId"].as_u64().map(|n| n.to_string()))
            .unwrap_or_default();
        let price = campaign["price"]
            .as_f64()
            .map(|p| format!("{p:.2}"))
            .or_else(|| campaign["price"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let validity = campaign["resourceValidity"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|| {
                let v = campaign["validity"].as_str().unwrap_or("");
                let u = campaign["validityUom"].as_str().unwrap_or("");
                format!("{v} {u}").trim().to_owned()
            });
        let name = campaign["offerName"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| campaign["campaignName"].as_str())
            .unwrap_or("")
            .trim();
        let desc = campaign["description"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| campaign["subscriberOfferMessage"].as_str())
            .unwrap_or("");

        json!({
            "id": id,
            "ncellName": name,
            "categoryName": "Best Offer",
            "displayInfo": {
                "displayName": name,
                "description": desc,
                "offerName": "Best Offer",
            },
            "productOfferingPrice": {
                "price": price,
                "priceUom": "NPR",
            },
            "techInfo": {
                "subscriptionCode": sub_code,
                "validity": validity,
                "validityUom": "",
            },
        })
    }

    /// Fetch Best Offers (`/v1.0/campaignmgt/campaigns/query/v2`) plus every plan
    /// across the main GSM categories (DATA & VOICE, VOICE, SMS) using
    /// `/v1.0/query/category` and `/v1.0/product/category-plans`.
    pub fn category_plans_all<F>(&self, msisdn: &str, token: &str, on_progress: F) -> Result<Value>
    where
        F: Fn(usize, usize, &str) + Sync,
    {
        let categories = self.query_categories(msisdn, token)?;
        let list = categories["categoryList"]
            .as_array()
            .ok_or(Error::InvalidResponse)?;
        let mut seen_cats = std::collections::HashSet::new();
        let mut targets: Vec<(u64, u64, String)> = Vec::new();
        for cat in list {
            let name = cat["name"].as_str().unwrap_or("");
            if !matches!(name, "GSM_DATA" | "GSM_VOICE" | "GSM_SMS") {
                continue;
            }
            let Some(cat_id) = Self::parse_category_id(&cat["id"]) else {
                continue;
            };
            if !seen_cats.insert(cat_id) {
                continue;
            }
            let display_name = cat["displayName"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(name)
                .trim()
                .to_owned();
            let tag_id = cat["tags"]
                .as_array()
                .and_then(|tags| {
                    tags.iter()
                        .find(|t| {
                            t["name"]
                                .as_str()
                                .is_some_and(|n| n.trim().eq_ignore_ascii_case("All Packs"))
                        })
                        .or_else(|| tags.first())
                        .and_then(|t| Self::parse_category_id(&t["id"]))
                })
                .unwrap_or(cat_id);
            targets.push((cat_id, tag_id, display_name));
        }

        let total = targets.len() + 1;
        on_progress(0, total, "");

        let completed = std::sync::atomic::AtomicUsize::new(0);
        type CategoryCatalog = (u64, String, Value);
        let (raw_best_offers, fetched): (Vec<Value>, Result<Vec<CategoryCatalog>>) =
            std::thread::scope(|scope| {
                let on_progress = &on_progress;
                let completed = &completed;
                let best_handle = scope.spawn(move || {
                    let res = self.best_offers(msisdn, token);
                    let done = completed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    on_progress(done, total, "Best Offer");
                    res.ok()
                        .and_then(|v| v["subscriberEligibleCampaigns"].as_array().cloned())
                        .unwrap_or_default()
                });
                let handles = targets
                    .into_iter()
                    .map(|(cat_id, tag_id, display_name)| {
                        scope.spawn(move || {
                            let response = self.category_plans(msisdn, token, cat_id, "");
                            let done =
                                completed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                            on_progress(done, total, &display_name);
                            response.map(|data| (tag_id, display_name, data))
                        })
                    })
                    .collect::<Vec<_>>();
                let best = best_handle.join().unwrap_or_default();
                let plans = handles
                    .into_iter()
                    .map(|handle| handle.join().map_err(|_| Error::Network)?)
                    .collect();
                (best, plans)
            });

        let mut seen_plans = std::collections::HashSet::new();
        let mut code_to_id = std::collections::HashMap::new();
        let mut merged = Vec::new();
        for (tag_id, display_name, data) in fetched? {
            for mut plan in data["availablePackages"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                let key = plan["id"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| plan["id"].to_string());
                if seen_plans.insert(key.clone()) {
                    if let Some(code) = plan["techInfo"]["subscriptionCode"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                    {
                        code_to_id.insert(code.to_owned(), key);
                    }
                    if let Some(obj) = plan.as_object_mut() {
                        obj.insert("categoryId".into(), json!(tag_id));
                        obj.insert("categoryName".into(), json!(display_name));
                    }
                    merged.push(plan);
                }
            }
        }
        let best_offers: Vec<Value> = raw_best_offers
            .iter()
            .map(|c| Self::normalize_best_offer(c, &code_to_id))
            .collect();
        Ok(json!({ "bestOffers": best_offers, "availablePackages": merged }))
    }

    pub fn balance(&self, msisdn: &str, token: &str) -> Result<Value> {
        let response = self.post(
            "/v1.0/accountmgt/balance/query",
            &json!({
                "queryBalanceRequest": { "msisdn": msisdn },
                "requestHeader": request_header(msisdn, "MY_SERVICES"),
            }),
            Some(token),
        )?;
        response_object(response, "queryBalanceResponse")
    }
    pub fn profile(&self, msisdn: &str, token: &str) -> Result<Value> {
        let mut header = request_header(msisdn, "PROFILE");
        header["appVersion"] = APP_VERSION.into();
        let response = self.post(
            "/v1.0/subscriber/profile/query",
            &json!({
                "querySubscriberProfileRequest": {},
                "requestHeader": header,
            }),
            Some(token),
        )?;
        response_object(response, "querySubscriberProfileResponse")
    }
}

fn response_object(mut response: Value, key: &str) -> Result<Value> {
    response
        .as_object_mut()
        .and_then(|body| body.remove(key))
        .filter(Value::is_object)
        .ok_or(Error::InvalidResponse)
}

fn required_text(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::InvalidResponse)
}

#[cfg(test)]
#[path = "../../tests/unit/api_account.rs"]
mod tests;
