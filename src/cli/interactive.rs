mod completion;

use super::{Args, Command, Runtime, script};
use clap::Parser;
use completion::{Completer, Completion, Suggestion};
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind,
    },
    execute, queue,
    style::ResetColor,
    terminal::{
        self, BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate,
        EnterAlternateScreen, LeaveAlternateScreen,
    },
};
use ncell_cli::{
    auth::AuthService,
    error::{Error, Result},
    session::{FileStore, SessionStore},
};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    io::{self, IsTerminal, Write},
    process::Stdio,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const TEAL: &str = "132;202;190";
const LAVENDER: &str = "190;174;242";
const MUTED: &str = "137;145;161";
const BLUE: &str = "142;193;235";
const BORDER: &str = "86;77;109";
const PROMPT: &str = "  ❯ ";
const CATEGORY_TTL: Duration = Duration::from_secs(ncell_cli::api::CATEGORY_TTL_SECS);
const PACK_TTL: Duration = Duration::from_secs(300);

fn paint(color: &str, value: &str) -> String {
    // Terminal control sequences must never come from API text, paths or pasted input.
    let text = ncell_cli::text::sanitize(value);
    if colors_enabled() {
        format!("\x1b[38;2;{color}m{text}\x1b[0m")
    } else {
        text.into_owned()
    }
}
fn colors_enabled() -> bool {
    std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
}
fn selection(value: &str) -> String {
    if colors_enabled() {
        format!(
            "\x1b[48;2;53;45;73m{}\x1b[0m",
            paint(LAVENDER, value).replace("\x1b[0m", "")
        )
    } else {
        value.to_owned()
    }
}
fn width(value: &str) -> usize {
    UnicodeWidthStr::width(value)
}
fn clipped(value: &str, available: usize) -> String {
    let mut used = 0;
    value
        .chars()
        .filter(|ch| !ncell_cli::text::is_unsafe_char(*ch))
        .take_while(|ch| {
            used += ch.width().unwrap_or(0);
            used <= available
        })
        .collect()
}

pub(super) fn welcome(columns: usize) -> String {
    const L: [&str; 7] = [
        "██     ",
        "██     ",
        "██     ",
        "██     ",
        "██     ",
        "██     ",
        "███████",
    ];
    let letters = [
        [
            "██    ██",
            "███   ██",
            "████  ██",
            "██ ██ ██",
            "██  ████",
            "██   ███",
            "██    ██",
        ],
        [
            " ██████ ",
            "██      ",
            "██      ",
            "██      ",
            "██      ",
            "██      ",
            " ██████ ",
        ],
        [
            "███████",
            "██     ",
            "██     ",
            "██████ ",
            "██     ",
            "██     ",
            "███████",
        ],
        L,
        L,
    ];
    let colors = [TEAL, "146;198;207", "160;190;224", "175;182;235", LAVENDER];
    if columns < 8 {
        return clipped("NCELL", columns.saturating_sub(1));
    }
    let inner = 53.min(columns.saturating_sub(4));
    let indent = " ".repeat(columns.saturating_sub(inner + 2) / 2);
    let frame = |value: String, visible: usize| {
        let left = inner.saturating_sub(visible) / 2;
        format!(
            "{indent}{}{}{value}{}{}",
            paint(BORDER, "│"),
            " ".repeat(left),
            " ".repeat(inner.saturating_sub(visible + left)),
            paint(BORDER, "│")
        )
    };
    let mut rows = vec![
        String::new(),
        format!(
            "{indent}{}",
            paint(BORDER, &format!("╭{}╮", "─".repeat(inner)))
        ),
        frame(String::new(), 0),
    ];
    if columns >= 53 {
        for row in 0..7 {
            let art = letters
                .iter()
                .zip(colors)
                .map(|(letter, color)| paint(color, letter[row]))
                .collect::<Vec<_>>()
                .join("  ");
            rows.push(frame(art, 45));
        }
    } else {
        rows.push(frame(paint(LAVENDER, "NCELL"), 5));
    }
    rows.push(frame(String::new(), 0));
    rows.push(format!(
        "{indent}{}",
        paint(BORDER, &format!("╰{}╯", "─".repeat(inner)))
    ));
    rows.push(String::new());
    let help = "Ctrl+Space suggest   ·   Tab / Enter accept";
    if columns >= width(help) {
        rows.push(format!(
            "{}{}{}{}{}",
            " ".repeat((columns - width(help)) / 2),
            paint(BLUE, "Ctrl+Space"),
            paint(MUTED, " suggest   ·   "),
            paint(BLUE, "Tab / Enter"),
            paint(MUTED, " accept")
        ));
    } else {
        // Narrow terminals retain one line rather than wrapping into the prompt.
        let compact = clipped("Ctrl+Space · Tab/Enter", columns.saturating_sub(1));
        rows.push(format!(
            "{}{}",
            " ".repeat(columns.saturating_sub(width(&compact)) / 2),
            paint(BLUE, &compact)
        ));
    }
    rows.push(String::new());
    rows.join("\n")
}

type PanicHook = Arc<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync>;

/// Mouse capture (for wheel scrolling) is on by default: while captured, the
/// terminal passes mouse events to the app and normal drag-selection stops.
/// Set NCELL_MOUSE=0 to disable it (restores drag-selection); PageUp/PageDown always scroll.
fn mouse_capture() -> bool {
    !matches!(std::env::var("NCELL_MOUSE").as_deref(), Ok("0"))
}
struct TerminalGuard {
    active: bool,
    previous_hook: Option<PanicHook>,
}
impl TerminalGuard {
    fn enter() -> io::Result<Self> {
        let previous_hook: PanicHook = std::panic::take_hook().into();
        let panic_hook = previous_hook.clone();
        std::panic::set_hook(Box::new(move |info| {
            let _ = execute!(
                io::stdout(),
                ResetColor,
                Show,
                DisableBracketedPaste,
                DisableMouseCapture,
                LeaveAlternateScreen
            );
            let _ = terminal::disable_raw_mode();
            panic_hook(info);
        }));
        let mut guard = Self {
            active: false,
            previous_hook: Some(previous_hook),
        };
        execute!(io::stdout(), EnterAlternateScreen)?;
        guard.resume()?;
        Ok(guard)
    }
    fn resume(&mut self) -> io::Result<()> {
        if !self.active {
            terminal::enable_raw_mode()?;
            self.active = true;
            execute!(io::stdout(), EnableBracketedPaste, Show)?;
            if mouse_capture() {
                execute!(io::stdout(), EnableMouseCapture)?;
            }
        }
        Ok(())
    }
    fn pause(&mut self) -> io::Result<()> {
        if self.active {
            // Disable mouse capture BEFORE raw mode: mouse capture restores
            // the console mode snapshotted while raw was on, so doing it last
            // would switch raw mode back on.
            execute!(io::stdout(), ResetColor, Show, DisableBracketedPaste)?;
            if mouse_capture() {
                execute!(io::stdout(), DisableMouseCapture)?;
            }
            terminal::disable_raw_mode()?;
            self.active = false;
        }
        Ok(())
    }
}
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = self.pause();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        if let Some(previous) = self.previous_hook.take()
            && !std::thread::panicking()
        {
            std::panic::set_hook(Box::new(move |info| previous(info)));
        }
    }
}

/// What a background load produced.
struct Loaded {
    values: Vec<Suggestion>,
}

enum CacheEvent {
    Progress { completed: usize, total: usize },
    Finished(std::result::Result<Loaded, String>),
}

