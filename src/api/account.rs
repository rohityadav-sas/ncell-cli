use super::{APP_VERSION, Client, GAME_CLIENT_ID, models::request_header};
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
        self.subscribe_with_options(
            msisdn,
            token,
            device_id,
            plan,
            "APP",
            "00000000000000000",
            None,
            0,
            "",
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn subscribe_with_options(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        plan: &Value,
        medium: &str,
        link_id: &str,
        override_price: Option<&str>,
        term_code: u64,
        deeplink_click_id: &str,
    ) -> Result<Value> {
        let code = plan["techInfo"]["subscriptionCode"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| plan["subscriptionCode"].as_str().filter(|s| !s.is_empty()))
            .ok_or(Error::InvalidResponse)?;
        let disp_name = plan["displayInfo"]["displayName"].as_str().or_else(|| {
            plan["displayInfo"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|d| d["displayName"].as_str())
        });
        let name = plan["ncellName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| plan["productName"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| disp_name.filter(|s| !s.is_empty()))
            .ok_or(Error::InvalidResponse)?;
        let owned_price;
        let price = if let Some(p) = override_price.filter(|s| !s.is_empty()) {
            p
        } else if let Some(p) = plan["productOfferingPrice"]["price"].as_str() {
            p
        } else if let Some(p) = plan["productOfferingPriceList"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|o| o["price"].as_str())
        {
            p
        } else if let Some(n) = plan["productOfferingPrice"]["price"].as_f64().or_else(|| {
            plan["productOfferingPriceList"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|o| o["price"].as_f64())
        }) {
            owned_price = format!("{n:.2}");
            &owned_price
        } else {
            return Err(Error::InvalidResponse);
        };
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
                    "medium": medium, "linkId": link_id, "termCode": term_code,
                    "useCoupon": false, "deeplinkClickId": deeplink_click_id,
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

    pub fn shake_offers(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/query/product/shake-offers",
            &json!({
                "languageCode": "en",
                "msisdn": msisdn,
                "requestHeader": request_header(msisdn, "PROFILE"),
            }),
            Some(token),
            true,
        )
    }

    /// Resolves a short Ncell deeplink (e.g. `https://ncellapp.ncell.com.np/8KC8Ec`)
    /// into `(productCode, linkId, deeplinkClickId)`.
    pub fn resolve_product_deeplink(
        &self,
        deeplink_url: &str,
    ) -> Result<Option<(String, String, String)>> {
        let mut current = deeplink_url.trim().to_owned();
        if !current.starts_with("https://") && !current.starts_with("http://") {
            return Ok(None);
        }
        let no_redirect = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|_| Error::Network)?;
        for _ in 0..3 {
            if let Some(parsed) = parse_product_deeplink_path(&current) {
                return Ok(Some(parsed));
            }
            let resp = no_redirect
                .head(&current)
                .send()
                .map_err(|_| Error::Network)?;
            if resp.status().is_redirection()
                && let Some(loc) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
            {
                current = loc.trim().to_owned();
                continue;
            }
            break;
        }
        Ok(parse_product_deeplink_path(&current))
    }

    pub fn subscribe_shake_offer(
        &self,
        msisdn: &str,
        token: &str,
        device_id: &str,
        offer: &Value,
    ) -> Result<Value> {
        let resolved_pkg: Value;
        let mut medium = "SHAKE";
        let mut link_id = "00000000000000000".to_owned();
        let mut click_id = String::new();
        let pkg_ref = offer.get("queryDataPackage").filter(|v| v.is_object());
        let has_code = pkg_ref
            .and_then(|p| p["techInfo"]["subscriptionCode"].as_str())
            .is_some_and(|s| !s.is_empty());
        let pkg = if has_code {
            pkg_ref.expect("checked above")
        } else if let Some(dl) = offer["deeplink"].as_str().filter(|s| !s.trim().is_empty()) {
            let (prod_code, lid, cid) = self
                .resolve_product_deeplink(dl)?
                .ok_or(Error::InvalidResponse)?;
            medium = "LINK";
            if !lid.is_empty() {
                link_id = lid;
            }
            click_id = cid;
            resolved_pkg = self.product_by_code(msisdn, token, &prod_code)?;
            &resolved_pkg
        } else {
            pkg_ref.unwrap_or(offer)
        };
        let override_price = offer["discountedPrice"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_owned())
            .or_else(|| {
                offer["discountedPrice"].as_f64().map(|n| {
                    if n.fract() == 0.0 {
                        format!("{}", n as i64)
                    } else {
                        format!("{n:.2}")
                    }
                })
            });
        let terms = pkg["productOfferingTerms"]
            .as_array()
            .or_else(|| pkg["offeringTerms"].as_array());
        let term_code = u64::from(terms.is_some_and(|list| {
            list.iter().any(|t| {
                t["name"]
                    .as_str()
                    .or_else(|| t.as_str())
                    .is_some_and(|s| s.to_ascii_lowercase().contains("inapp_loyalty"))
            })
        }));
        self.subscribe_with_options(
            msisdn,
            token,
            device_id,
            pkg,
            medium,
            &link_id,
            override_price.as_deref(),
            term_code,
            &click_id,
        )
    }

    pub fn log_shake_offer_subscription(
        &self,
        msisdn: &str,
        token: &str,
        shake_offer_id: &str,
    ) -> Result<Value> {
        self.post_accepting(
            "/v1.0/query/product/log-subscription-shake-offers",
            &json!({
                "purchaseStatus": "PURCHASED",
                "shakeOfferId": shake_offer_id,
                "requestHeader": request_header(msisdn, "PROFILE"),
            }),
            Some(token),
            true,
        )
    }

    fn parse_category_id(value: &Value) -> Option<u64> {
        value
            .as_u64()
            .or_else(|| value.as_str().and_then(|id| id.parse::<u64>().ok()))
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

    /// Seamlessly switch active token between primary and server-linked secondary numbers without OTP.
    pub fn switch_number(
        &self,
        from_msisdn: &str,
        token: &str,
        device_id: &str,
        primary_number: &str,
        to_number: &str,
    ) -> Result<Value> {
        let mut header = request_header(from_msisdn, "PROFILE");
        header["deviceId"] = device_id.into();
        header["appVersion"] = APP_VERSION.into();
        let mut response = self.post_accepting(
            "/v1.0/user/number/change",
            &json!({
                "numberChangeRequest": {
                    "deviceId": device_id,
                    "primaryNumber": primary_number,
                    "fromNumber": from_msisdn,
                    "toNumber": to_number,
                },
                "requestHeader": header,
            }),
            Some(token),
            true,
        )?;
        Ok(response
            .as_object_mut()
            .and_then(|body| body.remove("numberChangeResponse"))
            .filter(Value::is_object)
            .unwrap_or(response))
    }

    pub fn add_supplementary_number(
        &self,
        primary_msisdn: &str,
        token: &str,
        device_id: &str,
        supplementary_num: &str,
    ) -> Result<Value> {
        let supplementary_num = crate::auth::normalize_number(supplementary_num)?;
        self.post_accepting(
            "/v1.0/subscriber/supplementary/number/add",
            &json!({
                "supplementaryNumberRequest": {
                    "msisdn": primary_msisdn,
                    "supplementaryNum": supplementary_num,
                    "deviceId": device_id,
                    "action": "ADD_NEW_SIM",
                },
                "requestHeader": request_header(primary_msisdn, "PROFILE"),
            }),
            Some(token),
            true,
        )
    }

    pub fn delete_supplementary_number(
        &self,
        msisdn: &str,
        token: &str,
        supplementary_num: &str,
    ) -> Result<Value> {
        let supplementary_num = crate::auth::normalize_number(supplementary_num)?;
        self.post_accepting(
            "/v1.0/subscribermgt/supplementary/number/delete",
            &json!({
                "deleteSupplementaryNumberRequest": {
                    "supplementaryNum": supplementary_num,
                },
                "requestHeader": request_header(msisdn, "PROFILE"),
            }),
            Some(token),
            true,
        )
    }

    pub fn edit_account_name(
        &self,
        msisdn: &str,
        token: &str,
        account_name: &str,
    ) -> Result<Value> {
        let name = account_name.trim();
        if name.is_empty() {
            return Err(Error::InvalidInput("Account name cannot be empty"));
        }
        self.post_accepting(
            "/v1.0/subscriber/account-name/update",
            &json!({
                "editAccountNameRequest": {
                    "msisdn": msisdn,
                    "accountName": name,
                },
                "requestHeader": request_header(msisdn, "PROFILE"),
            }),
            Some(token),
            true,
        )
    }

    pub fn logout_remote(&self, token: &str) -> Result<Value> {
        let (_, value) = self.get_raw("/v1.0/external/user/logout", Some(token))?;
        Ok(value)
    }

    pub fn favorites(&self, msisdn: &str, token: &str) -> Result<Value> {
        self.post_accepting(
            "/v1.0/favorite/fetch",
            &json!({
                "msisdn": msisdn,
                "requestHeader": request_header(msisdn, "SHOP"),
            }),
            Some(token),
            true,
        )
    }

    pub fn toggle_favorite(&self, msisdn: &str, token: &str, plan: &Value) -> Result<Value> {
        let sub_code = plan["techInfo"]["subscriptionCode"]
            .as_str()
            .unwrap_or_default();
        let id = plan["id"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| plan["id"].as_u64().map(|n| n.to_string()))
            .unwrap_or_default();
        let name = plan["ncellName"]
            .as_str()
            .or_else(|| plan["displayInfo"]["displayName"].as_str())
            .unwrap_or_default();
        let prod_code = plan["ncellProductCode"]
            .as_str()
            .or_else(|| plan["techInfo"]["productCode"].as_str())
            .unwrap_or_default();
        let category = plan["categoryName"].as_str().unwrap_or("DATA");
        self.post_accepting(
            "/v1.0/favorite/create",
            &json!({
                "favoriteProductDTO": {
                    "msisdn": msisdn,
                    "subscriptionCode": sub_code,
                    "id": id,
                    "ncellName": name,
                    "ncellProductCode": prod_code,
                    "categoryName": category,
                },
                "requestHeader": request_header(msisdn, "SHOP"),
            }),
            Some(token),
            true,
        )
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

fn parse_product_deeplink_path(url: &str) -> Option<(String, String, String)> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let segments: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    let idx = segments
        .iter()
        .position(|s| s.eq_ignore_ascii_case("product"))?;
    let code = segments.get(idx + 1)?.trim();
    if code.is_empty() {
        return None;
    }
    let link_id = if idx > 0 {
        segments[idx - 1].trim().to_owned()
    } else {
        String::new()
    };
    let click_id = parsed
        .query_pairs()
        .find(|(k, _)| k.eq_ignore_ascii_case("deeplinkClickId"))
        .map(|(_, v)| v.trim().to_owned())
        .unwrap_or_default();
    Some((code.to_owned(), link_id, click_id))
}

#[cfg(test)]
#[path = "../../tests/unit/api_account.rs"]
mod tests;
