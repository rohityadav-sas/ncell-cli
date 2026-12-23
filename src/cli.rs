mod extra;
mod interactive;
mod script;
use clap::builder::styling::{AnsiColor, Style};
use clap::{Parser, Subcommand};
use extra::{
    GiftCommand, HistoryCommand, RechargeCommand, RewardzCommand, RoamingCommand, SaapatiCommand,
    ShakeCommand, SimCommand, TransferCommand, UsageCommand,
};
use ncell_cli::{
    api::{CATEGORY_TTL_SECS, Client},
    auth::{AuthService, normalize_number},
    error::{Error, Result},
    session::{Account, FileStore, SessionStore},
};
use serde_json::{Value, json};
use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

const DOCS_URL: &str = env!("CARGO_PKG_HOMEPAGE");
const _: () = assert!(
    !DOCS_URL.is_empty(),
    "Set package.homepage in Cargo.toml to the online documentation URL"
);

#[derive(Parser, Clone)]
#[command(
    name = "ncell-cli",
    bin_name = "ncell",
    version,
    about = "Ncell account CLI",
    disable_help_flag = true,
    disable_version_flag = true
)]
pub struct Args {
    /// Print help
    #[arg(long, global = true, action = clap::ArgAction::Help)]
    pub help: Option<bool>,
    /// Print version
    #[arg(long, action = clap::ArgAction::Version)]
    pub version: Option<bool>,
    /// Check for updates and install the latest release
    #[arg(short = 'U', long)]
    pub update: bool,
    /// Print structured JSON output
    #[arg(long, global = true)]
    pub json: bool,
    /// Omit the subcommand to open the interactive shell.
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Clone)]
enum Command {
    /// Manage reusable scripts
    Script {
        #[command(subcommand)]
        action: script::ScriptCommand,
    },
    /// Request an OTP and log in
    Login {
        number: String,
        #[arg(long, help = "Continue a pending login with your OTP")]
        verify: bool,
    },
    /// Manage saved accounts
    Account {
        #[command(subcommand)]
        action: AccountCommand,
    },
    /// Show session status
    Status,
    /// Remove the active account
    Logout,
    /// Query balance, data, voice and SMS
    Balance,
    /// Owner Information
    Profile,
    /// Game status, rewards and leaderboard
    Game {
        #[command(subcommand)]
        action: GameCommand,
    },
    /// Send SMS
    Sms {
        #[command(subcommand)]
        action: SmsCommand,
    },
    /// Browse, search and subscribe to plans
    #[command(args_conflicts_with_subcommands = true)]
    Plans {
        /// Plan ID to inspect full details and description
        id: Option<u64>,
        #[command(flatten)]
        options: PlanOptions,
        #[command(subcommand)]
        action: Option<PlanCommand>,
    },
    /// Rotate tokens
    Refresh,
    /// SIM services, PAYG, and blocking
    Sim {
        #[command(subcommand)]
        action: SimCommand,
    },
    /// Usage summary and CDR details
    Usage {
        /// Lookback days (1-30)
        #[arg(long, default_value_t = 7)]
        days: u64,
        #[command(subcommand)]
        action: Option<UsageCommand>,
    },
    /// Pack, recharge, transfer, missed calls
    History {
        #[command(subcommand)]
        action: HistoryCommand,
    },
    /// Ncell Saapati loans
    Saapati {
        #[command(subcommand)]
        action: Option<SaapatiCommand>,
    },
    /// Balance transfer and Credit Me
    Transfer {
        #[command(subcommand)]
        action: TransferCommand,
    },
    /// Gift packs and vouchers
    Gift {
        #[command(subcommand)]
        action: GiftCommand,
    },
    /// Card and online recharge
    Recharge {
        #[command(subcommand)]
        action: RechargeCommand,
    },
    /// Ncell Rewardz loyalty program
    Rewardz {
        #[command(subcommand)]
        action: Option<RewardzCommand>,
    },
    /// Find Ncell Center locations
    Centers { query: Option<String> },
    /// International roaming countries and tariffs
    Roaming {
        #[command(subcommand)]
        action: RoamingCommand,
    },
    /// Shake & Win surprise offers
    Shake {
        #[command(subcommand)]
        action: Option<ShakeCommand>,
    },
    /// Open documentation
    Docs,
    /// Check for updates and install the latest release
    Update,
}

#[derive(Subcommand, Clone)]
enum AccountCommand {
    /// Save an account without switching
    Add {
        number: String,
        #[arg(long, help = "Continue a pending login with your OTP")]
        verify: bool,
    },
    /// Remove a saved account locally
    Remove { number: String },
    /// List saved accounts
    List,
    /// Switch to a saved or server-linked secondary account
    Switch { number: String },
    /// List primary and server-linked secondary numbers
    Linked,
    /// Link a secondary/supplementary Ncell number
    Link {
        number: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Unlink a secondary/supplementary Ncell number
    Unlink {
        number: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// Rename your account display nickname
    Rename { name: String },
}

#[derive(clap::Args, Clone)]
struct PlanOptions {
    /// Sort by a column
    #[arg(long, value_delimiter = ',', value_parser = parse_sort, default_value = "price", value_name = "FIELD[:asc|desc],...")]
    sort: Vec<(Sort, bool)>,
    /// Bypass the 5-minute local plan cache
    #[arg(long)]
    refresh: bool,
}

#[derive(Subcommand, Clone)]
enum PlanCommand {
    /// Search plans across all categories
    Search {
        keyword: String,
        #[command(flatten)]
        options: PlanOptions,
    },
    /// Subscribe to a plan
    Subscribe {
        id: String,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without spending anything
        #[arg(long)]
        dry_run: bool,
    },
    /// List server-synced favorite plans
    Favorites,
    /// Toggle a plan as favorite by ID
    Favorite { id: String },
}

#[derive(Subcommand, Clone)]
enum SmsCommand {
    /// Send a free SMS to a Ncell number
    SendFree { number: String, text: String },
    /// Check remaining daily free SMS quota
    #[command(visible_alias = "remaining")]
    Status,
}

#[derive(Subcommand, Clone)]
enum GameCommand {
    /// Play spin game
    Spin(GamePlayOptions),
    /// Play scratch game
    Scratch(GamePlayOptions),
    /// Play math game
    Math(GamePlayOptions),
    /// Play Ncell Runner game
    Runner(GamePlayOptions),
    /// Show weekly ranks, performance and prizes
    Ranks,
    /// List game tasks, rewards and current progress
    Status,
    /// Claim daily check-in reward
    CheckIn,
    /// Claim tasks
    ClaimTask {
        #[arg(required = true, value_delimiter = ',', num_args = 1.., value_parser = parse_task_id)]
        ids: Vec<TaskId>,
    },
}

#[derive(clap::Args, Clone)]
struct GamePlayOptions {
    /// Number of games to play
    #[arg(long, default_value = "1", value_parser = parse_count)]
    count: Count,
    /// Wait between games (e.g. 5s, 2m, 1h)
    #[arg(long, default_value = "0", value_parser = parse_delay)]
    delay: Duration,
}

/// How many entries to play: a fixed number, or every token in the wallet.
/// Parsing once here means the game loop never re-parses or unwraps.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Count {
    N(u64),
    All,
}

fn parse_count(value: &str) -> std::result::Result<Count, String> {
    if value == "all" {
        Ok(Count::All)
    } else {
        value
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .map(Count::N)
            .ok_or_else(|| "Count must be a positive integer or all".into())
    }
}

/// One task selector: a single "all" or one numeric task ID.
/// `all` mixed with IDs is still rejected by `validate_args`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskId {
    All,
    Id(u64),
}

fn parse_task_id(value: &str) -> std::result::Result<TaskId, String> {
    if value == "all" {
        Ok(TaskId::All)
    } else {
        value
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .map(TaskId::Id)
            .ok_or_else(|| "Task ID must be a positive integer or all".into())
    }
}
fn non_empty_arg(raw: &str, message: &'static str) -> std::result::Result<(), String> {
    if raw.trim().is_empty() {
        Err(message.into())
    } else {
        Ok(())
    }
}