#[derive(Default)]
struct CategoryCache {
    values: Vec<Suggestion>,
    loaded: Option<Instant>,
    pending: Option<mpsc::Receiver<CacheEvent>>,
    progress: Option<(usize, usize)>,
    error: Option<String>,
}
impl CategoryCache {
    fn invalidate(&mut self) {
        *self = Self::default();
    }
    fn poll(&mut self) -> bool {
        let mut changed = false;
        let mut finished = None;
        let mut disconnected = false;
        if let Some(receiver) = &self.pending {
            loop {
                match receiver.try_recv() {
                    Ok(CacheEvent::Progress { completed, total }) => {
                        self.progress = Some((completed, total));
                        changed = true;
                    }
                    Ok(CacheEvent::Finished(result)) => {
                        finished = Some(result);
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
        }
        if let Some(result) = finished {
            self.pending = None;
            self.progress = None;
            match result {
                Ok(loaded) => {
                    self.values = loaded.values;
                    self.loaded = Some(Instant::now());
                }
                Err(error) => self.error = Some(error),
            }
            return true;
        }
        if disconnected {
            self.pending = None;
            self.progress = None;
            self.error = Some("Could not load categories; press Ctrl+Space to retry".into());
            return true;
        }
        changed
    }
    fn fresh(&self, pack_mode: bool) -> bool {
        self.loaded.is_some_and(|loaded| {
            loaded.elapsed() < if pack_mode { PACK_TTL } else { CATEGORY_TTL }
        })
    }
    fn load(&mut self, runtime: &mut Runtime, pack_mode: bool) -> bool {
        if self.pending.is_some() || self.error.is_some() || self.fresh(pack_mode) {
            return false;
        }
        self.loaded = None;
        self.values.clear();
        let client = match runtime.client() {
            Ok(client) => client,
            Err(error) => {
                self.error = Some(error.to_string());
                return true;
            }
        };
        let (sender, receiver) = mpsc::channel();
        self.pending = Some(receiver);
        // Background suggestions refresh an expired access token exactly like
        // foreground commands, but never hold the account lock across slow
        // requests and rotate at most once: snapshot the tokens, fetch freely,
        // and on a 401/LGN2001 rotate once, re-snapshot, and retry.
        std::thread::spawn(move || {
            let snapshot = || -> std::result::Result<(String, String), String> {
                let store = FileStore::new().map_err(|error| error.to_string())?;
                let account = store
                    .load()
                    .map_err(|error| error.to_string())?
                    .and_then(|session| session.account().cloned())
                    .ok_or_else(|| Error::NotLoggedIn.to_string())?;
                Ok((account.msisdn, account.access_token))
            };
            let rotate_once = || -> std::result::Result<(), String> {
                let store = FileStore::new().map_err(|error| error.to_string())?;
                AuthService::new(client.clone(), store)
                    .refresh()
                    .map_err(|error| error.to_string())
            };
            let result = (|| {
                let (msisdn, token) = snapshot()?;
                if pack_mode {
                    if let Some(cached) =
                        super::load_cached_plans(&msisdn, super::PLAN_SEARCH_CACHE_TTL_SECS)
                    {
                        return completion::packs_from_catalog(&cached)
                            .map(|values| Loaded { values });
                    }
                    let on_progress = |completed, total, _: &str| {
                        let _ = sender.send(CacheEvent::Progress { completed, total });
                    };
                    let catalog = match client.category_plans_all(&msisdn, &token, on_progress) {
                        Err(Error::Api {
                            status: 401, code, ..
                        }) if code == "LGN2001" => {
                            rotate_once()?;
                            let (msisdn, token) = snapshot()?;
                            client
                                .category_plans_all(&msisdn, &token, on_progress)
                                .map_err(|error| error.to_string())?
                        }
                        response => response.map_err(|error| error.to_string())?,
                    };
                    super::save_cached_plans(&msisdn, &catalog);
                    completion::packs_from_catalog(&catalog).map(|values| Loaded { values })
                } else {
                    let response = match client.categories(&msisdn, &token) {
                        Err(Error::Api {
                            status: 401, code, ..
                        }) if code == "LGN2001" => {
                            rotate_once()?;
                            let (msisdn, token) = snapshot()?;
                            client
                                .categories(&msisdn, &token)
                                .map_err(|error| error.to_string())?
                        }
                        response => response.map_err(|error| error.to_string())?,
                    };
                    completion::categories(&response).map(|values| Loaded { values })
                }
            })();
            let _ = sender.send(CacheEvent::Finished(result));
        });
        true
    }
}

#[derive(Default)]
struct Editor {
    input: String,
    cursor: usize,
    selected: usize,
    explicit: bool,
    dismissed: bool,
    all_selected: bool,
    history: Vec<String>,
    history_index: Option<usize>,
    draft: String,
    message: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Continue,
    Submit,
    Clear,
    Exit,
}
#[derive(Default)]
struct Transcript {
    lines: Vec<String>,
    current: String,
    pending_cr: bool,
    scroll: usize,
    // Lines below the transcript (prompt plus dropdown), set by `draw`.
    chrome: Cell<usize>,
    cache_columns: Cell<usize>,
    cache_len: Cell<usize>,
    cache_committed: RefCell<Vec<(String, usize)>>,
}
impl Transcript {
    fn push_str(&mut self, text: &str) {
        for ch in text.chars() {
            if self.pending_cr {
                self.pending_cr = false;
                if ch != '\n' {
                    self.current.clear();
                }
            }
            match ch {
                '\n' => self.lines.push(std::mem::take(&mut self.current)),
                '\r' => self.pending_cr = true,
                '\t' => self.current.push_str("    "),
                c if c.is_control() && c != '\x1b' => {}
                c => self.current.push(c),
            }
        }
        if self.lines.len() > 5000 {
            let extra = self.lines.len() - 5000;
            self.lines.drain(..extra);
            self.cache_len.set(0);
            self.cache_committed.borrow_mut().clear();
        }
    }
    fn sync_cache(&self, columns: usize) {
        if self.cache_columns.get() != columns {
            self.cache_columns.set(columns);
            self.cache_len.set(0);
            self.cache_committed.borrow_mut().clear();
        }
        let done = self.cache_len.get();
        if done < self.lines.len() {
            let mut cache = self.cache_committed.borrow_mut();
            for line in &self.lines[done..] {
                let linked = link_urls(line);
                cache.extend(wrap_ansi(&linked, columns));
            }
            self.cache_len.set(self.lines.len());
        }
    }
    fn current_wrapped(&self, columns: usize, running: bool) -> Vec<(String, usize)> {
        if running || !self.current.is_empty() {
            let linked = link_urls(&self.current);
            wrap_ansi(&linked, columns)
        } else {
            Vec::new()
        }
    }
    fn wrapped_len(&self, columns: usize, running: bool) -> usize {
        self.sync_cache(columns);
        let committed = self.cache_committed.borrow().len();
        committed + self.current_wrapped(columns, running).len()
    }
    fn copy_range(
        &self,
        columns: usize,
        running: bool,
        start: usize,
        end: usize,
    ) -> Vec<(String, usize)> {
        if start >= end {
            return Vec::new();
        }
        self.sync_cache(columns);
        let cache = self.cache_committed.borrow();
        let committed_len = cache.len();
        let mut out = Vec::with_capacity(end - start);
        if start < committed_len {
            let c_end = end.min(committed_len);
            out.extend_from_slice(&cache[start..c_end]);
        }
        drop(cache);
        if end > committed_len {
            let cur = self.current_wrapped(columns, running);
            let cur_start = start.saturating_sub(committed_len).min(cur.len());
            let cur_end = end.saturating_sub(committed_len).min(cur.len());
            out.extend_from_slice(&cur[cur_start..cur_end]);
        }
        out
    }
    #[cfg(test)]
    fn wrapped_lines(&self, columns: usize, running: bool) -> Vec<(String, usize)> {
        self.copy_range(columns, running, 0, self.wrapped_len(columns, running))
    }
    fn scroll_with_total(&mut self, delta: isize, total: usize, visible_height: usize) -> bool {
        let max = total.saturating_sub(visible_height);
        let next = self.scroll.saturating_add_signed(delta).min(max);
        let changed = next != self.scroll;
        self.scroll = next;
        changed
    }
    #[cfg(test)]
    fn scroll_by(&mut self, delta: isize, columns: usize, height: usize) {
        let total = self.wrapped_len(columns, false) + self.chrome.get();
        self.scroll_with_total(delta, total, height);
    }
}

/// Numerically-scaled wheel events from trackpads and smooth-scrolling
/// terminals arrive many times faster than a notched mouse wheel, so the
/// transcript would scroll much faster than the same terminal Scrollback.
/// Granting at most `BUDGET` lines per window caps the speed at that of a
/// rapidly rolled wheel; a single physical tick never hits the cap.
#[derive(Default)]
struct ScrollRate {
    window: Option<Instant>,
    used: isize,
}
impl ScrollRate {
    const WINDOW: Duration = Duration::from_millis(100);
    const BUDGET: isize = 10;
    fn grant(&mut self, delta: isize, now: Instant) -> isize {
        if self
            .window
            .is_none_or(|window| now.duration_since(window) >= Self::WINDOW)
        {
            self.window = Some(now);
            self.used = 0;
        }
        let room = Self::BUDGET - self.used;
        if room <= 0 || delta == 0 {
            return 0;
        }
        let applied = delta.clamp(-room, room);
        self.used += applied.abs();
        applied
    }
}

/// Smooths discrete wheel and PageUp/PageDown deltas into eased row-by-row steps
/// with exponential-decay inertial fling after rapid swipe bursts.
#[derive(Default)]
struct SmoothScroll {
    rate: ScrollRate,
    pending: isize,
    last_tick: Option<Instant>,
    last_wheel: Option<Instant>,
    wheel_dir: isize,
    streak: u8,
    velocity: f64,
    accum: f64,
}
impl SmoothScroll {
    const FRAME: Duration = Duration::from_millis(12);
    const FLING_GAP: Duration = Duration::from_millis(85);
    const MAX_FLING_VEL: f64 = 150.0;
    const STOP_VEL: f64 = 10.0;
    const DECAY_PER_SEC: f64 = 4.5;

    fn clear_fling(&mut self) {
        self.velocity = 0.0;
        self.accum = 0.0;
        self.streak = 0;
        self.wheel_dir = 0;
        self.last_wheel = None;
    }

    fn stop(&mut self) {
        self.pending = 0;
        self.last_tick = None;
        self.clear_fling();
    }

    fn reset(&mut self) {
        self.stop();
        self.rate = ScrollRate::default();
    }

    fn is_active(&self) -> bool {
        self.pending != 0 || self.velocity.abs() >= Self::STOP_VEL
    }

    fn next_wait(&self, now: Instant) -> Duration {
        if !self.is_active() {
            Duration::from_millis(100)
        } else if let Some(last) = self.last_tick {
            Self::FRAME.saturating_sub(now.duration_since(last))
        } else {
            Duration::ZERO
        }
    }

    fn push_delta(&mut self, delta: isize, cap: isize) {
        if delta == 0 {
            return;
        }
        if (self.pending != 0 && self.pending.signum() != delta.signum())
            || (self.velocity != 0.0 && self.velocity.signum() != delta.signum() as f64)
        {
            self.pending = 0;
            self.clear_fling();
        }
        self.pending = (self.pending + delta).clamp(-cap, cap);
    }

    fn queue_wheel(&mut self, delta: isize, now: Instant) {
        if delta == 0 {
            return;
        }
        let dir = delta.signum();
        if self.wheel_dir != 0 && self.wheel_dir != dir {
            self.pending = 0;
            self.clear_fling();
        }
        if let Some(prev) = self.last_wheel
            && self.wheel_dir == dir
            && now.duration_since(prev) < Self::FLING_GAP
        {
            self.streak = self.streak.saturating_add(1);
            if self.streak >= 3 {
                let dt = now.duration_since(prev).as_secs_f64().max(0.010);
                let inst = (delta.abs() as f64 / dt).min(Self::MAX_FLING_VEL) * dir as f64;
                self.velocity = (self.velocity * 0.5 + inst * 0.5)
                    .clamp(-Self::MAX_FLING_VEL, Self::MAX_FLING_VEL);
            }
        } else {
            self.streak = 1;
            self.velocity = 0.0;
            self.accum = 0.0;
        }
        self.wheel_dir = dir;
        self.last_wheel = Some(now);

        let granted = self.rate.grant(delta, now);
        self.push_delta(granted, 60);
    }

    fn queue_page(&mut self, delta: isize) {
        self.clear_fling();
        self.push_delta(delta, 200);
    }

    fn step_size(pending: isize) -> isize {
        let abs = pending.abs();
        let mag = if abs <= 8 {
            1
        } else if abs <= 20 {
            2
        } else {
            (abs / 6).max(3)
        };
        mag * pending.signum()
    }

    fn advance(&mut self, now: Instant) -> isize {
        if !self.is_active() {
            self.stop();
            return 0;
        }
        let dt = match self.last_tick {
            Some(last) => {
                let elapsed = now.duration_since(last);
                if elapsed < Self::FRAME {
                    return 0;
                }
                elapsed.as_secs_f64().min(0.05)
            }
            None => Self::FRAME.as_secs_f64(),
        };

        if self.pending != 0 {
            let step = Self::step_size(self.pending);
            self.pending -= step;
            self.velocity *= (-Self::DECAY_PER_SEC * dt).exp();
            if self.velocity.abs() < Self::STOP_VEL {
                self.velocity = 0.0;
            }
            self.last_tick = if self.is_active() { Some(now) } else { None };
            return step;
        }

        self.accum += self.velocity * dt;
        self.velocity *= (-Self::DECAY_PER_SEC * dt).exp();
        if self.velocity.abs() < Self::STOP_VEL {
            self.velocity = 0.0;
            self.accum = 0.0;
        }
        let step = self.accum.trunc() as isize;
        self.accum -= step as f64;
        if !self.is_active() {
            self.clear_fling();
            self.last_tick = None;
        } else {
            self.last_tick = Some(now);
        }
        step
    }
}

fn view_size() -> (usize, usize) {
    let (columns, height) = terminal::size().unwrap_or((80, 24));
    (
        usize::from(columns).saturating_sub(1).max(1),
        usize::from(height).max(1),
    )
}
fn banner() -> String {
    format!(
        "{}\n",
        welcome(usize::from(terminal::size().unwrap_or((80, 24)).0))
    )
}

/// Word/cell-wrap a line within `available` terminal columns while preserving ANSI SGR styling.
fn osc_sequence_len(rest: &str) -> Option<usize> {
    if !rest.starts_with("\x1b]") {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut index = 2;
    while index < bytes.len() {
        if bytes[index] == 0x07 {
            return Some(index + 1);
        }
        if bytes[index] == 0x1b && bytes.get(index + 1) == Some(&b'\\') {
            return Some(index + 2);
        }
        index += 1;
    }
    Some(bytes.len())
}

fn osc8_uri(sequence: &str) -> Option<&str> {
    let body = sequence.strip_prefix("\x1b]8;")?;
    let body = body
        .strip_suffix("\x1b\\")
        .or_else(|| body.strip_suffix('\x07'))?;
    let (_, uri) = body.split_once(';')?;
    Some(uri)
}

fn is_url_boundary(text: &str, index: usize) -> bool {
    index == 0 || {
        let prev = text.as_bytes()[index - 1];
        !(prev.is_ascii_alphanumeric() || prev == b'_')
    }
}

fn url_scheme_len(rest: &str) -> Option<usize> {
    if rest.starts_with("https://") {
        Some(8)
    } else if rest.starts_with("http://") {
        Some(7)
    } else {
        None
    }
}

fn scan_url_len(rest: &str, scheme_len: usize) -> Option<usize> {
    let mut end = scheme_len;
    for (offset, ch) in rest[scheme_len..].char_indices() {
        if ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>' | '"' | '\'' | '`') {
            break;
        }
        end = scheme_len + offset + ch.len_utf8();
    }
    let mut candidate = &rest[..end];
    while let Some(last) = candidate.chars().last() {
        let trim_punct = matches!(last, '.' | ',' | ';' | ':' | '!' | '?')
            || (last == ')'
                && candidate.bytes().filter(|&b| b == b')').count()
                    > candidate.bytes().filter(|&b| b == b'(').count())
            || (last == ']'
                && candidate.bytes().filter(|&b| b == b']').count()
                    > candidate.bytes().filter(|&b| b == b'[').count());
        if !trim_punct {
            break;
        }
        candidate = &candidate[..candidate.len() - last.len_utf8()];
    }
    (candidate.len() > scheme_len).then_some(candidate.len())
}

/// Wraps plain HTTP/HTTPS URLs in OSC 8 hyperlinks so interactive row
/// wrapping preserves the complete target URL on every wrapped segment.
fn link_urls(text: &str) -> Cow<'_, str> {
    if !text.contains("http://") && !text.contains("https://") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 32);
    let mut index = 0;
    let mut in_osc8 = false;
    let mut after_escape = false;
    while index < text.len() {
        let rest = &text[index..];
        if rest.starts_with('\x1b') {
            if let Some(seq_len) = osc_sequence_len(rest) {
                let seq = &rest[..seq_len];
                if let Some(uri) = osc8_uri(seq) {
                    in_osc8 = !uri.is_empty();
                }
                out.push_str(seq);
                index += seq_len;
                after_escape = true;
                continue;
            }
            if rest.starts_with("\x1b[") {
                let mut end = 2;
                while end < rest.len() {
                    let b = rest.as_bytes()[end];
                    end += 1;
                    if (b'@'..=b'~').contains(&b) {
                        break;
                    }
                }
                out.push_str(&rest[..end]);
                index += end;
                after_escape = true;
                continue;
            }
        }
        if !in_osc8
            && (after_escape || is_url_boundary(text, index))
            && let Some(scheme_len) = url_scheme_len(rest)
            && let Some(url_len) = scan_url_len(rest, scheme_len)
        {
            let url = &rest[..url_len];
            out.push_str("\x1b]8;;");
            out.push_str(url);
            out.push_str("\x1b\\");
            out.push_str(url);
            out.push_str("\x1b]8;;\x1b\\");
            index += url_len;
            after_escape = false;
            continue;
        }
        let ch = rest.chars().next().expect("non-empty slice");
        out.push(ch);
        index += ch.len_utf8();
        after_escape = false;
    }
    Cow::Owned(out)
}

fn close_row_sequences(out: &mut String, has_osc: bool, has_sgr: bool) {
    if has_osc {
        out.push_str("\x1b]8;;\x1b\\");
    }
    if has_sgr {
        out.push_str("\x1b[0m");
    }
}

fn reopen_row_sequences(active_sgr: &str, active_osc: Option<&str>) -> String {
    let mut out = active_sgr.to_owned();
    if let Some(osc) = active_osc {
        out.push_str(osc);
    }
    out
}

struct WrapBreak<'a> {
    out_len: usize,
    next_chars: std::iter::Peekable<std::str::Chars<'a>>,
    used: usize,
    sgr: String,
    osc: Option<String>,
}

