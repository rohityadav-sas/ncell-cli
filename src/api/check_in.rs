use crate::error::{Error, Result};
use reqwest::blocking::{Client, multipart::Form};
use scraper::{Html, Selector};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) const WEB_UA: &str = "Mozilla/5.0 (Linux; Android 11; M2003J15SC Build/RP1A.200720.011; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/158.0.8127.92 Mobile Safari/537.36";

#[derive(Clone, Debug)]
pub(super) struct AttestChallenge {
    pub(super) seed: String,
    pub(super) difficulty: usize,
}

const DEFAULT_LINK_WAIT_SECS: u64 = 15;

#[derive(Clone, Debug)]
struct LinkChallenge {
    rewarded: bool,
    min_wait_seconds: Option<u64>,
}

struct BootstrapState {
    csrf: String,
    tokens: Option<u64>,
    costs: HashMap<String, u64>,
    sign_key: String,
    attest: Option<AttestChallenge>,
    link_tasks: HashMap<u64, LinkChallenge>,
}

pub(super) fn web_client() -> Result<Client> {
    Client::builder()
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(90))
        .user_agent(WEB_UA)
        .build()
        .map_err(Error::from_http)
}

fn extract_initial_state(html: &str) -> Option<Value> {
    let marker = "window.__INITIAL_STATE__";
    let start = html.find(marker)?;
    let rest = &html[start + marker.len()..];
    let eq = rest.find('=')?;
    let after_eq = rest[eq + 1..].trim_start();
    let mut stream = serde_json::Deserializer::from_str(after_eq).into_iter::<Value>();
    stream.next()?.ok()
}