fn validate_args(args: &Args) -> std::result::Result<(), String> {
    let Some(command) = &args.command else {
        return Ok(());
    };
    match command {
        Command::Login { number, .. }
        | Command::Account {
            action:
                AccountCommand::Add { number, .. }
                | AccountCommand::Remove { number }
                | AccountCommand::Switch { number }
                | AccountCommand::Link { number, .. }
                | AccountCommand::Unlink { number, .. },
        } => {
            normalize_number(number).map_err(|e| e.to_string())?;
        }
        Command::Account {
            action: AccountCommand::Rename { name },
        } => non_empty_arg(name, "Account name cannot be empty")?,
        Command::Plans {
            action: Some(PlanCommand::Favorite { id }),
            ..
        } => non_empty_arg(id, "Plan ID cannot be empty")?,
        Command::Sms {
            action: SmsCommand::SendFree { number, text },
        } => {
            normalize_number(number).map_err(|e| e.to_string())?;
            non_empty_arg(text, "SMS message cannot be empty")?;
        }
        Command::Plans {
            action: Some(PlanCommand::Search { keyword, .. }),
            ..
        } => non_empty_arg(keyword, "Search text cannot be empty")?,
        Command::Plans {
            action: Some(PlanCommand::Subscribe { id, .. }),
            ..
        } => non_empty_arg(id, "Plan ID cannot be empty")?,
        Command::Game {
            action: GameCommand::ClaimTask { ids },
        } if ids.contains(&TaskId::All) && ids.len() != 1 => {
            return Err("Use all alone, without task IDs".into());
        }
        _ => {}
    }
    extra::validate_command(command)
}
fn insufficient_tokens(error: &Error) -> bool {
    matches!(error, Error::CheckIn { status: 200, message, .. } if {
        let lower = message.trim().to_ascii_lowercase();
        lower == "insufficient tokens"
            || lower == "not enough points"
            || (lower.starts_with("need ") && lower.contains("play tokens"))
    })
}
fn claimable_ids(response: &Value) -> Result<Vec<u64>> {
    response["challenges"]
        .as_array()
        .ok_or(Error::InvalidResponse)?
        .iter()
        .filter(|task| {
            (task["completed"] == true || task["completed"] == 1)
                && (task["rewarded"] == false || task["rewarded"] == 0)
        })
        .map(|task| {
            task["id"]
                .as_u64()
                .or_else(|| task["id"].as_str()?.parse().ok())
                .filter(|id| *id > 0)
                .ok_or(Error::InvalidResponse)
        })
        .collect()
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Sort {
    Id,
    Price,
    Validity,
}

fn parse_sort(value: &str) -> std::result::Result<(Sort, bool), String> {
    let (field, direction) = value.split_once(':').unwrap_or((value, "asc"));
    let field = <Sort as clap::ValueEnum>::from_str(field, false)
        .map_err(|_| "Sort field must be id, price or validity".to_owned())?;
    match direction {
        "asc" => Ok((field, false)),
        "desc" => Ok((field, true)),
        _ => Err("Sort direction must be asc or desc".into()),
    }
}

fn parse_delay(value: &str) -> std::result::Result<Duration, String> {
    let (number, multiplier) = match value.as_bytes().last() {
        Some(b's') => (&value[..value.len() - 1], 1.0),
        Some(b'm') => (&value[..value.len() - 1], 60.0),
        Some(b'h') => (&value[..value.len() - 1], 3600.0),
        _ => (value, 1.0),
    };
    number
        .parse::<f64>()
        .ok()
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .and_then(|seconds| Duration::try_from_secs_f64(seconds * multiplier).ok())
        .ok_or_else(|| "Delay must be a nonnegative duration: 1.5, 1.5s, 2m, or 1.5h".into())
}

#[derive(Default)]
struct Runtime {
    client: Option<Client>,
    game: Option<(String, Instant, ncell_cli::api::GameSession)>,
}
impl Runtime {
    fn client(&mut self) -> Result<Client> {
        if self.client.is_none() {
            self.client = Some(Client::new()?);
        }
        Ok(self
            .client
            .as_ref()
            .expect("game client was just created")
            .clone())
    }
    fn game(&mut self) -> Result<&mut ncell_cli::api::GameSession> {
        let client = self.client()?;
        let session = FileStore::new()?.load()?.ok_or(Error::NotLoggedIn)?;
        let account = session.account().ok_or(Error::NotLoggedIn)?;
        // Cache key carries no secrets: rotation changes the save time,
        // which is enough to invalidate the cached game session.
        let identity = format!(
            "{}:{}:{}",
            account.msisdn,
            account.device_id,
            account
                .token_saved_at
                .map(|saved| saved.to_rfc3339())
                .unwrap_or_default()
        );
        self.cached_game(identity, || {
            let (url, identity) = AuthService::new(client, FileStore::new()?).authenticated(
                |client, account, device| {
                    let saved = account
                        .token_saved_at
                        .map(|saved| saved.to_rfc3339())
                        .unwrap_or_default();
                    Ok((
                        client.check_in_url(&account.msisdn, &account.access_token)?,
                        format!("{}:{}:{saved}", account.msisdn, device),
                    ))
                },
            )?;
            Ok((identity, ncell_cli::api::GameSession::open(&url)?))
        })
    }
    fn cached_game(
        &mut self,
        identity: String,
        create: impl FnOnce() -> Result<(String, ncell_cli::api::GameSession)>,
    ) -> Result<&mut ncell_cli::api::GameSession> {
        if self.game.as_ref().is_none_or(|(key, created, game)| {
            key != &identity
                || created.elapsed() >= Duration::from_secs(CATEGORY_TTL_SECS)
                || game.tokens.is_none()
        }) {
            let (identity, session) = create()?;
            self.game = Some((identity, Instant::now(), session));
        }
        Ok(&mut self.game.as_mut().expect("game session was just cached").2)
    }
}
pub fn run(args: Args) -> Result<()> {
    run_with(args, &mut Runtime::default())
}
fn run_with(args: Args, runtime: &mut Runtime) -> Result<()> {
    validate_args(&args).map_err(Error::Script)?;
    if args.update {
        return ncell_cli::update::run(None, args.json);
    }
    if matches!(
        &args.command,
        Some(
            Command::Login { .. }
                | Command::Logout
                | Command::Refresh
                | Command::Account {
                    action: AccountCommand::Add { .. }
                        | AccountCommand::Remove { .. }
                        | AccountCommand::Switch { .. },
                }
        )
    ) {
        runtime.game = None;
    }
    let Some(command) = args.command else {
        return interactive::run(runtime, args.json);
    };
    match command {
        Command::Script { action } => return script::run(action, args.json, runtime),
        Command::Sim { action } => return extra::handle_sim(runtime, action, args.json),
        Command::Usage { days, action } => {
            return extra::handle_usage(runtime, days, action, args.json);
        }
        Command::History { action } => return extra::handle_history(runtime, action, args.json),
        Command::Saapati { action } => return extra::handle_saapati(runtime, action, args.json),
        Command::Transfer { action } => {
            return extra::handle_transfer(runtime, action, args.json);
        }
        Command::Gift { action } => return extra::handle_gift(runtime, action, args.json),
        Command::Recharge { action } => {
            return extra::handle_recharge(runtime, action, args.json);
        }
        Command::Rewardz { action } => return extra::handle_rewardz(runtime, action, args.json),
        Command::Centers { query } => return extra::handle_centers(runtime, query, args.json),
        Command::Roaming { action } => return extra::handle_roaming(runtime, action, args.json),
        Command::Shake { action } => return extra::handle_shake(runtime, action, args.json),
        Command::Game { action } => {
            let game = runtime.game()?;
            let scratch = matches!(action, GameCommand::Scratch(_));
            let math = matches!(action, GameCommand::Math(_));
            let runner = matches!(action, GameCommand::Runner(_));
            let id = match action {
                GameCommand::Spin(GamePlayOptions { count, delay })
                | GameCommand::Scratch(GamePlayOptions { count, delay })
                | GameCommand::Math(GamePlayOptions { count, delay })
                | GameCommand::Runner(GamePlayOptions { count, delay }) => {
                    let all = matches!(count, Count::All);
                    let count = match count {
                        Count::All => 0,
                        Count::N(n) => n,
                    };
                    let cost = game.game_cost(if runner {
                        "runner"
                    } else if math {
                        "math"
                    } else if scratch {
                        "scratch"
                    } else {
                        "spin"
                    });
                    let mut balance = game.tokens;
                    for index in 0u64.. {
                        if !all && index >= count {
                            break;
                        }
                        let total = if all {
                            let remaining = balance.ok_or(Error::InvalidInput(
                                "Game page did not provide the token balance",
                            ))?;
                            let total = affordable_games(index, remaining, cost);
                            if total == index {
                                output(
                                    args.json,
                                    json!({"stop":"insufficient_tokens","games":index}),
                                    "No tokens left for another game.",
                                );
                                return Ok(());
                            }
                            total
                        } else {
                            count
                        };
                        if index > 0 {
                            wait_between_games(delay, !args.json)?;
                        }
                        let repeated = all || count > 1;
                        // Spin and scratch print one claim-style line per game,
                        // while math and runner stream multi-step progress tables.
                        if (math || runner) && repeated {
                            if args.json {
                                script::emit_json(json!({"event":"game_start", "game":index + 1,
                                    "total":total}));
                            } else {
                                if index > 0 {
                                    println!();
                                }
                                let progress = AnsiColor::Cyan.on_default().bold();
                                let label = format!("Game {} of {total}", index + 1);
                                anstream::println!("{progress}{label}{progress:#}\n");
                                flush_stdout()?;
                            }
                        }
                        if runner {
                            if !args.json {
                                println!(
                                    "{:>5}  {:>6}  {:>5}  {:>5}  {:>5}  {:>5}",
                                    "Zone", "Ticks", "Jumps", "Coins", "Bonus", "Lives"
                                );
                                println!("{}", "-".repeat(41));
                            }
                            let result = game.runner(
                                |item| {
                                    let zone = format!("{}/{}", item["zone"], item["total_zones"]);
                                    let message = format!(
                                        "{:>5}  {:>6}  {:>5}  {:>5}  {:>5}  {:>5}",
                                        zone,
                                        formatted_number(&item["ticks"]),
                                        formatted_number(&item["jumps"]),
                                        formatted_number(&item["coins"]),
                                        formatted_number(&item["bonus"]),
                                        formatted_number(&item["lives"])
                                    );
                                    output(args.json, item.clone(), message);
                                    let _ = io::stdout().flush();
                                },
                                |zone, total_zones, segment_delay| {
                                    wait_for_runner_zone(
                                        zone,
                                        total_zones,
                                        segment_delay,
                                        !args.json,
                                    )
                                },
                            );
                            let response = match result {
                                Err(error) if all && insufficient_tokens(&error) => {
                                    output(
                                        args.json,
                                        json!({"stop":"insufficient_tokens","games":index}),
                                        "No tokens left for another game.",
                                    );
                                    return Ok(());
                                }
                                result => result?,
                            };
                            balance = response["stats"]["game_tokens"]
                                .as_u64()
                                .or_else(|| balance.map(|tokens| tokens.saturating_sub(cost)));
                            game.tokens = balance;
                            let message = runner_summary(&response);
                            output(args.json, response, message);
                            flush_stdout()?;
                            continue;
                        }
                        if math {
                            if !args.json {
                                println!(
                                    "{:>5}  {:<28}  {:>6}  {:<7}  {:>5}",
                                    "Level", "Question", "Answer", "Result", "Score"
                                );
                                println!("{}", "-".repeat(59));
                            }
                            let result = game.math(
                                |item| {
                                    let message = format!(
                                        "{:>5}  {:<28}  {:>6}  {:<7}  {:>5}",
                                        formatted_number(&item["level"]),
                                        text(&item["question"]),
                                        text(&item["answer"]),
                                        text(&item["response"]["result"]),
                                        formatted_number(
                                            item["response"]
                                                .get("score")
                                                .unwrap_or(&item["response"]["total_score"])
                                        )
                                    );
                                    output(args.json, item.clone(), message);
                                    let _ = io::stdout().flush();
                                },
                                |question| {
                                    // Auto-solve failed and there is no keyboard to ask:
                                    // fail here instead of hanging on stdin under cron or --json.
                                    if !stdin_is_interactive() {
                                        return Err(Error::InvalidInput(
                                            "Math question needs a manual answer but stdin is not interactive",
                                        ));
                                    }
                                    manual_math_answer(
                                        question,
                                        &mut io::stdin().lock(),
                                        &mut io::stderr().lock(),
                                    )
                                },
                                |level, question_delay| {
                                    wait_for_math_question(level, question_delay, !args.json)
                                },
                            );
                            let response = match result {
                                Err(error) if all && insufficient_tokens(&error) => {
                                    output(
                                        args.json,
                                        json!({"stop":"insufficient_tokens","games":index}),
                                        "No tokens left for another game.",
                                    );
                                    return Ok(());
                                }
                                result => result?,
                            };
                            balance = response["stats"]["game_tokens"]
                                .as_u64()
                                .or_else(|| balance.map(|tokens| tokens.saturating_sub(cost)));
                            game.tokens = balance;
                            let (won, message) = math_summary(&response);
                            output(args.json, response, message);
                            flush_stdout()?;
                            if !won {
                                return Err(Error::GameLost);
                            }
                            continue;
                        }
                        let response = if scratch { game.scratch() } else { game.spin() };
                        let response = match response {
                            Err(error) if all && insufficient_tokens(&error) => {
                                output(
                                    args.json,
                                    json!({"stop":"insufficient_tokens","games":index}),
                                    "No tokens left for another game.",
                                );
                                return Ok(());
                            }
                            result => result?,
                        };
                        let label = if scratch { "Scratch" } else { "Spin" };
                        let legacy_tokens = if scratch {
                            "points_remaining"
                        } else {
                            "new_token_balance"
                        };
                        let tokens_val = if !response["stats"]["game_tokens"].is_null() {
                            &response["stats"]["game_tokens"]
                        } else {
                            &response[legacy_tokens]
                        };
                        let weekly_val = if !response["stats"]["weekly_points"].is_null() {
                            &response["stats"]["weekly_points"]
                        } else {
                            &response["new_week_points"]
                        };
                        let reward_val = match &response["value"] {
                            Value::String(s) => clean(s).into_owned(),
                            other => other.to_string(),
                        };
                        balance = tokens_val.as_u64();
                        game.tokens = balance;
                        let message = format!(
                            "{label} {} completed. Reward awarded: {}. Game tokens: {}. Weekly points: {}.",
                            index + 1,
                            reward_val,
                            tokens_val,
                            weekly_val
                        );
                        output(args.json, response, message);
                        flush_stdout()?;
                    }
                    return Ok(());
                }
                GameCommand::Ranks => {
                    let response = game.ranks()?;
                    if args.json {
                        script::emit_json(response);
                    } else {
                        print_ranks(&response);
                    }
                    return Ok(());
                }
                GameCommand::Status => {
                    let response = game.tasks()?;
                    if args.json {
                        script::emit_json(response);
                    } else {
                        print_tasks(&response)?;
                    }
                    return Ok(());
                }
                GameCommand::CheckIn => Vec::new(),
                GameCommand::ClaimTask { ids } => {
                    if ids == [TaskId::All] {
                        let ids = claimable_ids(&game.tasks()?)?;
                        if ids.is_empty() {
                            output(
                                args.json,
                                json!({"claimed":[]}),
                                "No tasks available to claim.",
                            );
                            return Ok(());
                        }
                        ids
                    } else {
                        // `validate_args` already rejected a lone "all" mixed with IDs.
                        let mut unique = Vec::new();
                        for id in &ids {
                            if let TaskId::Id(n) = id
                                && !unique.contains(n)
                            {
                                unique.push(*n);
                            }
                        }
                        unique
                    }
                }
            };
            let response = game.claim(
                &id,
                |item| {
                    if !args.json {
                        print_task(item);
                        let _ = io::stdout().flush();
                    }
                },
                |task_id, delay| wait_for_task(task_id, delay, !args.json),
            )?;
            if id.is_empty() {
                let message = if ncell_cli::api::already_checked_in(&response) {
                    "Already checked in today.".to_owned()
                } else {
                    format!(
                        "Check-in successful. Streak: {} {}. Weekly points: {}. Game tokens: {}.",
                        response["data"]["current_streak"],
                        if response["data"]["current_streak"] == 1 {
                            "day"
                        } else {
                            "days"
                        },
                        response["data"]["weekly_points"],
                        response["data"]["game_tokens"]
                    )
                };
                output(args.json, response, message);
            } else {
                let results = response.as_array().ok_or(Error::InvalidResponse)?;
                let failed = results.iter().any(|item| task_failed(&item["response"]));
                if failed {
                    return Err(Error::GameTasks {
                        response: Box::new(response),
                    });
                }
                if args.json {
                    script::emit_json(response);
                }
            }
        }
        Command::Sms { action } => match action {
            SmsCommand::SendFree {
                number,
                text: message,
            } => {
                let target = normalize_number(&number)?;
                let (mut response, remaining) =
                    authenticated(runtime.client()?, |client, account, _| {
                        let resp = client.send_free_sms(
                            &account.msisdn,
                            &account.access_token,
                            &number,
                            &message,
                        )?;
                        let rem = client
                            .balance(&account.msisdn, &account.access_token)
                            .ok()
                            .and_then(|bal| free_sms_remaining(&bal));
                        Ok((resp, rem))
                    })?;
                if args.json {
                    if let Some(rem) = remaining
                        && let Some(obj) = response.as_object_mut()
                    {
                        obj.insert("free_sms_remaining".into(), json!(rem));
                    }
                    script::emit_json(response);
                } else if let Some(rem) = remaining {
                    println!("SMS sent to {target} ({rem} / 10 free SMS remaining today).");
                } else {
                    println!("SMS sent to {target}.");
                }
            }
            SmsCommand::Status => {
                let remaining = authenticated(runtime.client()?, |client, account, _| {
                    let bal = client.balance(&account.msisdn, &account.access_token)?;
                    Ok(free_sms_remaining(&bal))
                })?;
                if args.json {
                    script::emit_json(json!({
                        "free_sms_remaining": remaining,
                        "daily_limit": 10,
                    }));
                } else if let Some(rem) = remaining {
                    if rem <= 10 {
                        println!("Free SMS remaining: {rem} / 10");
                    } else {
                        println!("Free SMS remaining: {rem}");
                    }
                } else {
                    println!("Free SMS remaining: unavailable");
                }
            }
        },
        Command::Plans {
            action: Some(PlanCommand::Subscribe { id, yes, dry_run }),
            ..
        } => {
            // Look up the plan first so the prompt can show its real name and price.
            let show_progress = !args.json && io::stderr().is_terminal();
            let plan = authenticated(runtime.client()?, |client, account, _| {
                let catalog = load_plans_catalog(
                    client,
                    &account.msisdn,
                    &account.access_token,
                    false,
                    show_progress,
                    "Loading plans",
                )?;
                catalog["availablePackages"]
                    .as_array()
                    .ok_or(Error::InvalidResponse)?
                    .iter()
                    .chain(catalog["bestOffers"].as_array().into_iter().flatten())
                    .find(|p| plan_id_matches(&p["id"], &id))
                    .cloned()
                    .ok_or(Error::InvalidInput("Plan ID not found"))
            })?;
            let name = text(&plan["displayInfo"]["displayName"]).trim().to_owned();
            let price = plan_price(&plan);
            if dry_run {
                output(
                    args.json,
                    json!({"dry_run": true, "id": id, "name": &name, "price": &price}),
                    format!("Would subscribe to {name} for {price}."),
                );
                return Ok(());
            }
            confirm_subscribe(&name, &price, yes)?;
            let response = authenticated(runtime.client()?, |client, account, device_id| {
                client.subscribe(&account.msisdn, &account.access_token, device_id, &plan)
            })?;
            if args.json {
                script::emit_json(response);
            } else {
                println!("Subscribed to {name}.");
            }
        }
        Command::Refresh => {
            AuthService::new(runtime.client()?, FileStore::new()?).refresh()?;
            output(
                args.json,
                json!({"refreshed": true, "session_saved": true, "mobile_sync_required": true}),
                "Tokens refreshed.",
            );
        }
        Command::Docs => {
            open_docs(DOCS_URL)?;
            output(
                args.json,
                json!({"opened": DOCS_URL}),
                format!("Opened documentation at {DOCS_URL}."),
            );
        }
        Command::Update => return ncell_cli::update::run(None, args.json),
        Command::Login { number, verify } => {
            login(runtime.client()?, &number, verify, true, args.json)?
        }
        Command::Account { action } => {
            let store = FileStore::new()?;
            let session = store.load()?.unwrap_or_default();
            match action {
                AccountCommand::Add { number, verify } => {
                    drop(store);
                    login(runtime.client()?, &number, verify, false, args.json)?;
                }
                AccountCommand::Remove { number } => {
                    let number = normalize_number(&number)?;
                    let active = store.update(|s| {
                        s.remove(&number)?;
                        Ok(s.active.clone())
                    })?;
                    output(
                        args.json,
                        json!({"removed_account":number,"active_account":active}),
                        format!("Removed {number}."),
                    );
                }
                AccountCommand::List => {
                    let accounts: Vec<_> = session
                        .accounts
                        .iter()
                        .map(|a| json!({"number": a.msisdn, "active": Some(&a.msisdn) == session.active.as_ref()}))
                        .collect();
                    if args.json {
                        output(true, json!(accounts), "");
                    } else if accounts.is_empty() {
                        println!("No saved accounts.");
                    } else {
                        println!("{:<12}  Status", "Number");
                        println!("{}", "-".repeat(20));
                        for account in accounts {
                            println!(
                                "{:<12}  {}",
                                text(&account["number"]),
                                if account["active"] == true {
                                    "Active"
                                } else {
                                    ""
                                }
                            );
                        }
                    }
                }
                AccountCommand::Switch { number } => {
                    let number = normalize_number(&number)?;
                    if store.update(|s| s.switch(&number)).is_ok() {
                        output(
                            args.json,
                            json!({"active_account": number, "source": "local"}),
                            format!("Switched to {number}."),
                        );
                    } else {
                        drop(store);
                        let (dev_id, resp) =
                            authenticated(runtime.client()?, |client, account, device_id| {
                                let r = client.switch_number(
                                    &account.msisdn,
                                    &account.access_token,
                                    device_id,
                                    &account.msisdn,
                                    &number,
                                )?;
                                Ok((device_id.to_owned(), r))
                            })?;
                        let access = resp["accessToken"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or(Error::InvalidResponse)?;
                        let refresh = resp["refreshToken"].as_str().map(str::to_owned);
                        let now = chrono::Utc::now();
                        let store = FileStore::new()?;
                        let switched = Account {
                            msisdn: number.clone(),
                            device_id: dev_id,
                            access_token: access.to_owned(),
                            refresh_token: refresh,
                            token_saved_at: Some(now),
                            access_token_expires_at: None,
                            authenticated_at: now,
                        };
                        store.update(|s| {
                            s.save_account(switched, true);
                            Ok(())
                        })?;
                        output(
                            args.json,
                            json!({"active_account": number, "source": "server_switch"}),
                            format!("Switched to linked secondary account {number}."),
                        );
                    }
                }
                AccountCommand::Linked => {
                    drop(store);
                    let (active_msisdn, profile) =
                        authenticated(runtime.client()?, |client, account, _| {
                            Ok((
                                account.msisdn.clone(),
                                client.profile(&account.msisdn, &account.access_token)?,
                            ))
                        })?;
                    extra::print_linked_accounts(&active_msisdn, &profile, args.json);
                }
                AccountCommand::Link {
                    number,
                    yes,
                    dry_run,
                } => {
                    drop(store);
                    let target = normalize_number(&number)?;
                    if dry_run {
                        output(
                            args.json,
                            json!({"dry_run": true, "action": "account_link", "number": target}),
                            format!("Would link secondary number {target}."),
                        );
                        return Ok(());
                    }
                    confirm_action(
                        &format!("Link secondary number {target}? [y/N] "),
                        yes,
                        "Refusing to link secondary number without --yes in non-interactive mode",
                        "Account link cancelled",
                    )?;
                    let resp = authenticated(runtime.client()?, |client, account, device_id| {
                        client.add_supplementary_number(
                            &account.msisdn,
                            &account.access_token,
                            device_id,
                            &target,
                        )
                    })?;
                    output(
                        args.json,
                        resp,
                        format!("Requested linking secondary number {target}."),
                    );
                }
                AccountCommand::Unlink {
                    number,
                    yes,
                    dry_run,
                } => {
                    drop(store);
                    let target = normalize_number(&number)?;
                    if dry_run {
                        output(
                            args.json,
                            json!({"dry_run": true, "action": "account_unlink", "number": target}),
                            format!("Would unlink secondary number {target}."),
                        );
                        return Ok(());
                    }
                    confirm_action(
                        &format!("Unlink secondary number {target}? [y/N] "),
                        yes,
                        "Refusing to unlink secondary number without --yes in non-interactive mode",
                        "Account unlink cancelled",
                    )?;
                    let resp = authenticated(runtime.client()?, |client, account, _| {
                        client.delete_supplementary_number(
                            &account.msisdn,
                            &account.access_token,
                            &target,
                        )
                    })?;
                    output(
                        args.json,
                        resp,
                        format!("Unlinked secondary number {target}."),
                    );
                }
                AccountCommand::Rename { name } => {
                    drop(store);
                    let trimmed = name.trim().to_owned();
                    let resp = authenticated(runtime.client()?, |client, account, _| {
                        client.edit_account_name(&account.msisdn, &account.access_token, &trimmed)
                    })?;
                    output(
                        args.json,
                        resp,
                        format!("Updated account name to '{trimmed}'."),
                    );
                }
            }
        }
        Command::Status => {
            let account = FileStore::new()?.load()?.and_then(|s| s.account().cloned());
            match account {
                Some(a) => output(
                    args.json,
                    json!({"logged_in": true, "msisdn": a.msisdn, "authenticated_at": a.authenticated_at, "token_saved_at": a.token_saved_at, "access_token_expires_at": a.access_token_expires_at, "token_validity_checked": false}),
                    format!(
                        "Account:       {}\nLogged in:     {}\nToken saved:   {}\nToken expires: {}",
                        a.msisdn,
                        status_date(&a.authenticated_at.to_rfc3339()),
                        a.token_saved_at
                            .map(|t| status_date(&t.to_rfc3339()))
                            .unwrap_or_else(|| "Unknown".into()),
                        a.access_token_expires_at
                            .as_deref()
                            .map(status_date)
                            .unwrap_or_else(|| "Unknown".into())
                    ),
                ),
                None => output(
                    args.json,
                    json!({"logged_in": false, "token_validity_checked": false}),
                    "Not logged in.",
                ),
            }
        }
        Command::Logout => {
            let store = FileStore::new()?;
            if let Ok(Some(acc)) = store.load().map(|s| s.and_then(|s| s.account().cloned()))
                && let Ok(client) = runtime.client()
            {
                let _ = client.logout_remote(&acc.access_token);
            }
            let active = store.update(|session| {
                session.logout();
                Ok(session.active.clone())
            })?;
            output(
                args.json,
                json!({"account_removed": true, "active_account": active}),
                "Active account removed. Run ncell account list to see remaining accounts.",
            );
        }
        Command::Plans {
            action: Some(PlanCommand::Favorites),
            ..
        } => {
            let resp = authenticated(runtime.client()?, |client, account, _| {
                client.favorites(&account.msisdn, &account.access_token)
            })?;
            extra::print_favorite_plans(&resp, args.json);
        }
        Command::Plans {
            action: Some(PlanCommand::Favorite { id }),
            options: PlanOptions { refresh, .. },
            ..
        } => {
            let show_progress = !args.json && io::stderr().is_terminal();
            let (name, resp) = authenticated(runtime.client()?, |client, account, _| {
                let catalog = load_plans_catalog(
                    client,
                    &account.msisdn,
                    &account.access_token,
                    refresh,
                    show_progress,
                    "Loading plans",
                )?;
                let plan = catalog["availablePackages"]
                    .as_array()
                    .ok_or(Error::InvalidResponse)?
                    .iter()
                    .chain(catalog["bestOffers"].as_array().into_iter().flatten())
                    .find(|plan| plan_id_matches(&plan["id"], &id))
                    .cloned()
                    .ok_or(Error::InvalidInput("Plan ID not found"))?;
                let label = text(&plan["displayInfo"]["displayName"]).trim().to_owned();
                let resp = client.toggle_favorite(&account.msisdn, &account.access_token, &plan)?;
                Ok((label, resp))
            })?;
            output(
                args.json,
                resp,
                format!("Toggled favorite for '{name}' (ID {id})."),
            );
        }
        Command::Plans {
            id: Some(id),
            options: PlanOptions { refresh, .. },
            action: None,
        } => {
            let id = id.to_string();
            let show_progress = !args.json && io::stderr().is_terminal();
            let plan = authenticated(runtime.client()?, |client, account, _| {
                let catalog = load_plans_catalog(
                    client,
                    &account.msisdn,
                    &account.access_token,
                    refresh,
                    show_progress,
                    "Loading plans",
                )?;
                catalog["availablePackages"]
                    .as_array()
                    .ok_or(Error::InvalidResponse)?
                    .iter()
                    .chain(catalog["bestOffers"].as_array().into_iter().flatten())
                    .find(|plan| plan_id_matches(&plan["id"], &id))
                    .cloned()
                    .ok_or(Error::InvalidInput("Plan ID not found"))
            })?;
            if args.json {
                script::emit_json(plan);
            } else {
                print_plan_details(&plan);
            }
        }
        command @ (Command::Balance | Command::Profile | Command::Plans { .. }) => {
            let profile = matches!(command, Command::Profile);
            let plans = matches!(command, Command::Plans { .. });
            let (plan_sort, keyword, plan_refresh) = match &command {
                Command::Plans {
                    action: Some(PlanCommand::Search { keyword, options }),
                    ..
                } => (
                    Some(options.sort.as_slice()),
                    keyword.as_str(),
                    options.refresh,
                ),
                Command::Plans { options, .. } => {
                    (Some(options.sort.as_slice()), "", options.refresh)
                }
                _ => (None, "", false),
            };
            if matches!(
                &command,
                Command::Plans {
                    action: Some(PlanCommand::Search { .. }),
                    ..
                }
            ) && keyword.trim().is_empty()
            {
                return Err(Error::InvalidInput("Search text cannot be empty"));
            }
            let show_progress = plans && !args.json && io::stderr().is_terminal();
            let progress_verb = if keyword.is_empty() {
                "Loading plans"
            } else {
                "Searching plans"
            };
            let (mut data, number) = authenticated(runtime.client()?, |client, account, _| {
                let data = if plans {
                    let catalog = load_plans_catalog(
                        client,
                        &account.msisdn,
                        &account.access_token,
                        plan_refresh,
                        show_progress,
                        progress_verb,
                    )?;
                    if keyword.is_empty() {
                        catalog
                    } else {
                        filter_plans_by_keyword(catalog, keyword)
                    }
                } else if profile {
                    client.profile(&account.msisdn, &account.access_token)?
                } else {
                    client.balance(&account.msisdn, &account.access_token)?
                };
                Ok((data, account.msisdn.clone()))
            })?;
            if let Some(sort) = plan_sort {
                let cmp = |a: &Value, b: &Value| {
                    sort.iter()
                        .map(|&(field, descending)| {
                            let order = sort_key(a, field).total_cmp(&sort_key(b, field));
                            if descending { order.reverse() } else { order }
                        })
                        .find(|order| !order.is_eq())
                        .unwrap_or(std::cmp::Ordering::Equal)
                };
                data["availablePackages"]
                    .as_array_mut()
                    .ok_or(Error::InvalidResponse)?
                    .sort_by(cmp);
                if let Some(best) = data["bestOffers"].as_array_mut() {
                    best.sort_by(cmp);
                }
            }
            if args.json {
                script::emit_json(data);
            } else if plans {
                let plans = data["availablePackages"]
                    .as_array()
                    .ok_or(Error::InvalidResponse)?;
                if plans.is_empty() {
                    if !keyword.is_empty() {
                        println!("No plans matched your search across all categories.");
                    } else {
                        println!("No plans available for this account.");
                    }
                    return Ok(());
                }
                let best_offers = if keyword.is_empty() {
                    data["bestOffers"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or(&[])
                } else {
                    &[]
                };
                let width = plans
                    .iter()
                    .chain(best_offers.iter())
                    .map(|p| {
                        text(&p["displayInfo"]["displayName"])
                            .trim()
                            .chars()
                            .count()
                    })
                    .max()
                    .unwrap_or(4)
                    .max(4);
                let validities: Vec<String> = plans.iter().map(plan_validity).collect();
                let best_validities: Vec<String> = best_offers.iter().map(plan_validity).collect();
                let val_width = validities
                    .iter()
                    .chain(best_validities.iter())
                    .map(|s| s.chars().count())
                    .max()
                    .unwrap_or(8)
                    .max(8);
                let section = AnsiColor::Cyan.on_default().bold();
                if !best_offers.is_empty() {
                    let dim = Style::new().dimmed();
                    anstream::println!("{section}Best Offers{section:#}");
                    anstream::println!(
                        "{dim}{:<6}  {:<width$}  {:>12}  {:>val_width$}{dim:#}",
                        "ID",
                        "Plan",
                        "Price",
                        "Validity"
                    );
                    anstream::println!("{dim}{}{dim:#}", "─".repeat(width + val_width + 24));
                    for (plan, validity) in best_offers.iter().zip(best_validities) {
                        println!(
                            "{:<6}  {:<width$}  {:>12}  {:>val_width$}",
                            text(&plan["id"]),
                            text(&plan["displayInfo"]["displayName"]).trim(),
                            plan_price(plan),
                            validity
                        );
                    }
                    println!();
                }
                let mut group_order: Vec<String> = Vec::new();
                let mut groups: std::collections::HashMap<String, Vec<(&Value, String)>> =
                    std::collections::HashMap::new();
                for (plan, validity) in plans.iter().zip(validities) {
                    let name = text(&plan["categoryName"]);
                    let label = if name.trim().is_empty() {
                        plan["categoryId"].to_string()
                    } else {
                        name.trim().to_owned()
                    };
                    if !groups.contains_key(&label) {
                        group_order.push(label.clone());
                    }
                    groups.entry(label).or_default().push((plan, validity));
                }
                group_order.sort();
                let search_tokens = keyword_tokens(keyword);
                let highlight = AnsiColor::Yellow.on_default().bold();
                let dim = Style::new().dimmed();
                let table_width = width + val_width + 24;
                let snippet_max = table_width.saturating_sub(8).max(40);
                for (idx, label) in group_order.iter().enumerate() {
                    if idx > 0 {
                        println!();
                    }
                    anstream::println!("{section}{label}{section:#}");
                    anstream::println!(
                        "{dim}{:<6}  {:<width$}  {:>12}  {:>val_width$}{dim:#}",
                        "ID",
                        "Plan",
                        "Price",
                        "Validity"
                    );
                    anstream::println!("{dim}{}{dim:#}", "─".repeat(table_width));
                    if let Some(items) = groups.get(label) {
                        for (plan, validity) in items {
                            let id_str = text(&plan["id"]);
                            let name_raw = text(&plan["displayInfo"]["displayName"]);
                            let name_str = name_raw.trim();
                            let price_str = plan_price(plan);
                            if search_tokens.is_empty() {
                                println!(
                                    "{:<6}  {:<width$}  {:>12}  {:>val_width$}",
                                    id_str, name_str, price_str, validity
                                );
                            } else {
                                anstream::println!(
                                    "{}  {}  {}  {}",
                                    pad_highlighted(&id_str, 6, false, &search_tokens, highlight),
                                    pad_highlighted(
                                        name_str,
                                        width,
                                        false,
                                        &search_tokens,
                                        highlight
                                    ),
                                    pad_highlighted(
                                        &price_str,
                                        12,
                                        true,
                                        &search_tokens,
                                        highlight
                                    ),
                                    pad_highlighted(
                                        validity,
                                        val_width,
                                        true,
                                        &search_tokens,
                                        highlight
                                    ),
                                );
                                if let Some(snippet) = matching_extra_snippet(
                                    plan,
                                    &id_str,
                                    name_str,
                                    &price_str,
                                    validity,
                                    &search_tokens,
                                    snippet_max,
                                ) {
                                    anstream::println!(
                                        "        {}",
                                        highlight_tokens_with_base(
                                            &snippet,
                                            &search_tokens,
                                            dim,
                                            highlight
                                        )
                                    );
                                }
                            }
                        }
                    }
                }
            } else if profile {
                extra::print_profile(&number, &data);
            } else {
                print_balance(&data);
            }
        }
    }
    Ok(())
}

/// Open a URL in the default browser without waiting for it to close.
fn open_docs(url: &str) -> Result<()> {
    let (prog, pre): (&str, &[&str]) = if cfg!(windows) {
        ("rundll32.exe", &["url.dll,FileProtocolHandler"])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else {
        ("xdg-open", &[])
    };
    std::process::Command::new(prog)
        .args(pre)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| Error::Script(format!("Could not open a browser. Documentation: {url}")))?;
    Ok(())
}

/// Plan IDs arrive as strings or numbers; accept both.
fn plan_id_matches(value: &Value, id: &str) -> bool {
    value.as_str().is_some_and(|found| found == id)
        || value.as_u64().is_some_and(|found| found.to_string() == id)
}

/// Human price for a plan pack, shared by the list and the buy prompt.
fn plan_price(plan: &Value) -> String {
    let price = &plan["productOfferingPrice"];
    if text(&price["priceUom"]) == "FREE" {
        return "Free".into();
    }
    let raw = text(&price["price"]);
    let amount = raw.strip_suffix(".00").unwrap_or(&raw);
    format!("Rs. {amount}")
}

pub(crate) fn stdin_is_interactive() -> bool {
    io::stdin().is_terminal() || std::env::var_os("NCELL_INTERACTIVE_STDIN").is_some()
}

pub(crate) fn prompt_line(prompt: &str) -> Result<String> {
    eprint!("{prompt}");
    io::stderr().flush().map_err(|_| Error::Prompt)?;
    let mut line = String::new();
    if io::stdin()
        .read_line(&mut line)
        .map_err(|_| Error::Prompt)?
        == 0
    {
        return Err(Error::Prompt);
    }
    if std::env::var_os("NCELL_CAPTURED").is_some()
        && std::env::var_os("NCELL_INTERACTIVE_STDIN").is_none()
    {
        eprintln!();
    }
    Ok(line)
}

/// Spending money needs an explicit yes: a flag for scripts, or a typed
/// confirmation when a person is at the keyboard. Piped input can never confirm.
pub(super) fn confirm_action_with(
    yes: bool,
    is_tty: bool,
    read_answer: impl FnOnce() -> Result<String>,
    non_tty_err: &'static str,
    cancel_err: &'static str,
) -> Result<()> {
    if yes {
        return Ok(());
    }
    if !is_tty {
        return Err(Error::InvalidInput(non_tty_err));
    }
    let answer = read_answer()?;
    if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(())
    } else {
        Err(Error::InvalidInput(cancel_err))
    }
}

pub(super) fn confirm_action(
    prompt: &str,
    yes: bool,
    non_tty_err: &'static str,
    cancel_err: &'static str,
) -> Result<()> {
    confirm_action_with(
        yes,
        stdin_is_interactive(),
        || prompt_line(prompt),
        non_tty_err,
        cancel_err,
    )
}

fn confirm_subscribe(name: &str, price: &str, yes: bool) -> Result<()> {
    confirm_action(
        &format!("Subscribe to {name} for {price}? [y/N] "),
        yes,
        "Refusing to subscribe without --yes in non-interactive mode",
        "Subscription cancelled",
    )
}

fn login(client: Client, number: &str, verify: bool, activate: bool, json: bool) -> Result<()> {
    let auth = AuthService::new(client, FileStore::new()?);
    let command = if activate { "login" } else { "account add" };
    if !verify {
        auth.request_otp(number)?;
        eprintln!(
            "OTP requested. Check your SMS. To resume later: ncell {command} {number} --verify"
        );
    }
    let otp = prompt_line("Enter OTP: ")?;
    auth.verify_account(number, otp.trim(), activate)?;
    output(
        json,
        json!({"msisdn":normalize_number(number)?,"session_saved":true,"made_active":activate}),
        if activate {
            "Logged in. Session saved in the local session file."
        } else {
            "Account saved. Active account unchanged."
        },
    );
    Ok(())
}

fn balance_amount(item: &Value, unit: &str) -> String {
    if item["hasUnlimitedResource"] == true {
        return "Unlimited".into();
    }
    let scalar = |value: &Value| {
        value.as_str().map(str::to_owned).unwrap_or_else(|| {
            if value.is_null() {
                "-".into()
            } else {
                value.to_string()
            }
        })
    };
    if unit == "creditUom" {
        let value = item["balance"]
            .as_f64()
            .or_else(|| item["balance"].as_str()?.parse::<f64>().ok());
        return value
            .filter(|v| v.is_finite())
            .map(|v| format!("Rs. {v:.2}"))
            .unwrap_or_else(|| format!("Rs. {}", scalar(&item["balance"])));
    }
    let mut amount = scalar(&item["balance"]);
    if !item["initialAmount"].is_null() {
        amount.push_str(&format!(" / {}", scalar(&item["initialAmount"])));
    }
    let unit = text(&item[unit]);
    if !unit.is_empty() {
        amount.push_str(&format!(" {unit}"));
    }
    let numeric = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse::<f64>().ok());
    if let (Some(left), Some(total)) = (numeric(&item["balance"]), numeric(&item["initialAmount"]))
        && left.is_finite()
        && total.is_finite()
        && total > 0.0
    {
        amount.push_str(&format!(
            " ({:.0}% left)",
            (left / total * 100.0).clamp(0.0, 100.0)
        ));
    }
    amount
}

fn status_date(value: &str) -> String {
    ncell_cli::text::format_kathmandu_timestamp(value)
}

fn balance_date(value: &str) -> String {
    ncell_cli::text::format_kathmandu_timestamp(value)
}

fn empty_allowance(item: &Value) -> bool {
    let zero = |v: &Value| {
        v.is_null() || v.as_f64().or_else(|| v.as_str()?.parse::<f64>().ok()) == Some(0.0)
    };
    item["hasUnlimitedResource"] != true && zero(&item["balance"]) && zero(&item["initialAmount"])
}

fn positive_f64(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse::<f64>().ok())
        .filter(|&v| v > 0.0)
}