fn wrap_ansi(line: &str, available: usize) -> Vec<(String, usize)> {
    if available == 0 {
        return vec![(String::new(), 0)];
    }
    let mut rows: Vec<(String, usize)> = Vec::new();
    let mut out = String::new();
    let mut used = 0usize;
    let mut active_sgr = String::new();
    let mut active_osc: Option<String> = None;
    let mut row_has_sgr = false;
    let mut has_non_space = false;
    let mut break_point: Option<WrapBreak<'_>> = None;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    let mut sequence = String::from("\x1b[");
                    for next in chars.by_ref() {
                        sequence.push(next);
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                    if sequence.ends_with('m') {
                        if sequence == "\x1b[0m" || sequence == "\x1b[m" {
                            active_sgr.clear();
                        } else {
                            active_sgr.push_str(&sequence);
                        }
                        out.push_str(&sequence);
                        row_has_sgr = true;
                    }
                }
                Some(']') => {
                    chars.next();
                    let mut sequence = String::from("\x1b]");
                    while let Some(next) = chars.next() {
                        sequence.push(next);
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            sequence.push('\\');
                            break;
                        }
                    }
                    if let Some(uri) = osc8_uri(&sequence) {
                        if uri.is_empty() {
                            active_osc = None;
                        } else {
                            active_osc = Some(sequence.clone());
                        }
                    }
                    out.push_str(&sequence);
                }
                _ => {}
            }
            continue;
        }
        let cells = ch.width().unwrap_or(0);
        if used + cells > available && used > 0 {
            if let Some(bp) = break_point.take()
                && bp.used >= available / 2
            {
                out.truncate(bp.out_len);
                close_row_sequences(&mut out, bp.osc.is_some(), row_has_sgr);
                rows.push((std::mem::take(&mut out), bp.used));
                active_sgr = bp.sgr;
                active_osc = bp.osc;
                out = reopen_row_sequences(&active_sgr, active_osc.as_deref());
                row_has_sgr = !active_sgr.is_empty();
                used = 0;
                has_non_space = false;
                chars = bp.next_chars;
                continue;
            }
            close_row_sequences(&mut out, active_osc.is_some(), row_has_sgr);
            rows.push((std::mem::take(&mut out), used));
            out = reopen_row_sequences(&active_sgr, active_osc.as_deref());
            row_has_sgr = !active_sgr.is_empty();
            used = 0;
            has_non_space = false;
            break_point = None;
        }
        if ch == ' ' && has_non_space {
            break_point = Some(WrapBreak {
                out_len: out.len(),
                next_chars: chars.clone(),
                used,
                sgr: active_sgr.clone(),
                osc: active_osc.clone(),
            });
        } else if ch != ' ' && cells > 0 {
            has_non_space = true;
        }
        used += cells;
        out.push(ch);
    }
    close_row_sequences(&mut out, active_osc.is_some(), row_has_sgr);
    rows.push((out, used));
    rows
}

