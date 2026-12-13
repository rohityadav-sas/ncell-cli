use crate::error::{Error, Result};
use scraper::{Html, Selector};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const MIN_ANSWER_DELAY: Duration = Duration::from_millis(2500);

impl super::check_in::GameSession {
    pub fn math(
        &self,
        on_answer: impl FnMut(&Value),
        manual_answer: impl FnMut(&Value) -> Result<String>,
        on_wait: impl FnMut(u64, Duration) -> Result<()>,
    ) -> Result<Value> {
        super::check_in::require_csrf(&self.csrf)?;
        play(
            self,
            &super::game_endpoint("api/math_play.php"),
            on_answer,
            manual_answer,
            on_wait,
        )
    }
}

fn play(
    session: &super::check_in::GameSession,
    endpoint: &str,
    mut on_answer: impl FnMut(&Value),
    mut manual_answer: impl FnMut(&Value) -> Result<String>,
    mut on_wait: impl FnMut(u64, Duration) -> Result<()>,
) -> Result<Value> {
    let start = request(session, endpoint, "start_game", None)?;
    if start["success"] != true {
        return Err(Error::InvalidResponse);
    }
    let mut current_question = start["question"].clone();

    // Bounded loop to guard against unexpected server responses.
    const MAX_QUESTIONS: u32 = 60;
    for index in 0..MAX_QUESTIONS {
        let question = if current_question.is_object() {
            current_question.take()
        } else {
            request(session, endpoint, "get_question", None)?
        };
        if question["win"] == true || question["game_over"] == true {
            return Ok(question);
        }

        let question_started = Instant::now();
        let decoded = question_text(&question);
        let answer = match solve(&question) {
            Ok(answer) => answer,
            Err(Error::InvalidInput(_)) => {
                let mut prompt_question = question.clone();
                if prompt_question["question"].is_null()
                    && let Ok(ref expr) = decoded
                {
                    prompt_question["question"] = Value::String(expr.clone());
                }
                manual_answer(&prompt_question)?
            }
            Err(error) => return Err(error),
        };
        let display_question = decoded.unwrap_or_else(|_| {
            question["question"]
                .as_str()
                .unwrap_or("(SVG question)")
                .to_owned()
        });

        let level = question["level"].as_u64().unwrap_or(u64::from(index) + 1);
        let remaining = MIN_ANSWER_DELAY.saturating_sub(question_started.elapsed());
        if !remaining.is_zero() {
            on_wait(level, remaining)?;
        }

        let response = request(session, endpoint, "submit_answer", Some(&answer))?;
        on_answer(&json!({
            "level": question["level"],
            "question": display_question,
            "answer": answer,
            "response": response,
        }));
        match response["result"].as_str() {
            Some("win" | "game_over" | "lose") => return Ok(response),
            Some("correct" | "wrong") => {
                if response["next_question"].is_object() {
                    current_question = response["next_question"].clone();
                }
            }
            _ => return Err(Error::InvalidResponse),
        }
    }
    Err(Error::InvalidInput(
        "Math game exceeded the expected number of questions",
    ))
}

fn request(
    session: &super::check_in::GameSession,
    endpoint: &str,
    action: &str,
    answer: Option<&str>,
) -> Result<Value> {
    let mut fields = vec![("action", action)];
    if let Some(answer) = answer {
        fields.push(("answer", answer));
    }
    let (status, data) = session.api_post(endpoint, &fields, "Math game website")?;
    if !(200..300).contains(&status) || data["success"] == false || !data["error"].is_null() {
        return Err(Error::CheckIn {
            message: super::check_in::clean_message(
                data["error"]
                    .as_str()
                    .or_else(|| data["message"].as_str())
                    .unwrap_or("Math game request failed"),
            ),
            status,
            response: Box::new(data),
        });
    }
    Ok(data)
}