fn free_sms_remaining(data: &Value) -> Option<u64> {
    let val = &data["creditBalanceDetail"]["freeSmsCount"];
    val.as_u64()
        .or_else(|| val.as_f64().filter(|&v| v >= 0.0).map(|v| v.round() as u64))
        .or_else(|| val.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

fn print_balance(data: &Value) {
    for (label, key, unit) in [
        ("Balance", "creditBalanceDetail", "creditUom"),
        ("Data", "aggregateDataBalance", "uom"),
        ("Voice", "aggregateVoiceBalance", "uom"),
        ("SMS", "aggregateSmsBalance", "uom"),
    ] {
        let list = match label {
            "Data" => "dataBalanceList",
            "Voice" => "voiceBalanceList",
            "SMS" => "smsBalanceList",
            _ => "",
        };
        if !data[key].is_null()
            && (label == "Balance" || !empty_allowance(&data[key]))
            && !data[list].as_array().is_some_and(|packs| !packs.is_empty())
        {
            println!(
                "{:<15} {}",
                format!("{label}:"),
                balance_amount(&data[key], unit)
            );
        }
    }
    let credit = &data["creditBalanceDetail"];
    for (label, key) in [
        ("Last recharge", "lastRechargeDate"),
        ("Expires", "expiryDate"),
    ] {
        if let Some(value) = credit[key].as_str().filter(|v| !v.is_empty()) {
            println!("{:<15} {}", format!("{label}:"), balance_date(value));
        }
    }
    if let Some(rem) = free_sms_remaining(data) {
        let text = if rem <= 10 {
            format!("{rem} / 10 remaining")
        } else {
            format!("{rem} remaining")
        };
        println!("{:<15} {text}", "Free SMS:");
    }
    if let Some(loan) =
        positive_f64(&credit["loanAfterTax"]).or_else(|| positive_f64(&credit["loanAmount"]))
    {
        let uom = credit["creditUom"].as_str().unwrap_or("Rs.").trim();
        println!("{:<15} {uom} {loan:.2}", "Saapati due:");
    }
    if let Some(unbilled) = positive_f64(&credit["unBilledAmount"]) {
        let uom = credit["creditUom"].as_str().unwrap_or("Rs.").trim();
        println!("{:<15} {uom} {unbilled:.2}", "Unbilled:");
    }
    if let Some(plan) = credit["tariffPlanName"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        println!("{:<15} {}", "Plan:", plan.trim());
    }
    let packs: Vec<_> = [
        ("Data", "dataBalanceList"),
        ("Voice", "voiceBalanceList"),
        ("SMS", "smsBalanceList"),
        ("Bonus", "bonusBalanceList"),
    ]
    .into_iter()
    .flat_map(|(kind, key)| {
        data[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|pack| !empty_allowance(pack))
            .map(move |pack| (kind, pack))
    })
    .collect();
    if packs.is_empty() {
        return;
    }
    let width = packs
        .iter()
        .map(|(_, pack)| {
            text(&pack["accName"])
                .chars()
                .count()
                .max(text(&pack["ncellName"]).chars().count())
        })
        .max()
        .unwrap_or(4)
        .max(4);
    println!(
        "\n{:<6}  {:<width$}  {:<32}  Expires",
        "Type", "Pack", "Remaining / Initial"
    );
    let expiry_width = packs
        .iter()
        .map(|(_, pack)| {
            balance_date(pack["expDate"].as_str().unwrap_or("-"))
                .chars()
                .count()
        })
        .max()
        .unwrap_or(7)
        .max(7);
    println!("{}", "-".repeat(6 + 2 + width + 2 + 32 + 2 + expiry_width));
    for (kind, pack) in packs {
        let mut details = pack.clone();
        let (aggregate, list) = match kind {
            "Data" => ("aggregateDataBalance", "dataBalanceList"),
            "Voice" => ("aggregateVoiceBalance", "voiceBalanceList"),
            "SMS" => ("aggregateSmsBalance", "smsBalanceList"),
            _ => ("", ""),
        };
        if data[list].as_array().is_some_and(|items| items.len() == 1) {
            for key in ["balance", "uom", "hasUnlimitedResource"] {
                if details[key].is_null() && !data[aggregate][key].is_null() {
                    details[key] = data[aggregate][key].clone();
                }
            }
        }
        let name = pack["accName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| pack["ncellName"].as_str())
            .unwrap_or("-");
        println!(
            "{kind:<6}  {name:<width$}  {:<32}  {}",
            balance_amount(&details, "uom"),
            balance_date(pack["expDate"].as_str().unwrap_or("-"))
        );
    }
}

fn authenticated<T>(
    client: Client,
    request: impl Fn(&Client, &Account, &str) -> Result<T>,
) -> Result<T> {
    AuthService::new(client, FileStore::new()?).authenticated(request)
}

fn print_ranks(response: &Value) {
    let heading = Style::new().bold();
    let title = AnsiColor::Cyan.on_default().bold();
    let dim = Style::new().dimmed();
    anstream::println!("{title}{}{title:#}", text(&response["week"]));
    let current = &response["performance"];
    if !current.is_null() {
        anstream::println!(
            "{heading}{:<17}{heading:#} Rank {:>6} | Points {:>8} | Tokens {} | Streak {} {}",
            "Your performance:",
            format!("#{}", formatted_number(&current["rank"])),
            formatted_number(&current["points"]),
            formatted_number(&current["tokens"]),
            formatted_number(&current["streak_days"]),
            if current["streak_days"] == 1 {
                "day"
            } else {
                "days"
            }
        );
    }
    let last = &response["last_week"];
    if !last["rank"].is_null() {
        anstream::println!(
            "{heading}{:<17}{heading:#} Rank {:>6} | Points {:>8} | Prize {}",
            "Last week:",
            format!("#{}", formatted_number(&last["rank"])),
            formatted_number(&last["points"]),
            text(&last["prize"]).trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        );
    }
    anstream::println!("\n{heading}Weekly prizes{heading:#}");
    println!("  {:<14}  {:>6}", "Rank range", "Reward");
    anstream::println!("  {dim}{}{dim:#}", "-".repeat(22));
    for prize in response["prizes"].as_array().into_iter().flatten() {
        println!(
            "  {:<14}  {:>6}",
            text(&prize["ranks"]),
            text(&prize["reward"])
        );
    }
    let players = response["players"].as_array();
    anstream::println!("\n{heading}Leaderboard{heading:#}");
    println!(
        "  {:>4}  {:<12}  {:>10}  Activity",
        "Rank", "Player", "Points"
    );
    anstream::println!("  {dim}{}{dim:#}", "-".repeat(48));
    for player in players.into_iter().flatten() {
        println!(
            "  {:>4}  {:<12}  {:>10}  {}",
            formatted_number(&player["rank"]),
            text(&player["number"]),
            formatted_number(&player["points"]),
            format_args!(
                "{}{}",
                text(&player["activity"]),
                if player["rank"] == current["rank"] && !current["rank"].is_null() {
                    "  (you)"
                } else {
                    ""
                }
            )
        );
    }
    println!();
}

fn formatted_number(value: &Value) -> String {
    let Some(number) = value.as_u64() else {
        return "-".into();
    };
    let mut result = number.to_string();
    let mut index = result.len();
    while index > 3 {
        index -= 3;
        result.insert(index, ',');
    }
    result
}

fn print_tasks(response: &Value) -> Result<()> {
    let tasks = response["challenges"]
        .as_array()
        .ok_or(Error::InvalidResponse)?;
    if tasks.is_empty() {
        println!("No game tasks available.");
        return Ok(());
    }
    let width = tasks
        .iter()
        .map(|task| text(&task["title"]).chars().count())
        .max()
        .unwrap_or(4)
        .max(4);
    println!(
        "{:<6}  {:<width$}  {:>9}  {:>6}  {:>6}  {:<8}  Status",
        "ID", "Task", "Progress", "Tokens", "XP", "Reset"
    );
    println!("{}", "-".repeat(width + 53));
    for task in tasks {
        let progress = format!("{}/{}", task["current_progress"], task["target_value"]);
        let status = if task["rewarded"] == 1 || task["rewarded"] == true {
            "Claimed"
        } else if task["completed"] == 1 || task["completed"] == true {
            "Completed"
        } else {
            "Pending"
        };
        let style = match status {
            "Claimed" => AnsiColor::Green.on_default(),
            "Completed" => AnsiColor::Yellow.on_default(),
            _ => Style::new(),
        };
        anstream::println!(
            "{style}{:<6}  {:<width$}  {:>9}  {:>6}  {:>6}  {:<8}  {status}{style:#}",
            task["id"].to_string(),
            text(&task["title"]),
            progress,
            task["reward_tokens"].to_string(),
            task["reward_xp"].to_string(),
            text(&task["reset_type"])
        );
    }
    Ok(())
}

fn print_task(item: &Value) {
    let data = &item["response"];
    if data["success"] == true {
        println!(
            "Task {} claimed. Reward awarded: {}. Game tokens: {}. Weekly points: {}.",
            item["id"], data["points_awarded"], data["new_token_balance"], data["new_week_points"]
        );
    } else {
        println!(
            "Task {}: {}",
            item["id"],
            clean(
                data["message"]
                    .as_str()
                    .or_else(|| data["error"].as_str())
                    .unwrap_or("Claim failed")
            )
        );
    }
}

fn task_failed(response: &Value) -> bool {
    response["success"] != true && !ncell_cli::api::already_claimed(response)
}

/// Server text always passes through here before it reaches the terminal,
/// so pasted control characters or escape sequences from API responses
/// can never inject terminal commands into one-shot output.
fn clean(value: &str) -> std::borrow::Cow<'_, str> {
    ncell_cli::text::sanitize(value)
}

fn text(value: &Value) -> std::borrow::Cow<'_, str> {
    match value.as_str() {
        Some(raw) => ncell_cli::text::sanitize(raw),
        None => std::borrow::Cow::Borrowed(""),
    }
}

pub(crate) fn affordable_games(played: u64, balance: u64, cost: u64) -> u64 {
    if cost == 0 {
        return played;
    }
    played.saturating_add(balance / cost)
}

fn flush_stdout() -> Result<()> {
    if let Err(e) = io::stdout().flush() {
        if e.kind() == io::ErrorKind::BrokenPipe {
            std::process::exit(0);
        }
        return Err(Error::Prompt);
    }
    Ok(())
}

fn wait_between_games(delay: Duration, show_timer: bool) -> Result<()> {
    wait_with_countdown(delay, show_timer, "Next game in", 10)
}

fn wait_for_task(id: u64, delay: Duration, show_timer: bool) -> Result<()> {
    wait_with_countdown(delay, show_timer, &format!("Claiming task {id} in"), 5)
}

fn wait_for_runner_zone(zone: u32, total: u32, delay: Duration, show_timer: bool) -> Result<()> {
    wait_with_countdown(
        delay,
        show_timer,
        &format!("Runner zone {zone}/{total} in"),
        5,
    )
}

fn wait_for_math_question(level: u64, delay: Duration, show_timer: bool) -> Result<()> {
    wait_with_countdown(delay, show_timer, &format!("Answering Q{level} in"), 5)
}

fn wait_with_countdown(delay: Duration, show_timer: bool, label: &str, width: usize) -> Result<()> {
    let visible =
        show_timer && (io::stderr().is_terminal() || std::env::var_os("NCELL_CAPTURED").is_some());
    if !visible {
        // No countdown to paint: sleep once instead of waking every 100ms.
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        return Ok(());
    }
    wait_with_countdown_to(delay, label, width, &mut io::stderr().lock())
}

fn wait_with_countdown_to(
    delay: Duration,
    label: &str,
    width: usize,
    output: &mut impl Write,
) -> Result<()> {
    if delay.is_zero() {
        return Ok(());
    }
    let start = Instant::now();
    loop {
        let remaining = delay.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break;
        }
        write!(output, "\r{label} {:>width$.1}s", remaining.as_secs_f64())
            .and_then(|_| output.flush())
            .map_err(|_| Error::InvalidInput("Could not display game countdown"))?;
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
    let clear_width = 58.max(label.len() + width + 4);
    write!(output, "\r{:clear_width$}\r", "")
        .and_then(|_| output.flush())
        .map_err(|_| Error::InvalidInput("Could not clear game countdown"))?;
    Ok(())
}

fn runner_summary(response: &Value) -> String {
    let outcome = if response["cleared_finish"] == true {
        "completed"
    } else if response["crashed"] == true {
        "crashed"
    } else {
        "finished"
    };
    format!(
        "Runner {outcome} | XP {} | Coins {} | Bonus {} | Tokens {} | Weekly {}",
        formatted_number(&response["xp_earned"]),
        formatted_number(&response["total_coins"]),
        formatted_number(&response["total_bonus"]),
        formatted_number(&response["stats"]["game_tokens"]),
        formatted_number(&response["stats"]["weekly_points"])
    )
}

fn math_summary(response: &Value) -> (bool, String) {
    let won = response["result"] == "win" || response["win"] == true;
    let score = response
        .get("total_score")
        .filter(|value| !value.is_null())
        .unwrap_or(&response["score"]);
    (
        won,
        format!(
            "Math {} | Score {}",
            if won { "win" } else { "game_over" },
            formatted_number(score)
        ),
    )
}

fn manual_math_answer(
    question: &Value,
    input: &mut impl io::BufRead,
    prompt: &mut impl Write,
) -> Result<String> {
    let options = question["options"]
        .as_array()
        .ok_or(Error::InvalidResponse)?;
    let failed = || Error::InvalidInput("Could not read a manual math answer; game stopped");
    writeln!(
        prompt,
        "Cannot solve automatically: {}\nOptions: {}\nTime limit: {} seconds",
        text(&question["question"]),
        options
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(", "),
        formatted_number(&question["time"])
    )
    .map_err(|_| failed())?;
    loop {
        write!(prompt, "Enter answer value: ")
            .and_then(|_| prompt.flush())
            .map_err(|_| failed())?;
        let mut answer = String::new();
        if input.read_line(&mut answer).map_err(|_| failed())? == 0 {
            return Err(failed());
        }
        if std::env::var_os("NCELL_CAPTURED").is_some()
            && std::env::var_os("NCELL_INTERACTIVE_STDIN").is_none()
        {
            let _ = writeln!(prompt);
        }
        if let Ok(answer) = answer.trim().parse::<f64>()
            && let Some(option) = options
                .iter()
                .find(|option| option.as_f64() == Some(answer))
        {
            return Ok(option.to_string());
        }
        writeln!(prompt, "Choose one of the displayed answer values.").map_err(|_| failed())?;
    }
}

fn output(json: bool, data: Value, message: impl std::fmt::Display) {
    if json {
        script::emit_json(data);
    } else {
        println!("{message}");
    }
}

fn profile_status(code: &str) -> &str {
    match code {
        "B01" => "Active (B01)",
        "B03" => "All Services Blocked (B03)",
        "B04" => "Outgoing Blocked (B04)",
        _ => code,
    }
}

fn sort_key(plan: &Value, sort: Sort) -> f64 {
    let (value, multiplier) = match sort {
        Sort::Id => (&plan["id"], 1.0),
        Sort::Price => (&plan["productOfferingPrice"]["price"], 1.0),
        Sort::Validity => {
            let raw_val = text(&plan["techInfo"]["validity"]);
            let raw_uom = text(&plan["techInfo"]["validityUom"]);
            let (num_str, unit_str) = if raw_uom.trim().is_empty() {
                let mut parts = raw_val.split_whitespace();
                (parts.next().unwrap_or(""), parts.next().unwrap_or(""))
            } else {
                (raw_val.trim(), raw_uom.trim())
            };
            let multiplier = match unit_str.to_ascii_uppercase().as_str() {
                "MINUTE" | "MINUTES" | "MIN" => 1.0,
                "HOUR" | "HOURS" => 60.0,
                "DAY" | "DAYS" => 1440.0,
                "WEEK" | "WEEKS" => 10080.0,
                _ => f64::INFINITY,
            };
            return num_str
                .parse::<f64>()
                .ok()
                .map(|number| number * multiplier)
                .filter(|number| number.is_finite())
                .unwrap_or(f64::INFINITY);
        }
    };
    value
        .as_f64()
        .or_else(|| text(value).parse().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(f64::INFINITY)
        * multiplier
}

fn plan_validity(plan: &Value) -> String {
    let val = text(&plan["techInfo"]["validity"]);
    let val = val.trim();
    let uom = text(&plan["techInfo"]["validityUom"]);
    let uom = uom.trim();
    if val.eq_ignore_ascii_case("unlimited") || uom.is_empty() {
        val.to_owned()
    } else {
        format!("{val} {uom}")
    }
}

fn print_plan_details(plan: &Value) {
    let heading = Style::new().bold();
    let title = AnsiColor::Cyan.on_default().bold();
    let offer_style = AnsiColor::Yellow.on_default().bold();

    let name = text(&plan["displayInfo"]["displayName"]);
    let name = if name.trim().is_empty() {
        text(&plan["ncellName"])
    } else {
        name
    };
    anstream::println!("{title}{}{title:#}", name.trim());
    let offer = text(&plan["displayInfo"]["offerName"]);
    if !offer.trim().is_empty() {
        anstream::println!("{offer_style}{}{offer_style:#}", offer.trim());
    }
    println!();
    println!("  {:<14} {}", "ID:", text(&plan["id"]));
    println!("  {:<14} {}", "Price:", plan_price(plan));
    println!("  {:<14} {}", "Validity:", plan_validity(plan));
    let cat_name = text(&plan["categoryName"]);
    if !cat_name.trim().is_empty() {
        println!("  {:<14} {}", "Category:", cat_name.trim());
    }
    let sub_code = text(&plan["techInfo"]["subscriptionCode"]);
    if !sub_code.trim().is_empty() {
        println!("  {:<14} {}", "Code:", sub_code.trim());
    }
    if plan["techInfo"]["isSubscribed"] == true {
        println!("  {:<14} Active", "Status:");
    }
    if let Some(desc) = plan["displayInfo"]["description"].as_str()
        && !desc.trim().is_empty()
    {
        anstream::println!("\n{heading}Description{heading:#}");
        for line in desc.trim().lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                println!();
            } else {
                println!("  {}", clean(trimmed));
            }
        }
    }
}