fn pump(mut pipe: impl io::Read + Send + 'static, sender: mpsc::Sender<String>) {
    std::thread::spawn(move || {
        let mut pending: Vec<u8> = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let read = match pipe.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => read,
            };
            pending.extend_from_slice(&buffer[..read]);
            let valid = match std::str::from_utf8(&pending) {
                Ok(_) => pending.len(),
                Err(error) => error.valid_up_to(),
            };
            if valid > 0 {
                let text = String::from_utf8_lossy(&pending[..valid]).into_owned();
                pending.drain(..valid);
                if sender.send(text).is_err() {
                    break;
                }
            }
            if pending.len() > 8 {
                pending.clear();
            }
        }
    });
}

fn consume_reserved(reserved: usize, added_lines: usize) -> usize {
    reserved.saturating_sub(added_lines)
}

fn output_view_height(height: usize, reserved: usize, added_lines: usize) -> usize {
    let remaining = consume_reserved(reserved.saturating_add(1), added_lines);
    height.saturating_sub(remaining).max(1)
}

/// Paint only the transcript (used while a command is running).
fn draw_output(transcript: &Transcript, reserved: usize, before_wrapped: usize) -> io::Result<()> {
    let (columns, height) = view_size();
    let all_len = transcript.wrapped_len(columns, true);
    let added = all_len.saturating_sub(before_wrapped);
    let visible_height = output_view_height(height, reserved, added);
    let end = all_len.saturating_sub(
        transcript
            .scroll
            .min(all_len.saturating_sub(visible_height)),
    );
    let start = end.saturating_sub(visible_height);
    let shown = transcript.copy_range(columns, true, start, end);
    let mut frame: Vec<u8> = Vec::with_capacity(4096);
    queue!(frame, BeginSynchronizedUpdate, Hide)?;
    let mut cursor = 0;
    for (row, (text, used)) in shown.iter().enumerate() {
        queue!(frame, MoveTo(0, row as u16))?;
        write!(frame, "{text}")?;
        queue!(frame, Clear(ClearType::UntilNewLine))?;
        cursor = *used;
    }
    if shown.len() < height {
        queue!(
            frame,
            MoveTo(0, shown.len() as u16),
            Clear(ClearType::FromCursorDown)
        )?;
    }
    if transcript.scroll == 0 {
        queue!(
            frame,
            MoveTo(
                cursor.min(columns.saturating_sub(1)) as u16,
                shown.len().saturating_sub(1) as u16
            ),
            Show
        )?;
    }
    queue!(frame, EndSynchronizedUpdate)?;
    let mut output = io::stdout().lock();
    output.write_all(&frame)?;
    output.flush()
}

fn push_running_chunk(
    transcript: &mut Transcript,
    chunk: &str,
    columns: usize,
    height: usize,
    reserved: usize,
    before_wrapped: usize,
) {
    let prev_len = if transcript.scroll > 0 {
        transcript.wrapped_len(columns, true)
    } else {
        0
    };
    transcript.push_str(chunk);
    if transcript.scroll > 0 {
        let new_len = transcript.wrapped_len(columns, true);
        let added = new_len.saturating_sub(before_wrapped);
        let visible_height = output_view_height(height, reserved, added);
        let delta = new_len.saturating_sub(prev_len) as isize;
        transcript.scroll_with_total(delta, new_len, visible_height);
    }
}

fn step_running_scroll(
    transcript: &mut Transcript,
    smooth: &mut SmoothScroll,
    reserved: usize,
    before_wrapped: usize,
    now: Instant,
) -> bool {
    let step = smooth.advance(now);
    if step == 0 {
        return false;
    }
    let (columns, height) = view_size();
    let total = transcript.wrapped_len(columns, true);
    let visible_height = output_view_height(height, reserved, total.saturating_sub(before_wrapped));
    let changed = transcript.scroll_with_total(step, total, visible_height);
    if !changed {
        smooth.stop();
    }
    changed
}