fn parse_attest(value: &Value) -> (String, Option<AttestChallenge>) {
    let attested = value["attested"].as_bool().unwrap_or(false);
    let sign_key = if attested {
        value["signKey"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
            .to_owned()
    } else {
        String::new()
    };
    let challenge = value["seed"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|seed| AttestChallenge {
            seed: seed.to_owned(),
            difficulty: value["difficulty"].as_u64().unwrap_or(3) as usize,
        });
    (sign_key, challenge)
}

fn parse_wait_seconds(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
}

fn parse_link_tasks(state: &Value) -> HashMap<u64, LinkChallenge> {
    let mut map = HashMap::new();
    for item in state["challenges"].as_array().into_iter().flatten() {
        if item["category"].as_str() == Some("link")
            && let Some(id) = item["id"]
                .as_u64()
                .or_else(|| item["id"].as_str().and_then(|s| s.parse().ok()))
        {
            let rewarded = item["rewarded"] == 1 || item["rewarded"] == true;
            let min_wait_seconds = parse_wait_seconds(&item["min_wait_seconds"]);
            map.insert(
                id,
                LinkChallenge {
                    rewarded,
                    min_wait_seconds,
                },
            );
        }
    }
    map
}

fn bootstrap(web: &Client, url: &str) -> Result<BootstrapState> {
    let page = web.get(url).send().map_err(Error::from_http)?;
    if !page.status().is_success() {
        return Err(Error::CheckIn {
            message: "Check-in website rejected the request".into(),
            status: page.status().as_u16(),
            response: Box::new(Value::Null),
        });
    }
    let html = page.text().map_err(Error::from_http)?;
    if let Some(state) = extract_initial_state(&html) {
        let csrf = state["csrfToken"]
            .as_str()
            .filter(|t| !t.is_empty())
            .unwrap_or_default()
            .to_owned();
        let (sign_key, attest) = parse_attest(&state["attest"]);
        let tokens = state["stats"]["game_tokens"]
            .as_u64()
            .or_else(|| token_balance(&Html::parse_document(&html)));
        let costs = parse_costs(&state["costs"]);
        let link_tasks = parse_link_tasks(&state);
        return Ok(BootstrapState {
            csrf,
            tokens,
            costs,
            sign_key,
            attest,
            link_tasks,
        });
    }

    let document = Html::parse_document(&html);
    static SELECTOR: std::sync::LazyLock<Selector> =
        std::sync::LazyLock::new(|| Selector::parse("input[name=csrf_token]").unwrap());
    let csrf = document
        .select(&SELECTOR)
        .next()
        .and_then(|input| input.value().attr("value"))
        .filter(|token| !token.is_empty())
        .unwrap_or_default()
        .to_owned();
    Ok(BootstrapState {
        csrf,
        tokens: token_balance(&document),
        costs: HashMap::new(),
        sign_key: String::new(),
        attest: None,
        link_tasks: HashMap::new(),
    })
}

fn parse_costs(value: &Value) -> HashMap<String, u64> {
    let mut map = HashMap::new();
    if let Some(obj) = value.as_object() {
        for (key, val) in obj {
            if let Some(cost) = val
                .as_u64()
                .or_else(|| val.as_str().and_then(|s| s.trim().parse().ok()))
            {
                map.insert(key.clone(), cost);
            }
        }
    }
    map
}

fn token_balance(document: &Html) -> Option<u64> {
    static SELECTOR: std::sync::LazyLock<Selector> =
        std::sync::LazyLock::new(|| Selector::parse("#hud-token-val, #tokens-display").unwrap());
    document
        .select(&SELECTOR)
        .next()?
        .text()
        .collect::<String>()
        .trim()
        .replace(',', "")
        .parse()
        .ok()
}

fn resolve_attest_endpoint(bootstrap_url: &str) -> String {
    reqwest::Url::parse(bootstrap_url)
        .and_then(|base| base.join("api/attest.php"))
        .map(String::from)
        .unwrap_or_else(|_| super::game_endpoint("api/attest.php"))
}

pub struct GameSession {
    pub(super) web: Client,
    pub(super) csrf: String,
    pub tokens: Option<u64>,
    pub(super) costs: HashMap<String, u64>,
    pub(super) sign_key: RefCell<String>,
    pub(super) attest: RefCell<Option<AttestChallenge>>,
    pub(super) attest_endpoint: String,
    link_tasks: HashMap<u64, LinkChallenge>,
}

impl GameSession {
    pub fn game_cost(&self, key: &str) -> u64 {
        self.costs.get(key).copied().unwrap_or(match key {
            "runner" => super::game_runner::DEFAULT_RUNNER_COST,
            _ => super::GAME_TOKEN_COST,
        })
    }

    pub fn runner_cost(&self) -> u64 {
        self.game_cost("runner")
    }

    pub fn new(url: &str) -> Result<Self> {
        let game = Self::open(url)?;
        require_csrf(&game.csrf)?;
        Ok(game)
    }

    /// Open a session for status or rankings; read-only requests do not require CSRF.
    pub fn open(url: &str) -> Result<Self> {
        let web = web_client()?;
        let state = bootstrap(&web, url)?;
        Ok(Self {
            web,
            csrf: state.csrf,
            tokens: state.tokens,
            costs: state.costs,
            sign_key: RefCell::new(state.sign_key),
            attest: RefCell::new(state.attest),
            attest_endpoint: resolve_attest_endpoint(url),
            link_tasks: state.link_tasks,
        })
    }

    pub(super) fn ensure_attested(&self) -> Result<String> {
        if !self.sign_key.borrow().is_empty() {
            return Ok(self.sign_key.borrow().clone());
        }
        let challenge = self.attest.borrow().clone().ok_or(Error::InvalidInput(
            "Check-in page did not provide an attestation challenge",
        ))?;
        let (nonce, proof) =
            super::game_crypto::solve_challenge(&challenge.seed, &self.csrf, challenge.difficulty)?;
        let form = Form::new()
            .text("csrf_token", self.csrf.clone())
            .text("nonce", nonce)
            .text("proof", proof);
        let response = self
            .web
            .post(&self.attest_endpoint)
            .header("X-Requested-With", "XMLHttpRequest")
            .multipart(form)
            .send()
            .map_err(Error::from_http)?;
        let (status, data) = game_json(response, "Game website")?;
        if (200..300).contains(&status)
            && data["success"] == true
            && let Some(key) = data["sign_key"].as_str().filter(|s| !s.is_empty())
        {
            *self.sign_key.borrow_mut() = key.to_owned();
            return Ok(key.to_owned());
        }
        if data["challenge"].is_object() {
            let (_, next) = parse_attest(&data["challenge"]);
            if next.is_some() {
                *self.attest.borrow_mut() = next;
            }
        }
        Err(Error::CheckIn {
            message: clean_message(
                data["error"]
                    .as_str()
                    .or_else(|| data["message"].as_str())
                    .unwrap_or("Client verification failed"),
            ),
            status,
            response: Box::new(data),
        })
    }

    pub(super) fn api_get(&self, endpoint: &str, service: &str) -> Result<(u16, Value)> {
        let response = self
            .web
            .get(endpoint)
            .header("X-Requested-With", "XMLHttpRequest")
            .header("Accept", "application/json")
            .send()
            .map_err(Error::from_http)?;
        game_json(response, service)
    }

    pub(super) fn api_post(
        &self,
        endpoint: &str,
        fields: &[(&str, &str)],
        service: &str,
    ) -> Result<(u16, Value)> {
        self.api_post_inner(endpoint, fields, service, false)
    }

    fn api_post_inner(
        &self,
        endpoint: &str,
        fields: &[(&str, &str)],
        service: &str,
        retried: bool,
    ) -> Result<(u16, Value)> {
        let key = self.ensure_attested()?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .to_string();
        let nonce = super::game_crypto::random_nonce();

        let mut form = Form::new().text("csrf_token", self.csrf.clone());
        let mut all_fields = Vec::with_capacity(fields.len() + 1);
        all_fields.push(("csrf_token".to_owned(), self.csrf.clone()));
        for &(k, v) in fields {
            form = form.text(k.to_owned(), v.to_owned());
            all_fields.push((k.to_owned(), v.to_owned()));
        }

        let body_hash = super::game_crypto::canonical_body_hash(&all_fields);
        let sig_input = format!("{}:{ts}:{nonce}:{body_hash}", self.csrf);
        let sig = super::game_crypto::hmac_sha256_hex(key.as_bytes(), sig_input.as_bytes());

        let response = self
            .web
            .post(endpoint)
            .header("X-Requested-With", "XMLHttpRequest")
            .header("X-CSRF-Token", &self.csrf)
            .header("X-Req-Ts", &ts)
            .header("X-Req-Nonce", &nonce)
            .header("X-Req-Sig", &sig)
            .multipart(form)
            .send()
            .map_err(Error::from_http)?;

        let (status, data) = game_json(response, service)?;
        if !retried
            && data["success"] == false
            && data["code"] == "ATTESTATION_REQUIRED"
            && data["challenge"].is_object()
        {
            let (_, next) = parse_attest(&data["challenge"]);
            if next.is_some() {
                self.sign_key.borrow_mut().clear();
                *self.attest.borrow_mut() = next;
                return self.api_post_inner(endpoint, fields, service, true);
            }
        }
        Ok((status, data))
    }

    pub fn tasks(&self) -> Result<Value> {
        self.tasks_at(&super::game_endpoint("api/challenge_status.php"))
    }

    fn tasks_at(&self, endpoint: &str) -> Result<Value> {
        let (status, data) = self.api_get(endpoint, "Game website")?;
        decode_json(status, data, false)
    }

    pub fn ranks(&self) -> Result<Value> {
        super::game_ranks::fetch(self)
    }

    pub fn claim(
        &mut self,
        activities: &[u64],
        mut on_task: impl FnMut(&Value),
        mut on_wait: impl FnMut(u64, Duration) -> Result<()>,
    ) -> Result<Value> {
        require_csrf(&self.csrf)?;
        self.claim_at(
            activities,
            &super::game_endpoint("api"),
            &mut on_task,
            &mut on_wait,
        )
    }

    fn claim_at(
        &mut self,
        activities: &[u64],
        base: &str,
        on_task: &mut impl FnMut(&Value),
        on_wait: &mut impl FnMut(u64, Duration) -> Result<()>,
    ) -> Result<Value> {
        if activities.is_empty() {
            let (status, data) =
                self.api_post(&format!("{base}/checkin.php"), &[], "Game website")?;
            let result = match decode_json(status, data, false) {
                Err(Error::CheckIn { response, .. }) if already_checked_in(&response) => {
                    Ok(*response)
                }
                result => result,
            }?;
            if !already_checked_in(&result) {
                self.tokens = result["data"]["game_tokens"].as_u64();
            }
            return Ok(result);
        }

        let endpoint = format!("{base}/record_activity.php");
        let mut results = Vec::with_capacity(activities.len());
        for &id in activities {
            let id_str = id.to_string();
            let response = self.claim_activity(&endpoint, id, &id_str, on_wait)?;
            if !already_claimed(&response) {
                self.tokens = response["new_token_balance"]
                    .as_u64()
                    .or_else(|| response["stats"]["game_tokens"].as_u64());
            }
            if (response["success"] == true || already_claimed(&response))
                && let Some(link) = self.link_tasks.get_mut(&id)
            {
                link.rewarded = true;
            }
            let item = serde_json::json!({"id": id, "response": response});
            on_task(&item);
            results.push(item);
        }
        Ok(results.into())
    }

    fn claim_activity(
        &self,
        endpoint: &str,
        id: u64,
        id_str: &str,
        on_wait: &mut impl FnMut(u64, Duration) -> Result<()>,
    ) -> Result<Value> {
        if let Some(link) = self.link_tasks.get(&id)
            && !link.rewarded
        {
            let (status, data) = self.api_post(
                endpoint,
                &[("action", "start_link"), ("activity_id", id_str)],
                "Game website",
            )?;
            let start_data = match decode_json(status, data, false) {
                Ok(response) => response,
                Err(Error::CheckIn { response, .. }) => return Ok(*response),
                Err(error) => return Err(error),
            };
            let wait_secs = parse_wait_seconds(&start_data["min_wait_seconds"])
                .or(link.min_wait_seconds)
                .unwrap_or(DEFAULT_LINK_WAIT_SECS);
            if wait_secs > 0 {
                on_wait(id, Duration::from_secs(wait_secs))?;
            }
        }

        let (status, data) = self.api_post(
            endpoint,
            &[("action", "claim"), ("activity_id", id_str)],
            "Game website",
        )?;
        match decode_json(status, data, false) {
            Ok(response) => Ok(response),
            Err(Error::CheckIn { response, .. }) => Ok(*response),
            Err(error) => Err(error),
        }
    }

    pub fn spin(&self) -> Result<Value> {
        require_csrf(&self.csrf)?;
        self.spin_at(&super::game_endpoint("api/spin_play.php"))
    }

    fn spin_at(&self, endpoint: &str) -> Result<Value> {
        let (status, data) = self.api_post(endpoint, &[], "Game website")?;
        decode_json(status, data, true)
    }

    pub fn scratch(&self) -> Result<Value> {
        require_csrf(&self.csrf)?;
        self.scratch_at(&super::game_endpoint("api/scratch_play.php"))
    }

    fn scratch_at(&self, endpoint: &str) -> Result<Value> {
        let (status, data) = self.api_post(endpoint, &[], "Game website")?;
        decode_json(status, data, true)
    }
}

pub(super) fn require_csrf(csrf: &str) -> Result<()> {
    if csrf.is_empty() {
        Err(Error::InvalidInput(
            "Check-in page did not provide a CSRF token",
        ))
    } else {
        Ok(())
    }
}

pub fn already_claimed(data: &Value) -> bool {
    let message = data["error"]
        .as_str()
        .or_else(|| data["message"].as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    message.contains("already completed")
        || message.contains("already claimed")
        || message.contains("already rewarded")
}

pub fn already_checked_in(data: &Value) -> bool {
    if data["already_checked_in"] == true {
        return true;
    }
    let message = data["message"]
        .as_str()
        .or_else(|| data["error"].as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    message.contains("already checked") || message.contains("already claimed")
}

/// Server-controlled game text, stripped of control characters at the boundary
/// so no print site can leak terminal escapes into one-shot or error output.
pub(super) fn clean_message(value: &str) -> String {
    crate::text::sanitize(value).into_owned()
}

/// Read a game JSON body together with its HTTP status. Non-JSON error pages
/// (a 502 HTML page, a login redirect) report their status instead of a
/// misleading "invalid response".
pub(super) fn game_json(
    response: reqwest::blocking::Response,
    service: &str,
) -> Result<(u16, Value)> {
    let status = response.status().as_u16();
    let data: Value = response.json().map_err(|_| {
        if (200..300).contains(&status) {
            Error::InvalidResponse
        } else {
            Error::CheckIn {
                message: format!("{service} returned HTTP {status}"),
                status,
                response: Box::new(Value::Null),
            }
        }
    })?;
    Ok((status, data))
}

fn decode_json(status: u16, data: Value, reward: bool) -> Result<Value> {
    let success = if reward {
        let has_value = data["value"].is_number() || data["value"].is_string();
        let has_balance = data["stats"]["game_tokens"].is_number()
            || data["new_token_balance"].is_number()
            || data["points_remaining"].is_number();
        let has_points =
            data["stats"]["weekly_points"].is_number() || data["new_week_points"].is_number();
        has_value
            && has_balance
            && has_points
            && data["error"].is_null()
            && data["success"] != false
    } else {
        data["success"] == true
    };
    if !(200..300).contains(&status) || !success {
        return Err(Error::CheckIn {
            message: clean_message(
                data["message"]
                    .as_str()
                    .or_else(|| data["error"].as_str())
                    .unwrap_or("Game request failed"),
            ),
            status,
            response: Box::new(data),
        });
    }
    Ok(data)
}

#[cfg(test)]
#[path = "../../tests/unit/api_check_in.rs"]
mod tests;