const PLAN_SEARCH_CACHE_TTL_SECS: u64 = 300;

fn plan_cache_dir() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .map(|p| p.join("ncell-cli/cache"));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .map(|home| home.join("Library/Caches/ncell-cli"));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".cache"))
        })
        .map(|p| p.join("ncell-cli"));
    base.filter(|p| p.is_absolute())
}

fn plan_cache_path(dir: &std::path::Path, msisdn: &str) -> Option<std::path::PathBuf> {
    let digits: String = msisdn.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    Some(dir.join(format!("plans-catalog-{digits}.json")))
}

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn load_cached_plans_from(path: &std::path::Path, ttl_secs: u64, now_secs: u64) -> Option<Value> {
    let raw = std::fs::read_to_string(path).ok()?;
    let cached: Value = serde_json::from_str(&raw).ok()?;
    let saved_at = cached["saved_at"].as_u64()?;
    if now_secs.saturating_sub(saved_at) >= ttl_secs {
        return None;
    }
    if !cached["availablePackages"].is_array() {
        return None;
    }
    Some(json!({
        "bestOffers": cached.get("bestOffers").filter(|v| v.is_array()).cloned().unwrap_or_else(|| json!([])),
        "availablePackages": cached["availablePackages"],
    }))
}

fn save_cached_plans_to(path: &std::path::Path, data: &Value, now_secs: u64) {
    let Some(packages) = data.get("availablePackages").filter(|v| v.is_array()) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let payload = json!({
        "saved_at": now_secs,
        "bestOffers": data.get("bestOffers").filter(|v| v.is_array()).cloned().unwrap_or_else(|| json!([])),
        "availablePackages": packages,
    });
    if let Ok(serialized) = serde_json::to_vec(&payload) {
        let _ = std::fs::write(path, serialized);
    }
}