fn parse_translate_x(transform: &str) -> Option<f64> {
    let start = transform.find("translate(")? + "translate(".len();
    let rest = &transform[start..];
    let end = rest.find(')')?;
    let first = rest[..end].split([',', ' ']).next()?.trim();
    first.parse::<f64>().ok()
}

fn glyph_for_paths(paths: &[String]) -> Option<char> {
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    match refs.as_slice() {
        ["M 2 3 C 2 0.5, 8 0.5, 8 3 L 8 11 C 8 13.5, 2 13.5, 2 11 Z"] => Some('0'),
        ["M 3 3.5 L 5.5 1 L 5.5 13", "M 2.5 13 L 8.5 13"] => Some('1'),
        ["M 2 4 C 2 1, 8 1, 8 4 C 8 6.5, 2 9, 2 13 L 8.5 13"] => Some('2'),
        [
            "M 2 2.5 C 4 0.8, 8 1.2, 8 4 C 8 6, 5.5 6.8, 4.2 6.8 C 6 6.8, 8.3 8, 8.3 10.5 C 8.3 13.2, 3.5 13.5, 1.8 11.5",
        ] => Some('3'),
        ["M 7 13 L 7 1 L 1.5 9.2 L 9 9.2"] => Some('4'),
        ["M 8 1.5 L 2.5 1.5 L 2.2 6.5 C 4 5.2, 8.2 5.8, 8.2 9.5 C 8.2 12.8, 4 13.5, 1.8 11.8"] => {
            Some('5')
        }
        ["M 7.5 2 C 5 0.8, 2 2.5, 2 7.5 C 2 12.5, 8 13.5, 8 9.5 C 8 6.5, 2.5 6.2, 2 8.5"] => {
            Some('6')
        }
        ["M 1.8 1.5 L 8.5 1.5 L 3.8 13"] => Some('7'),
        [
            "M 5 6.8 C 2 6.2, 2 1.2, 5 1.2 C 8 1.2, 8 6.2, 5 6.8 C 1.5 7.4, 1.5 13, 5 13 C 8.5 13, 8.5 7.4, 5 6.8",
        ] => Some('8'),
        ["M 8 6 C 7.5 8, 2 7.8, 2 4.5 C 2 1, 8 1, 8 6.5 C 8 11.5, 5 13.2, 2.5 12"] => Some('9'),
        ["M 5 3.5 L 5 10.5", "M 1.5 7 L 8.5 7"] => Some('+'),
        ["M 2 7 L 8 7"] => Some('-'),
        ["M 2 4 L 8 10", "M 8 4 L 2 10"] => Some('*'),
        ["M 1.5 7 L 8.5 7", "M 5 3.2 L 5 3.6", "M 5 10.4 L 5 10.8"] => Some('÷'),
        ["M 2 5.2 L 8 5.2", "M 2 8.8 L 8 8.8"] => Some('='),
        [
            "M 2.5 3.5 C 2.5 1, 7.8 1, 7.8 4 C 7.8 6.2, 5 6.8, 5 9.2",
            "M 5 12.2 L 5 12.8",
        ] => Some('?'),
        [
            "M 8 2 L 2 12",
            "M 2.8 2.5 C 1.5 2.5, 1.5 4.8, 2.8 4.8 C 4.1 4.8, 4.1 2.5, 2.8 2.5",
            "M 7.2 9.2 C 5.9 9.2, 5.9 11.5, 7.2 11.5 C 8.5 11.5, 8.5 9.2, 7.2 9.2",
        ] => Some('%'),
        [
            "M 7.5 5.5 L 7.5 12.5",
            "M 7.5 7 C 6 5, 2 5.5, 2 9 C 2 12.5, 6 13, 7.5 11",
        ] => Some('a'),
        ["M 2 5.5 L 5 12.5 L 8 5.5"] => Some('v'),
        [
            "M 7.5 7 C 6 5, 2 5.5, 2 9 C 2 12, 6 12.5, 7.5 10.8 L 7.5 13.2 C 7.5 15.2, 3.5 15.5, 2.5 14.2",
        ] => Some('g'),
        ["M 5.2 11.5 L 4 14"] => Some(','),
        ["M 5 5.5 C 2 5.5, 2 12.5, 5 12.5 C 8 12.5, 8 5.5, 5 5.5"] => Some('o'),
        [
            "M 7.2 2 C 5 1.5, 4.2 2.8, 4.2 5 L 4.2 12.8",
            "M 2.2 6.2 L 6.8 6.2",
        ] => Some('f'),
        ["M 6.8 1 C 2.8 4.5, 2.8 9.5, 6.8 13"] => Some('('),
        ["M 3.2 1 C 7.2 4.5, 7.2 9.5, 3.2 13"] => Some(')'),
        _ => None,
    }
}