fn step_prompt_scroll(
    transcript: &mut Transcript,
    smooth: &mut SmoothScroll,
    now: Instant,
) -> bool {
    let step = smooth.advance(now);
    if step == 0 {
        return false;
    }
    let (columns, height) = view_size();
    let total = transcript.wrapped_len(columns, false) + transcript.chrome.get();
    let changed = transcript.scroll_with_total(step, total, height);
    if !changed {
        smooth.stop();
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn handle_running_event(
    event: Event,
    transcript: &mut Transcript,
    reserved: usize,
    before_wrapped: usize,
    smooth: &mut SmoothScroll,
    child: &mut std::process::Child,
    stdin_pipe: &mut Option<std::process::ChildStdin>,
    stdin_line: &mut String,
) -> bool {
    match event {
        Event::Key(KeyEvent {
            kind: KeyEventKind::Release,
            ..
        }) => false,
        Event::Resize(..) => true,
        Event::Key(key) if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) => {
            let (columns, height) = view_size();
            let total = transcript.wrapped_len(columns, true);
            let visible_height =
                output_view_height(height, reserved, total.saturating_sub(before_wrapped));
            let page = visible_height.saturating_sub(2).max(1) as isize;
            let delta = if key.code == KeyCode::PageUp {
                page
            } else {
                -page
            };
            smooth.queue_page(delta);
            false
        }
        Event::Mouse(mouse) => match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let delta = if mouse.kind == MouseEventKind::ScrollUp {
                    3
                } else {
                    -3
                };
                smooth.queue_wheel(delta, Instant::now());
                false
            }
            _ => false,
        },
        Event::Key(key) => {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            if ctrl && key.code == KeyCode::Char('c') {
                let _ = child.kill();
                stdin_pipe.take();
                stdin_line.clear();
                smooth.reset();
                transcript.scroll = 0;
                transcript.push_str("^C\n");
                return true;
            }
            if ctrl && key.code == KeyCode::Char('d') && stdin_line.is_empty() {
                stdin_pipe.take();
                return false;
            }
            match key.code {
                KeyCode::Enter => {
                    smooth.reset();
                    transcript.scroll = 0;
                    stdin_line.push('\n');
                    if let Some(pipe) = stdin_pipe.as_mut() {
                        let _ = pipe.write_all(stdin_line.as_bytes());
                        let _ = pipe.flush();
                    }
                    stdin_line.clear();
                    transcript.push_str("\n");
                    true
                }
                KeyCode::Backspace => {
                    smooth.reset();
                    transcript.scroll = 0;
                    if let Some(ch) = stdin_line.pop()
                        && transcript.current.ends_with(ch)
                    {
                        transcript.current.pop();
                    }
                    true
                }
                KeyCode::Char(ch) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                    smooth.reset();
                    transcript.scroll = 0;
                    stdin_line.push(ch);
                    let mut buf = [0u8; 4];
                    transcript.push_str(ch.encode_utf8(&mut buf));
                    true
                }
                _ => false,
            }
        }
        Event::Paste(text) => {
            let clean: String = text
                .chars()
                .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
                .filter(|ch| !ncell_cli::text::is_unsafe_char(*ch))
                .collect();
            if clean.is_empty() {
                false
            } else {
                smooth.reset();
                transcript.scroll = 0;
                stdin_line.push_str(&clean);
                transcript.push_str(&clean);
                true
            }
        }
        _ => false,
    }
}