fn load_cached_plans(msisdn: &str, ttl_secs: u64) -> Option<Value> {
    let dir = plan_cache_dir()?;
    let path = plan_cache_path(&dir, msisdn)?;
    load_cached_plans_from(&path, ttl_secs, unix_now_secs())
}

fn save_cached_plans(msisdn: &str, data: &Value) {
    let Some(dir) = plan_cache_dir() else {
        return;
    };
    let Some(path) = plan_cache_path(&dir, msisdn) else {
        return;
    };
    save_cached_plans_to(&path, data, unix_now_secs());
}

fn load_plans_catalog(
    client: &Client,
    msisdn: &str,
    access_token: &str,
    refresh: bool,
    show_progress: bool,
    verb: &str,
) -> Result<Value> {
    if !refresh && let Some(cached) = load_cached_plans(msisdn, PLAN_SEARCH_CACHE_TTL_SECS) {
        return Ok(cached);
    }
    let progress_shown = std::sync::atomic::AtomicBool::new(false);
    let progress_lock = std::sync::Mutex::new(());
    if show_progress {
        progress_shown.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut stderr = io::stderr().lock();
        let _ = write!(stderr, "\r{verb}...\x1b[K");
        let _ = stderr.flush();
    }
    let fetched = client.category_plans_all(msisdn, access_token, |done, total, _| {
        if !show_progress {
            return;
        }
        if let Ok(_guard) = progress_lock.lock() {
            let mut stderr = io::stderr().lock();
            let _ = write!(stderr, "\r{verb}... {done}/{total}\x1b[K");
            let _ = stderr.flush();
        }
    });
    if progress_shown.load(std::sync::atomic::Ordering::Relaxed) {
        let mut stderr = io::stderr().lock();
        let _ = write!(stderr, "\r\x1b[K");
        let _ = stderr.flush();
    }
    let fetched = fetched?;
    save_cached_plans(msisdn, &fetched);
    Ok(fetched)
}