pub(super) fn decode_question_svg(svg: &str) -> Result<String> {
    static G_SELECTOR: std::sync::LazyLock<Selector> =
        std::sync::LazyLock::new(|| Selector::parse("g[transform]").unwrap());
    static PATH_SELECTOR: std::sync::LazyLock<Selector> =
        std::sync::LazyLock::new(|| Selector::parse("path[d]").unwrap());

    let fragment = Html::parse_fragment(svg);
    let mut glyphs: Vec<(f64, char)> = Vec::new();
    for group in fragment.select(&G_SELECTOR) {
        let Some(transform) = group.value().attr("transform") else {
            continue;
        };
        let Some(x) = parse_translate_x(transform) else {
            continue;
        };
        let paths: Vec<String> = group
            .select(&PATH_SELECTOR)
            .filter_map(|p| p.value().attr("d"))
            .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        if paths.is_empty() {
            continue;
        }
        let ch = glyph_for_paths(&paths).ok_or(Error::InvalidInput(
            "Unsupported math SVG glyph; no answer submitted",
        ))?;
        glyphs.push((x, ch));
    }
    if glyphs.is_empty() {
        return Err(Error::InvalidInput(
            "Could not decode math SVG; no answer submitted",
        ));
    }
    glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(glyphs.into_iter().map(|(_, ch)| ch).collect())
}

fn question_text(question: &Value) -> Result<String> {
    if let Some(svg) = question["question_svg"].as_str() {
        return decode_question_svg(svg);
    }
    question["question"]
        .as_str()
        .map(str::to_owned)
        .ok_or(Error::InvalidResponse)
}

fn solve(question: &Value) -> Result<String> {
    let raw = question_text(question)?;
    let trimmed = raw
        .trim()
        .trim_end_matches('?')
        .trim()
        .trim_end_matches('=')
        .trim();
    let expression = trimmed
        .replace('×', "*")
        .replace('÷', "/")
        .replace('−', "-")
        .replace("% of ", "/100 * ")
        .replace("%of", "/100 * ");
    let mut functions = |name: &str, values: Vec<f64>| {
        (name == "avg" && !values.is_empty())
            .then(|| values.iter().sum::<f64>() / values.len() as f64)
    };
    let answer = fasteval::ez_eval(&expression, &mut functions)
        .ok()
        .filter(|value| value.is_finite())
        .ok_or(Error::InvalidInput(
            "Unsupported math question; no answer submitted",
        ))?;
    question["options"]
        .as_array()
        .ok_or(Error::InvalidResponse)?
        .iter()
        .find(|option| {
            let opt_f64 = option.as_f64().or_else(|| option.as_str()?.parse().ok());
            opt_f64.is_some_and(|value| (value - answer).abs() < 1e-4)
        })
        .map(Value::to_string)
        .ok_or(Error::InvalidInput(
            "Calculated answer is not among the options; no answer submitted",
        ))
}

#[cfg(test)]
#[path = "../../tests/unit/api_game_math.rs"]
mod tests;