/// Run one command as a child process and stream its output into the transcript.
/// Returns whether the child exited successfully, so the caller only discards
/// cached data when state may actually have changed.
#[allow(clippy::too_many_arguments)]
fn run_captured(
    exe: &std::path::Path,
    words: &[String],
    transcript: &mut Transcript,
    reserved: usize,
    before_wrapped: usize,
    smooth: &mut SmoothScroll,
    interactive_stdin: bool,
) -> io::Result<bool> {
    let mut command = std::process::Command::new(exe);
    command
        .args(words)
        .stdin(if interactive_stdin {
            Stdio::piped()
        } else {
            Stdio::inherit()
        })
        .env("NCELL_CAPTURED", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if interactive_stdin {
        command.env("NCELL_INTERACTIVE_STDIN", "1");
    }
    if colors_enabled() {
        command.env("CLICOLOR_FORCE", "1");
    }
    let mut child = command.spawn()?;
    let mut stdin_pipe = if interactive_stdin {
        child.stdin.take()
    } else {
        None
    };
    let mut stdin_line = String::new();
    let (sender, receiver) = mpsc::channel();
    if let Some(pipe) = child.stdout.take() {
        pump(pipe, sender.clone());
    }
    if let Some(pipe) = child.stderr.take() {
        pump(pipe, sender.clone());
    }
    drop(sender);
    draw_output(transcript, reserved, before_wrapped)?;
    let mut dirty = false;
    loop {
        let mut disconnected = false;
        loop {
            match receiver.try_recv() {
                Ok(chunk) => {
                    let (columns, height) = view_size();
                    push_running_chunk(
                        transcript,
                        &chunk,
                        columns,
                        height,
                        reserved,
                        before_wrapped,
                    );
                    dirty = true;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if interactive_stdin {
            while event::poll(Duration::ZERO)? {
                let event = event::read()?;
                dirty |= handle_running_event(
                    event,
                    transcript,
                    reserved,
                    before_wrapped,
                    smooth,
                    &mut child,
                    &mut stdin_pipe,
                    &mut stdin_line,
                );
            }
            dirty |=
                step_running_scroll(transcript, smooth, reserved, before_wrapped, Instant::now());
        }
        if dirty {
            draw_output(transcript, reserved, before_wrapped)?;
            dirty = false;
        }
        if disconnected {
            break;
        }
        let wait = if interactive_stdin && smooth.is_active() {
            smooth
                .next_wait(Instant::now())
                .min(Duration::from_millis(12))
        } else {
            Duration::from_millis(12)
        };
        match receiver.recv_timeout(wait) {
            Ok(chunk) => {
                let (columns, height) = view_size();
                push_running_chunk(
                    transcript,
                    &chunk,
                    columns,
                    height,
                    reserved,
                    before_wrapped,
                );
                dirty = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    child.wait().map(|status| status.success())
}
fn suggestion_shortcut(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Null | KeyCode::Char('\0'))
        || (key.modifiers.contains(KeyModifiers::CONTROL)
            && (matches!(key.code, KeyCode::Char(' ' | '@' | '`'))
                || (key.modifiers.contains(KeyModifiers::SHIFT) && key.code == KeyCode::Char('2'))))
}
fn previous_boundary(input: &str, cursor: usize) -> usize {
    input[..cursor]
        .char_indices()
        .next_back()
        .map_or(0, |(index, _)| index)
}
fn next_boundary(input: &str, cursor: usize) -> usize {
    input[cursor..]
        .chars()
        .next()
        .map_or(cursor, |ch| cursor + ch.len_utf8())
}

impl Editor {
    fn completion(&self, completer: &Completer, categories: &[Suggestion]) -> Completion {
        let mut completion =
            completer.complete(&self.input, self.cursor, self.explicit, categories);
        if self.dismissed || self.all_selected {
            completion.suggestions.clear();
            completion.needs_categories = false;
            completion.needs_packs = false;
        }
        completion
    }
    fn insert(&mut self, value: &str) {
        if self.all_selected {
            self.input.clear();
            self.cursor = 0;
            self.all_selected = false;
        }
        self.input.insert_str(self.cursor, value);
        self.cursor += value.len();
        self.selected = 0;
        self.dismissed = false;
        self.explicit = false;
        self.history_index = None;
    }
    fn accept(&mut self, completion: &Completion, item: &Suggestion) {
        self.input
            .replace_range(completion.replace.clone(), &item.value);
        self.cursor = completion.replace.start + item.value.len();
        if let Some(category) = item.subscription_category
            && self.input.contains("subscribe")
        {
            let option = format!(" --category {category}");
            self.input.insert_str(self.cursor, &option);
            self.cursor += option.len();
        }
        let directory = item.description == "Directory";
        if item.append_space && !self.input[self.cursor..].starts_with(char::is_whitespace) {
            self.input.insert(self.cursor, ' ');
            self.cursor += 1;
        }
        self.selected = 0;
        self.explicit = item.open_subcommands;
        self.dismissed = !self.explicit && !directory;
        self.all_selected = false;
    }
    fn key(&mut self, key: KeyEvent, completion: &Completion) -> Action {
        if key.kind == KeyEventKind::Release {
            return Action::Continue;
        }
        self.message = None;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('c' | 'd')) {
            return Action::Exit;
        }
        if suggestion_shortcut(key) {
            self.explicit = true;
            self.dismissed = false;
            self.selected = 0;
            self.all_selected = false;
            return Action::Continue;
        }
        if ctrl && key.code == KeyCode::Char('a') {
            self.all_selected = !self.input.is_empty();
            self.cursor = self.input.len();
            self.dismissed = true;
            return Action::Continue;
        }
        if key.code == KeyCode::Esc {
            self.dismissed = true;
            self.explicit = false;
            self.selected = 0;
            self.all_selected = false;
            return Action::Continue;
        }
        let selected = completion.suggestions.get(
            self.selected
                .min(completion.suggestions.len().saturating_sub(1)),
        );
        match key.code {
            KeyCode::Up | KeyCode::Down if !completion.suggestions.is_empty() => {
                let length = completion.suggestions.len();
                self.selected = (self.selected
                    + if key.code == KeyCode::Up {
                        length - 1
                    } else {
                        1
                    })
                    % length;
            }
            KeyCode::Up | KeyCode::Down => {
                if !self.history.is_empty() {
                    if self.history_index.is_none() {
                        self.draft = self.input.clone();
                    }
                    self.history_index = if key.code == KeyCode::Up {
                        Some(
                            self.history_index
                                .map_or(0, |index| (index + 1).min(self.history.len() - 1)),
                        )
                    } else {
                        self.history_index.and_then(|index| index.checked_sub(1))
                    };
                    self.input = self.history_index.map_or_else(
                        || self.draft.clone(),
                        |index| self.history[self.history.len() - 1 - index].clone(),
                    );
                    self.cursor = self.input.len();
                    self.dismissed = true;
                    self.all_selected = false;
                }
            }
            KeyCode::Tab => {
                if let Some(item) = selected {
                    self.accept(completion, item);
                } else {
                    self.explicit = true;
                    self.dismissed = false;
                    self.selected = 0;
                }
            }
            KeyCode::Enter => {
                let trimmed = self.input.trim();
                if trimmed == "exit" || trimmed == "ncell exit" {
                    return Action::Exit;
                }
                if trimmed == "clear"
                    || trimmed == "ncell clear"
                    || trimmed == "cls"
                    || trimmed == "ncell cls"
                {
                    return Action::Clear;
                }
                if let Some(item) = selected
                    && (self.input[completion.replace.clone()] != item.value || item.continue_input)
                {
                    self.accept(completion, item);
                    return Action::Continue;
                }
                if !self.input.trim().is_empty() {
                    return Action::Submit;
                }
            }
            KeyCode::Backspace if ctrl => self.delete_word(),
            KeyCode::Char('w') if ctrl => self.delete_word(),
            KeyCode::Backspace | KeyCode::Delete if self.all_selected => {
                self.input.clear();
                self.cursor = 0;
                self.all_selected = false;
                self.changed();
            }
            KeyCode::Backspace if self.cursor > 0 => {
                let start = previous_boundary(&self.input, self.cursor);
                self.input.replace_range(start..self.cursor, "");
                self.cursor = start;
                self.changed();
            }
            KeyCode::Delete if self.cursor < self.input.len() => {
                self.input
                    .replace_range(self.cursor..next_boundary(&self.input, self.cursor), "");
                self.changed();
            }
            KeyCode::Home => {
                self.cursor = 0;
                self.all_selected = false;
                self.dismissed = false;
            }
            KeyCode::End => {
                self.cursor = self.input.len();
                self.all_selected = false;
                self.dismissed = false;
            }
            KeyCode::Left => {
                self.cursor = if self.all_selected {
                    0
                } else if ctrl {
                    word_start(&self.input, self.cursor)
                } else {
                    previous_boundary(&self.input, self.cursor)
                };
                self.all_selected = false;
                self.dismissed = false;
            }
            KeyCode::Right => {
                self.cursor = if self.all_selected {
                    self.input.len()
                } else if ctrl {
                    word_end(&self.input, self.cursor)
                } else {
                    next_boundary(&self.input, self.cursor)
                };
                self.all_selected = false;
                self.dismissed = false;
            }
            KeyCode::Char('e') if ctrl => {
                self.cursor = self.input.len();
                self.all_selected = false;
            }
            KeyCode::Char(ch)
                if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) && !ch.is_control() =>
            {
                self.insert(&ch.to_string())
            }
            _ => (),
        }
        Action::Continue
    }
    fn changed(&mut self) {
        self.selected = 0;
        self.dismissed = false;
        self.explicit = false;
        self.history_index = None;
    }
    fn delete_word(&mut self) {
        let start = if self.all_selected {
            0
        } else {
            word_start(&self.input, self.cursor)
        };
        if self.all_selected {
            self.input.clear();
        } else {
            self.input.replace_range(start..self.cursor, "");
        }
        self.cursor = start;
        self.all_selected = false;
        self.changed();
    }
    fn submitted(&mut self) {
        if self.history.last() != Some(&self.input) {
            self.history.push(self.input.clone());
        }
        if self.history.len() > 200 {
            self.history.remove(0);
        }
        self.input.clear();
        self.cursor = 0;
        self.selected = 0;
        self.explicit = false;
        self.dismissed = false;
        self.all_selected = false;
        self.history_index = None;
        self.message = None;
    }
}
fn word_start(input: &str, mut cursor: usize) -> usize {
    while cursor > 0
        && input[..cursor]
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
    {
        cursor = previous_boundary(input, cursor);
    }
    while cursor > 0
        && input[..cursor]
            .chars()
            .next_back()
            .is_some_and(|ch| !ch.is_whitespace())
    {
        cursor = previous_boundary(input, cursor);
    }
    cursor
}
fn word_end(input: &str, mut cursor: usize) -> usize {
    while cursor < input.len()
        && input[cursor..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
    {
        cursor = next_boundary(input, cursor);
    }
    while cursor < input.len()
        && input[cursor..]
            .chars()
            .next()
            .is_some_and(|ch| !ch.is_whitespace())
    {
        cursor = next_boundary(input, cursor);
    }
    cursor
}

fn command_colors(input: &str) -> String {
    let mut position = 0;
    input
        .split_inclusive(char::is_whitespace)
        .map(|token| {
            let color = if token.trim_start().starts_with('-') {
                BLUE
            } else if token.trim_start().starts_with(['\'', '"']) {
                TEAL
            } else if token.chars().next().is_some_and(|ch| ch.is_ascii_digit())
                || token.contains(":asc")
                || token.contains(":desc")
                || token.trim_end().ends_with(".ncell")
            {
                "224;192;137"
            } else if position < 2 {
                LAVENDER
            } else {
                "208;208;216"
            };
            if !token.trim().is_empty() {
                position += 1;
            }
            paint(color, token)
        })
        .collect()
}

fn viewport(input: &str, cursor: usize, available: usize) -> (usize, String) {
    let mut start = 0;
    while width(&input[start..cursor]) >= available && start < cursor {
        start = next_boundary(input, start);
    }
    (start, clipped(&input[start..], available))
}

fn wrap_notice(message: &str, available: usize) -> Vec<String> {
    // Word-wrap long notices across the reserved empty rows instead of cutting
    // them off; the box keeps its fixed size so nothing shifts while typing.
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut line_width = 0;
    for word in message.split_whitespace() {
        let word_width = width(word);
        let gap = if line.is_empty() { 0 } else { 1 };
        if line_width + gap + word_width <= available {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
            line_width += gap + word_width;
        } else {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                line_width = 0;
            }
            if word_width <= available {
                line = word.to_owned();
                line_width = word_width;
            } else {
                // Hard-cut a single overlong word by display cells.
                let mut piece = String::new();
                let mut piece_width = 0;
                for ch in word.chars() {
                    let w = ch.width().unwrap_or(0);
                    if piece_width + w > available && !piece.is_empty() {
                        lines.push(std::mem::take(&mut piece));
                        piece_width = 0;
                    }
                    piece.push(ch);
                    piece_width += w;
                }
                if !piece.is_empty() {
                    lines.push(piece);
                }
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn dropdown(
    completion: &Completion,
    selected: usize,
    input: &str,
    offset: usize,
    columns: usize,
    available_rows: usize,
) -> Vec<String> {
    if (completion.suggestions.is_empty() && !completion.needs_categories)
        || available_rows < 3
        || columns < 12
    {
        return Vec::new();
    }
    let selected = selected.min(completion.suggestions.len().saturating_sub(1));
    let slots = if completion.needs_categories {
        10.min(available_rows.saturating_sub(2))
    } else {
        completion
            .suggestions
            .len()
            .min(available_rows.saturating_sub(2))
    };
    let shown = completion.suggestions.len().min(slots);
    let start = selected.saturating_sub(shown.saturating_sub(1));
    let items = &completion.suggestions[start..start + shown];
    let label_width = completion
        .suggestions
        .iter()
        .map(|item| width(&item.value))
        .max()
        .unwrap_or(0);
    let description_width = completion
        .suggestions
        .iter()
        .map(|item| width(&item.description))
        .max()
        .unwrap_or(0);
    let desired = if completion.needs_categories {
        64
    } else {
        (label_width + description_width + 7).max(20)
    };
    let anchor = width(PROMPT)
        + if completion.replace.start >= offset {
            width(&input[offset..completion.replace.start])
        } else {
            0
        };
    let anchored_width = columns.saturating_sub(anchor);
    let box_width = desired
        .min(88)
        .min(if anchored_width >= 20 {
            anchored_width
        } else {
            columns.saturating_sub(2)
        })
        .max(8);
    let left = anchor.min(columns.saturating_sub(box_width));
    let indent = " ".repeat(left);
    let inner = box_width - 2;
    let mut rows = vec![format!(
        "{indent}{}",
        paint(BORDER, &format!("╭{}╮", "─".repeat(inner)))
    )];
    let label_limit = label_width.min(inner.saturating_sub(5));
    // Wrap the empty-state notice across the reserved rows instead of cutting
    // it off; only the first slots are used when there are no suggestions.
    let wrapped_notice: Vec<String> = if completion.suggestions.is_empty() {
        wrap_notice(
            completion
                .category_status
                .as_deref()
                .unwrap_or(if completion.needs_packs {
                    "No matching packs."
                } else {
                    "No matching categories."
                }),
            inner.saturating_sub(2),
        )
    } else {
        Vec::new()
    };
    // Pack rows carry the price inside the description ("Name · Rs. 22.00").
    // Split it into its own column so prices line up across rows.
    let priced: Vec<(&str, &str)> = completion
        .suggestions
        .iter()
        .map(|item| match item.description.rfind(" · Rs. ") {
            Some(at) => (
                &item.description[..at],
                &item.description[at + " · ".len()..],
            ),
            None => (item.description.as_str(), ""),
        })
        .collect();
    let price_width = priced
        .iter()
        .map(|(_, price)| width(price))
        .max()
        .unwrap_or(0);
    let head_width = priced
        .iter()
        .map(|(head, _)| width(head))
        .max()
        .unwrap_or(0);
    for (index, item) in items.iter().enumerate() {
        let label = clipped(&item.value, label_limit);
        let rest = inner.saturating_sub(label_limit + 5);
        let (head_text, price_text) = priced[start + index];
        let (head, gap, price) = if price_width > 0 && rest >= price_width + 2 {
            let price = if price_text.is_empty() {
                String::new()
            } else {
                clipped(price_text, price_width)
            };
            let head_col = head_width.min(rest.saturating_sub(if price.is_empty() {
                0
            } else {
                price_width + 2
            }));
            let head = clipped(head_text, head_col);
            let gap = if price.is_empty() {
                String::new()
            } else {
                " ".repeat(head_col.saturating_sub(width(&head)) + 2)
            };
            (head, gap, price)
        } else {
            (
                clipped(&item.description, rest),
                String::new(),
                String::new(),
            )
        };
        let price_pad = if price.is_empty() {
            String::new()
        } else {
            " ".repeat(price_width.saturating_sub(width(&price)))
        };
        let tail = format!("{head}{gap}{price_pad}{price}");
        let mut tail_colored = paint(MUTED, &head);
        if !price.is_empty() {
            tail_colored.push_str(&gap);
            tail_colored.push_str(&price_pad);
            tail_colored.push_str(&paint(MUTED, &price));
        }
        let marker = if start + index == selected && !colors_enabled() {
            '❯'
        } else {
            item.kind
        };
        let text = format!(
            " {} {}{}{}",
            marker,
            label,
            " ".repeat(label_limit.saturating_sub(width(&label)) + 2),
            tail
        );
        let text = clipped(&text, inner);
        let padded = format!("{text}{}", " ".repeat(inner.saturating_sub(width(&text))));
        let content = if start + index == selected {
            selection(&padded)
        } else {
            format!(
                " {} {}{}{}{}",
                paint(TEAL, &item.kind.to_string()),
                paint(LAVENDER, &label),
                " ".repeat(label_limit.saturating_sub(width(&label)) + 2),
                tail_colored,
                " ".repeat(inner.saturating_sub(width(&text)))
            )
        };
        rows.push(format!(
            "{indent}{}{content}{}",
            paint(BORDER, "│"),
            paint(BORDER, "│")
        ));
    }
    for index in shown..slots {
        let status = wrapped_notice
            .get(index - shown)
            .map(String::as_str)
            .unwrap_or("");
        let text = clipped(&format!("  {status}"), inner);
        rows.push(format!(
            "{indent}{}{}{}{}",
            paint(BORDER, "│"),
            paint(MUTED, &text),
            " ".repeat(inner.saturating_sub(width(&text))),
            paint(BORDER, "│")
        ));
    }
    let footer = if (completion.needs_categories || shown < completion.suggestions.len())
        && !completion.suggestions.is_empty()
    {
        clipped(
            &format!(
                " {}–{} of {} · ↑↓ more ",
                start + 1,
                start + shown,
                completion.suggestions.len()
            ),
            inner,
        )
    } else {
        String::new()
    };
    rows.push(format!(
        "{indent}{}",
        paint(
            BORDER,
            &format!(
                "╰{}{}╯",
                footer,
                "─".repeat(inner.saturating_sub(width(&footer)))
            )
        )
    ));
    rows
}

fn apply_reserved_rows(rows: &mut Vec<String>, reserved: &mut usize, max_rows: usize) {
    rows.truncate(max_rows);
    // Keep the tallest popup block seen in this session so neither filtering
    // nor running a command collapses the space below the prompt and shifts the screen.
    *reserved = (*reserved).max(rows.len()).min(max_rows);
    rows.resize(*reserved, String::new());
}

fn draw(
    editor: &Editor,
    completion: &Completion,
    cache: &CategoryCache,
    transcript: &Transcript,
    reserved: &mut usize,
) -> io::Result<()> {
    let (columns, height) = terminal::size().unwrap_or((80, 24));
    let height = usize::from(height).max(1);
    let full_width = usize::from(columns);
    let columns = full_width.saturating_sub(1).max(1);
    let prompt = clipped(PROMPT, columns.saturating_sub(1));
    let prompt_width = width(&prompt);
    let available = columns.saturating_sub(prompt_width).max(1);
    let (offset, displayed) = viewport(&editor.input, editor.cursor, available);
    let mut hints = Vec::new();
    if let Some(hint) = &completion.hint {
        for part in wrap_notice(hint, available) {
            hints.push(format!(
                "{}{}",
                " ".repeat(prompt_width),
                paint(if completion.sort_hint { MUTED } else { TEAL }, &part)
            ));
        }
    }
    let mut panel = completion.clone();
    if panel.needs_categories || panel.needs_packs {
        panel.needs_categories = true;
        panel.category_status = if cache.pending.is_some() {
            Some(if panel.needs_packs {
                cache.progress.map_or_else(
                    || "Loading packs…".to_owned(),
                    |(completed, total)| format!("Loading packs · {completed}/{total} categories"),
                )
            } else {
                "Loading categories…".to_owned()
            })
        } else {
            cache.error.clone()
        };
    }
    if let Some(message) = &editor.message {
        for part in wrap_notice(message, available) {
            hints.push(format!(
                "{}{}",
                " ".repeat(prompt_width),
                paint("232;179;115", &part)
            ));
        }
    }
    hints.truncate(height.saturating_sub(2));
    let mut rows = dropdown(
        &panel,
        editor.selected,
        &editor.input,
        offset,
        columns,
        height.saturating_sub(hints.len() + 2),
    );
    rows.extend(hints);
    apply_reserved_rows(&mut rows, reserved, height.saturating_sub(1));

    let prompt_line = format!(
        "{}{}",
        paint(TEAL, &prompt),
        if editor.all_selected {
            selection(&displayed)
        } else {
            command_colors(&displayed)
        }
    );
    // Transcript, prompt and dropdown form one scrollable column of lines.
    let transcript_len = transcript.wrapped_len(columns, false);
    let prompt_index = transcript_len;
    let chrome_len = 1 + rows.len();
    let total = transcript_len + chrome_len;
    transcript.chrome.set(chrome_len);
    let end = total - transcript.scroll.min(total.saturating_sub(height));
    let start = end.saturating_sub(height);
    let mut visible: Vec<String> = transcript
        .copy_range(
            columns,
            false,
            start.min(transcript_len),
            end.min(transcript_len),
        )
        .into_iter()
        .map(|(line, _)| line)
        .collect();
    if (start..end).contains(&prompt_index) {
        visible.push(prompt_line);
    }
    let rows_start = start.saturating_sub(prompt_index + 1);
    let rows_end = end.saturating_sub(prompt_index + 1).min(rows.len());
    if rows_start < rows_end {
        visible.extend(
            rows.into_iter()
                .skip(rows_start)
                .take(rows_end - rows_start),
        );
    }

    let mut frame: Vec<u8> = Vec::with_capacity(4096);
    queue!(frame, BeginSynchronizedUpdate, Hide)?;
    for (row, line) in visible.iter().enumerate() {
        queue!(frame, MoveTo(0, row as u16))?;
        write!(frame, "{line}")?;
        queue!(frame, Clear(ClearType::UntilNewLine))?;
    }
    if visible.len() < height {
        queue!(
            frame,
            MoveTo(0, visible.len() as u16),
            Clear(ClearType::FromCursorDown)
        )?;
    }
    // Show the cursor only while the prompt is on screen.
    if (start..end).contains(&prompt_index) {
        queue!(
            frame,
            MoveTo(
                (prompt_width + width(&editor.input[offset..editor.cursor])) as u16,
                (prompt_index - start) as u16
            ),
            Show
        )?;
    }
    queue!(frame, EndSynchronizedUpdate)?;
    let mut output = io::stdout().lock();
    output.write_all(&frame)?;
    output.flush()
}

fn format_clap_error(error: &clap::Error) -> String {
    let rendered = error.render().to_string();
    let lines: Vec<&str> = rendered
        .lines()
        .take_while(|line| !line.trim().is_empty())
        .collect();
    let Some(first) = lines.first() else {
        return "Invalid command".into();
    };
    let head = first.trim().trim_start_matches("error: ");
    let details: Vec<&str> = lines[1..]
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect();
    if details.is_empty() {
        head.to_owned()
    } else if head.ends_with(':') {
        format!("{head} {}", details.join(", "))
    } else {
        format!("{head} ({})", details.join("; "))
    }
}

/// Tokenize once and share the words: parsing validates them, dispatch
/// reuses the same vector instead of tokenizing the line a second time.
fn parse_line(input: &str) -> std::result::Result<(Args, Vec<String>), ParseError> {
    let mut words = script::words(input).map_err(ParseError::Message)?;
    if words.first().is_some_and(|word| word == "ncell") {
        words.remove(0);
    }
    // There is no interactive subcommand anymore: bare `ncell` opens the
    // shell, so both spellings are answered here instead of spawning a child.
    if words.is_empty() || words.first().is_some_and(|word| word == "interactive") {
        return Err(ParseError::Message(
            "Already in interactive mode; type exit to return to your shell".into(),
        ));
    }
    let args = Args::try_parse_from(std::iter::once("ncell".to_owned()).chain(words.clone()))
        .map_err(|error| {
            if matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) {
                ParseError::Display(error.to_string())
            } else {
                ParseError::Message(format_clap_error(&error))
            }
        })?;
    super::validate_args(&args).map_err(ParseError::Message)?;
    Ok((args, words))
}
enum ParseError {
    Message(String),
    Display(String),
}
fn fail(error: io::Error) -> Error {
    Error::Script(format!("Interactive terminal: {error}"))
}

fn update_installed(lines: &[String], current_line: &str) -> bool {
    let contains_update = |text: &str| {
        text.contains("Successfully updated to ")
            || (text.contains("\"status\"") && text.contains("\"updated\""))
    };
    lines.iter().any(|line| contains_update(line)) || contains_update(current_line)
}

pub(super) fn run(runtime: &mut Runtime, json: bool) -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(Error::InvalidInput(
            "Interactive mode requires a terminal; use ordinary ncell commands for pipes and scripts",
        ));
    }
    if json {
        return Err(Error::InvalidInput(
            "Use --json on commands inside interactive mode",
        ));
    }
    let mut guard = TerminalGuard::enter().map_err(fail)?;
    let current_exe = std::env::current_exe().map_err(fail)?;
    // Raw mode is off while a command runs, so Ctrl+C is a real signal. Swallow it here;
    // the child shares the console and still dies from it, which ends the capture loop.
    let _ = ctrlc::set_handler(|| {});
    let mut transcript = Transcript::default();
    transcript.push_str(&banner());
    let mut editor = Editor::default();
    let completer = Completer::new();
    let mut categories = CategoryCache::default();
    let mut packs = CategoryCache::default();
    let mut reserved = 0usize;
    let mut dirty = true;
    let mut smooth_scroll = SmoothScroll::default();
    loop {
        dirty |= categories.poll();
        dirty |= packs.poll();
        let mut completion = editor.completion(&completer, &categories.values);
        if completion.needs_packs {
            dirty |= packs.load(runtime, true);
            completion.suggestions = completion::pack_suggestions(
                &packs.values,
                &completion.pack_query,
                completion.pack_category,
            );
        }
        if completion.needs_categories {
            dirty |= categories.load(runtime, false);
        }
        dirty |= step_prompt_scroll(&mut transcript, &mut smooth_scroll, Instant::now());
        if dirty {
            draw(
                &editor,
                &completion,
                if completion.needs_packs {
                    &packs
                } else {
                    &categories
                },
                &transcript,
                &mut reserved,
            )
            .map_err(fail)?;
            dirty = false;
        }
        let wait = smooth_scroll.next_wait(Instant::now());
        if !event::poll(wait).map_err(fail)? {
            continue;
        }
        let mut action = Action::Continue;
        while event::poll(Duration::ZERO).map_err(fail)? {
            let event = event::read().map_err(fail)?;
            if matches!(
                event,
                Event::Key(KeyEvent {
                    kind: KeyEventKind::Release,
                    ..
                })
            ) {
                continue;
            }
            if let Event::Mouse(mouse) = &event
                && !matches!(
                    mouse.kind,
                    MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                )
            {
                continue;
            }
            action = match event {
                Event::Key(key) if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) => {
                    let (_, height) = view_size();
                    let page = height.saturating_sub(2).max(1) as isize;
                    smooth_scroll.queue_page(if key.code == KeyCode::PageUp {
                        page
                    } else {
                        -page
                    });
                    Action::Continue
                }
                Event::Mouse(mouse) => {
                    let delta = if mouse.kind == MouseEventKind::ScrollUp {
                        3
                    } else {
                        -3
                    };
                    smooth_scroll.queue_wheel(delta, Instant::now());
                    Action::Continue
                }
                Event::Key(key) => {
                    smooth_scroll.reset();
                    transcript.scroll = 0;
                    dirty = true;
                    if categories.error.is_some() && suggestion_shortcut(key) {
                        categories.invalidate();
                    }
                    if packs.error.is_some() && suggestion_shortcut(key) {
                        packs.invalidate();
                    }
                    editor.key(key, &completion)
                }
                Event::Paste(text) => {
                    smooth_scroll.reset();
                    transcript.scroll = 0;
                    dirty = true;
                    let text = text
                        .chars()
                        .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
                        .filter(|ch| !ncell_cli::text::is_unsafe_char(*ch))
                        .collect::<String>();
                    editor.insert(&text);
                    Action::Continue
                }
                Event::Resize(..) => {
                    dirty = true;
                    Action::Continue
                }
                _ => Action::Continue,
            };
            if action != Action::Continue {
                break;
            }
        }
        if step_prompt_scroll(&mut transcript, &mut smooth_scroll, Instant::now()) {
            dirty = true;
        }
        if action == Action::Continue {
            continue;
        }
        if action == Action::Exit {
            guard.pause().map_err(fail)?;
            return Ok(());
        }
        if action == Action::Clear {
            transcript = Transcript::default();
            transcript.push_str(&banner());
            editor.submitted();
            reserved = 0;
            continue;
        }
        let parsed = match parse_line(&editor.input) {
            Err(ParseError::Message(message)) => {
                editor.message = Some(message);
                continue;
            }
            value => value,
        };
        let before_wrapped = transcript.wrapped_len(view_size().0, false);
        transcript.push_str(&format!(
            "{}{}\n\n",
            paint(TEAL, PROMPT),
            command_colors(&editor.input)
        ));
        match parsed {
            Ok((args, words)) => {
                let invalidate = matches!(
                    &args.command,
                    Some(
                        Command::Login { .. }
                            | Command::Account { .. }
                            | Command::Logout
                            | Command::Refresh
                            | Command::Script { .. }
                    )
                );
                let is_subscribe = matches!(
                    &args.command,
                    Some(Command::Plans {
                        action: Some(super::PlanCommand::Subscribe { .. }),
                        ..
                    })
                );
                let external_editor = matches!(
                    &args.command,
                    Some(Command::Script {
                        action: super::script::ScriptCommand::Edit { .. }
                            | super::script::ScriptCommand::Create { .. }
                    })
                );
                if external_editor {
                    guard.pause().map_err(fail)?;
                }
                let scripted = matches!(&args.command, Some(Command::Script { .. }));
                let is_update = args.update || matches!(&args.command, Some(Command::Update));
                let before_lines = transcript.lines.len();
                let succeeded = match run_captured(
                    &current_exe,
                    &words,
                    &mut transcript,
                    reserved,
                    before_wrapped,
                    &mut smooth_scroll,
                    !external_editor,
                ) {
                    Err(error) => {
                        transcript.push_str(&format!("Error: {error}\n"));
                        false
                    }
                    Ok(succeeded) => succeeded,
                };
                if succeeded
                    && is_update
                    && update_installed(
                        &transcript.lines[before_lines.min(transcript.lines.len())..],
                        &transcript.current,
                    )
                {
                    transcript.push_str(
                        "Please exit and restart interactive mode to use the new version.\n",
                    );
                }
                if invalidate && (scripted || succeeded) {
                    categories.invalidate();
                    packs.invalidate();
                } else if is_subscribe && succeeded {
                    packs.invalidate();
                }
            }
            Err(ParseError::Display(output)) => transcript.push_str(&output),
            // The Message case already continued above; treat a stray one as a notice.
            Err(ParseError::Message(message)) => editor.message = Some(message),
        }
        let run_end_wrapped = transcript.wrapped_len(view_size().0, true);
        transcript.push_str("\n");
        let after_wrapped = transcript.wrapped_len(view_size().0, false);
        reserved = consume_reserved(reserved, after_wrapped.saturating_sub(before_wrapped));
        if transcript.scroll > 0 {
            let total_after = after_wrapped + 1 + reserved;
            transcript.scroll += total_after.saturating_sub(run_end_wrapped);
        }
        editor.submitted();
        // Do not interpret the Enter/keyup left by an OTP or external editor as a new command.
        while event::poll(Duration::ZERO).map_err(fail)? {
            let _ = event::read().map_err(fail)?;
        }
        guard.resume().map_err(fail)?;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/interactive.rs"]
mod tests;