fn keyword_tokens(keyword: &str) -> Vec<String> {
    let normalized = keyword
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if normalized.is_empty() {
        Vec::new()
    } else {
        vec![normalized]
    }
}

fn plan_matches_keyword(plan: &Value, tokens: &[String]) -> bool {
    let price = plan_price(plan);
    let raw_price = plan["productOfferingPrice"]["price"].as_str().unwrap_or("");
    let validity = plan_validity(plan);
    let haystack = [
        plan["id"].as_str().unwrap_or(""),
        plan["displayInfo"]["displayName"].as_str().unwrap_or(""),
        plan["ncellName"].as_str().unwrap_or(""),
        price.as_str(),
        raw_price,
        validity.as_str(),
        plan["categoryName"].as_str().unwrap_or(""),
        plan["displayInfo"]["offerName"].as_str().unwrap_or(""),
        plan["displayInfo"]["description"].as_str().unwrap_or(""),
        plan["displayInfo"]["shortDescription"]
            .as_str()
            .unwrap_or(""),
    ]
    .join(" ")
    .to_lowercase();
    tokens.iter().all(|token| haystack.contains(token.as_str()))
}

/// Highlight all case-insensitive occurrences of `tokens` in `input` using Unicode-safe char indices.
fn highlight_tokens(input: &str, tokens: &[String], style: Style) -> String {
    highlight_tokens_with_base(input, tokens, Style::new(), style)
}

fn highlight_tokens_with_base(
    input: &str,
    tokens: &[String],
    base_style: Style,
    match_style: Style,
) -> String {
    if tokens.is_empty() || input.is_empty() {
        return format!("{base_style}{input}{base_style:#}");
    }
    let orig_chars: Vec<char> = input.chars().collect();
    let lower_chars: Vec<char> = orig_chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut marked = vec![false; orig_chars.len()];
    for token in tokens {
        let needle: Vec<char> = token.chars().collect();
        if needle.is_empty() || needle.len() > lower_chars.len() {
            continue;
        }
        for start in 0..=lower_chars.len() - needle.len() {
            if lower_chars[start..start + needle.len()] == needle[..] {
                for slot in &mut marked[start..start + needle.len()] {
                    *slot = true;
                }
            }
        }
    }
    if !marked.iter().any(|&m| m) {
        return format!("{base_style}{input}{base_style:#}");
    }
    let mut out = String::with_capacity(input.len() + 32);
    let mut i = 0;
    while i < orig_chars.len() {
        let is_match = marked[i];
        let start = i;
        while i < orig_chars.len() && marked[i] == is_match {
            i += 1;
        }
        let segment: String = orig_chars[start..i].iter().collect();
        if is_match {
            out.push_str(&format!("{match_style}{segment}{match_style:#}"));
        } else {
            out.push_str(&format!("{base_style}{segment}{base_style:#}"));
        }
    }
    out
}

fn pad_highlighted(
    raw: &str,
    width: usize,
    right_align: bool,
    tokens: &[String],
    style: Style,
) -> String {
    let pad = width.saturating_sub(raw.chars().count());
    let styled = highlight_tokens(raw, tokens, style);
    if right_align {
        format!("{}{styled}", " ".repeat(pad))
    } else {
        format!("{styled}{}", " ".repeat(pad))
    }
}

fn excerpt_around_match(line: &str, tokens: &[&String], max_chars: usize) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= max_chars {
        return line.to_owned();
    }
    let lower: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut match_pos = 0usize;
    let mut match_len = 0usize;
    'outer: for token in tokens {
        let needle: Vec<char> = token.chars().collect();
        if needle.is_empty() || needle.len() > lower.len() {
            continue;
        }
        for start in 0..=lower.len() - needle.len() {
            if lower[start..start + needle.len()] == needle[..] {
                match_pos = start;
                match_len = needle.len();
                break 'outer;
            }
        }
    }
    let budget = max_chars.saturating_sub(2);
    let half = budget.saturating_sub(match_len) / 2;
    let mut start = match_pos.saturating_sub(half);
    let mut end = (start + budget).min(chars.len());
    if end == chars.len() {
        start = end.saturating_sub(budget);
    }
    // Nudge start/end to clean word boundaries when clipped
    if start > 0
        && let Some(offset) = chars[start..match_pos]
            .iter()
            .position(|c| c.is_whitespace())
    {
        start += offset + 1;
    }
    if end < chars.len()
        && let Some(offset) = chars[match_pos + match_len..end]
            .iter()
            .rposition(|c| c.is_whitespace())
    {
        end = match_pos + match_len + offset;
    }
    let slice: String = chars[start..end].iter().collect();
    let prefix = if start > 0 { "…" } else { "" };
    let suffix = if end < chars.len() { "…" } else { "" };
    format!("{prefix}{}{suffix}", slice.trim())
}

fn matching_extra_snippet(
    plan: &Value,
    id: &str,
    name: &str,
    price: &str,
    validity: &str,
    tokens: &[String],
    max_chars: usize,
) -> Option<String> {
    let visible = format!("{id} {name} {price} {validity}").to_lowercase();
    let missing: Vec<&String> = tokens
        .iter()
        .filter(|t| !visible.contains(t.as_str()))
        .collect();
    if missing.is_empty() {
        return None;
    }
    let mut candidates: Vec<String> = Vec::new();
    if let Some(offer) = plan["displayInfo"]["offerName"].as_str() {
        let trimmed = clean(offer)
            .trim()
            .trim_start_matches(['✅', '•', '-', '*', ' '])
            .to_owned();
        if !trimmed.is_empty() {
            candidates.push(trimmed);
        }
    }
    if let Some(desc) = plan["displayInfo"]["description"].as_str() {
        for line in desc.lines() {
            let trimmed = clean(line)
                .trim()
                .trim_start_matches(['✅', '•', '-', '*', ' '])
                .to_owned();
            if !trimmed.is_empty() {
                candidates.push(trimmed);
            }
        }
    }
    let chosen = candidates
        .iter()
        .find(|line| {
            let lower = line.to_lowercase();
            missing.iter().all(|t| lower.contains(t.as_str()))
        })
        .or_else(|| {
            candidates.iter().find(|line| {
                let lower = line.to_lowercase();
                missing.iter().any(|t| lower.contains(t.as_str()))
            })
        })?;
    Some(excerpt_around_match(chosen, &missing, max_chars))
}

fn filter_plans_by_keyword(mut catalog: Value, keyword: &str) -> Value {
    let tokens = keyword_tokens(keyword);
    if tokens.is_empty() {
        return catalog;
    }
    let filtered: Vec<Value> = catalog["availablePackages"]
        .as_array_mut()
        .map(std::mem::take)
        .unwrap_or_default()
        .into_iter()
        .filter(|plan| plan_matches_keyword(plan, &tokens))
        .collect();
    json!({ "availablePackages": filtered })
}

#[cfg(test)]
mod plan_search_cache_tests {
    use super::*;

    #[test]
    fn cache_round_trips_within_ttl_and_expires_after() {
        let dir = std::env::temp_dir().join(format!("ncell-cache-{}", uuid::Uuid::new_v4()));
        let path = plan_cache_path(&dir, "9812345678").unwrap();
        let data = json!({
            "availablePackages": [
                {"id": "856", "displayInfo": {"displayName": "Day - Unlimited Call"}, "categoryName": "Hourly - 1 Day"},
                {"id": "984", "displayInfo": {"displayName": "1 Day: 100 All Net SMS"}, "categoryName": "All Packs"}
            ]
        });
        save_cached_plans_to(&path, &data, 1_000);
        let hit = load_cached_plans_from(&path, 300, 1_299).unwrap();
        assert_eq!(hit["availablePackages"].as_array().unwrap().len(), 2);
        assert!(load_cached_plans_from(&path, 300, 1_300).is_none());

        let filtered = filter_plans_by_keyword(hit, "100 all net sms");
        let items = filtered["availablePackages"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], "984");

        let full = json!({
            "availablePackages": [
                {
                    "id": "1255",
                    "displayInfo": {
                        "displayName": "Super Value 799_12M",
                        "description": "✅ Cash Firta bonus valid for 7 days"
                    },
                    "productOfferingPrice": {"price": "6999.00"},
                    "techInfo": {"validity": "365", "validityUom": "DAY"}
                }
            ]
        });
        assert_eq!(
            filter_plans_by_keyword(full.clone(), "6999")["availablePackages"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            filter_plans_by_keyword(full.clone(), "cash firta")["availablePackages"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // "1 day" must NOT match id="1255" + validity="365 DAY"
        assert_eq!(
            filter_plans_by_keyword(full, "1 day")["availablePackages"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        let style = AnsiColor::Yellow.on_default().bold();
        let highlighted = highlight_tokens("✅ Cash Firta!", &keyword_tokens("cash"), style);
        assert!(highlighted.contains("Cash"));
        assert!(highlighted.contains("✅"));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
#[path = "../tests/unit/cli.rs"]
mod tests;

#[cfg(test)]
mod plan_id_tests {
    use super::plan_id_matches;
    use serde_json::json;

    #[test]
    fn id_matching_handles_strings_numbers_and_junk() {
        assert!(plan_id_matches(&json!("7"), "7"));
        assert!(plan_id_matches(&json!(7), "7"));
        assert!(!plan_id_matches(&json!(null), "7"));
        assert!(!plan_id_matches(&json!(7), "07"));
    }

    #[test]
    fn free_sms_and_positive_amount_helpers_handle_numbers_and_strings() {
        assert_eq!(
            super::free_sms_remaining(&json!({"creditBalanceDetail": {"freeSmsCount": 7}})),
            Some(7)
        );
        assert_eq!(
            super::free_sms_remaining(&json!({"creditBalanceDetail": {"freeSmsCount": "0"}})),
            Some(0)
        );
        assert_eq!(
            super::free_sms_remaining(&json!({"creditBalanceDetail": {"freeSmsCount": null}})),
            None
        );
        assert_eq!(super::positive_f64(&json!(15.5)), Some(15.5));
        assert_eq!(super::positive_f64(&json!(0.0)), None);
        assert_eq!(super::positive_f64(&json!("20.0")), Some(20.0));
    }
}
