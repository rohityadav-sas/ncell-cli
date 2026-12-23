use super::{
    Command, Runtime, authenticated, clean, confirm_action, output, plan_cache_dir, profile_status,
    prompt_line, script, text,
};
use clap::{Subcommand, ValueEnum};
use ncell_cli::{
    api::{
        CdrQuery, Client, DigitalVasDeactivateRequest, LoyaltySession, OnlineGiftRequest,
        SimBlockRequest, UnsubscribeRequest, subscriber_identity,
    },
    auth::normalize_number,
    error::{Error, Result},
    session::Account,
};
use serde_json::{Value, json};
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

/// SIM services, PAYG control, and SIM blocking.
#[derive(Subcommand, Clone)]
pub(super) enum SimCommand {
    /// List active plans and VAS
    Services,
    /// Deactivate an active service
    Unsubscribe {
        /// Service code or name
        service: String,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without making changes
        #[arg(long)]
        dry_run: bool,
    },
    /// Check or toggle Pay-As-You-Go data
    Payg {
        /// status (default), enable, or disable
        #[arg(value_enum)]
        state: Option<PaygState>,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without making changes
        #[arg(long)]
        dry_run: bool,
    },
    /// Submit a SIM block ticket
    Block {
        /// Reason for SIM block
        #[arg(long)]
        reason: String,
        /// Alternate 10-digit phone number
        #[arg(long)]
        alt_number: String,
        /// ID type (Citizenship, Passport)
        #[arg(long)]
        doc_type: String,
        /// Identity document number
        #[arg(long)]
        doc_id: String,
        /// Contact address
        #[arg(long)]
        address: String,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Validate without submitting
        #[arg(long)]
        dry_run: bool,
    },
    /// Check or toggle DVAS global DND (promo SMS & calls)
    Dnd {
        /// status (default), enable, or disable
        #[arg(value_enum)]
        state: Option<PaygState>,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without making changes
        #[arg(long)]
        dry_run: bool,
    },
    /// View SIM PIN/PUK codes and change instructions
    PinPuk {
        /// Also fetch official change-PIN/PUK instructions
        #[arg(long)]
        instructions: bool,
    },
    /// Check HD Voice / VoLTE eligibility
    Volte,
    /// List submitted trouble tickets
    Tickets,
    /// Check or claim Zero Balance resource
    ZeroBalance {
        /// status (default) or claim
        #[arg(value_enum)]
        action: Option<ZeroBalanceAction>,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without claiming
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
pub(super) enum ZeroBalanceAction {
    Status,
    Claim,
}

/// International roaming countries and tariff rates.
#[derive(Subcommand, Clone)]
pub(super) enum RoamingCommand {
    /// List supported roaming countries
    Countries {
        /// Optional country name filter
        query: Option<String>,
    },
    /// Show voice, SMS, and data roaming rates for a country
    Rates {
        /// Country ID or country name
        country: String,
    },
}

#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaygState {
    Status,
    Enable,
    Disable,
}

/// Usage summary and itemized CDR subcommands.
#[derive(Subcommand, Clone)]
pub(super) enum UsageCommand {
    /// View OTP-verified usage CDRs
    Details {
        /// Lookback days (1-30)
        #[arg(long, default_value_t = 7)]
        days: u64,
        /// Filter by service type
        #[arg(long, value_enum, default_value = "all")]
        category: CdrCategory,
        /// SMS OTP code
        #[arg(long)]
        otp: Option<String>,
        /// Page number (1-based)
        #[arg(long, default_value_t = 1)]
        page: u64,
        /// Max records per page
        #[arg(long, default_value_t = 50)]
        limit: u64,
    },
}

#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
pub(super) enum CdrCategory {
    All,
    Data,
    Voice,
    Sms,
}

/// Account history logs.
#[derive(Subcommand, Clone)]
pub(super) enum HistoryCommand {
    /// Pack subscription history
    Packs {
        /// Lookback days (1-90)
        #[arg(long, default_value_t = 30)]
        days: u64,
        /// Page number (1-based)
        #[arg(long, default_value_t = 1)]
        page: u64,
        /// Max records per page
        #[arg(long, default_value_t = 20)]
        limit: u64,
    },
    /// Recharge history
    Recharge,
    /// Balance transfer history
    Transfer,
    /// Missed call alerts
    MissedCalls,
}

/// Ncell Saapati (credit & resource loans).
#[derive(Subcommand, Clone)]
pub(super) enum SaapatiCommand {
    /// List available loan options
    List {
        /// Loan category
        #[arg(long = "type", value_enum, default_value = "balance")]
        loan_type: LoanType,
    },
    /// Apply for a credit or resource loan
    Apply {
        /// Loan amount or option ID
        target: String,
        /// Loan category
        #[arg(long, value_enum, default_value = "balance")]
        category: LoanType,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without taking a loan
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
pub(super) enum LoanType {
    Balance,
    Data,
    Voice,
    Sms,
}

impl LoanType {
    fn as_api_str(self) -> &'static str {
        match self {
            Self::Balance => "BALANCE",
            Self::Data => "DATA",
            Self::Voice => "VOICE",
            Self::Sms => "SMS",
        }
    }
}

/// Balance transfer & Credit Me requests.
#[derive(Subcommand, Clone)]
pub(super) enum TransferCommand {
    /// Transfer balance (OTP-verified)
    Send {
        /// Recipient 10-digit Ncell number
        number: String,
        /// Transfer amount in Rs.
        amount: String,
        /// SMS OTP code
        #[arg(long)]
        otp: Option<String>,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without sending
        #[arg(long)]
        dry_run: bool,
    },
    /// Request balance (Credit Me)
    Request {
        /// Ncell number to request from
        number: String,
        /// Requested amount in Rs.
        amount: String,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without requesting
        #[arg(long)]
        dry_run: bool,
    },
    /// List pending balance requests
    Requests,
    /// Accept or reject a request
    Respond {
        /// Request ID from `transfer requests`
        id: String,
        #[arg(value_enum)]
        decision: RequestDecision,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without sending
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
pub(super) enum RequestDecision {
    Accept,
    Reject,
}

/// Gift a Pack & gift vouchers.
#[derive(Subcommand, Clone)]
pub(super) enum GiftCommand {
    /// Browse giftable packs
    List {
        /// Filter by type
        #[arg(long = "type", value_enum, default_value = "all")]
        gift_type: GiftFilterType,
        /// Sort column
        #[arg(long, value_enum, default_value = "price")]
        sort: GiftSort,
        /// Sort descending
        #[arg(long)]
        desc: bool,
    },
    /// Send a gift pack to a number
    Send {
        number: String,
        /// Gift product ID from `gift list`
        id: String,
        /// Sender display name
        #[arg(long)]
        from: Option<String>,
        /// Optional personal message
        #[arg(long)]
        message: Option<String>,
        /// Pay via online gateway name or ID
        #[arg(long)]
        online: Option<String>,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without purchasing
        #[arg(long)]
        dry_run: bool,
    },
    /// List received gift vouchers
    Vouchers,
    /// Activate a gift voucher
    Activate {
        /// Voucher code from `gift vouchers`
        code: String,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without activating
        #[arg(long)]
        dry_run: bool,
    },
    /// Sent or received gift history
    History {
        /// Filter history direction
        #[arg(long, value_enum, default_value = "sent")]
        kind: GiftHistoryType,
        /// Sort descending
        #[arg(long)]
        desc: bool,
    },
}

#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
pub(super) enum GiftFilterType {
    All,
    Data,
    Voice,
    Sms,
}

#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
pub(super) enum GiftSort {
    Price,
    Validity,
    Name,
}

#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
pub(super) enum GiftHistoryType {
    Sent,
    Received,
}

/// Recharge by scratch card PIN or online payment gateway.
#[derive(Subcommand, Clone)]
pub(super) enum RechargeCommand {
    /// Rates, amounts, and gateways
    Info,
    /// Redeem a recharge card PIN
    Card {
        /// Recharge voucher PIN digits
        pin: String,
        /// Target Ncell number
        #[arg(long)]
        number: Option<String>,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without recharging
        #[arg(long)]
        dry_run: bool,
    },
    /// Online gateway recharge
    Online {
        /// Recharge amount in Rs.
        amount: String,
        /// Payment gateway name or ID
        #[arg(long)]
        gateway: String,
        /// Target Ncell number
        #[arg(long)]
        number: Option<String>,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without initiating
        #[arg(long)]
        dry_run: bool,
    },
}

/// Shake & Win surprise offers.
#[derive(Subcommand, Clone)]
pub(super) enum ShakeCommand {
    /// List available Shake & Win offers
    List,
    /// Claim a Shake & Win offer by ID
    Claim {
        /// Offer ID from `ncell shake`
        id: String,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without claiming
        #[arg(long)]
        dry_run: bool,
    },
}

/// Ncell Rewardz loyalty tier, points, offers, and redemptions.
#[derive(Subcommand, Clone)]
pub(super) enum RewardzCommand {
    /// Tier, card, and points balance
    Status,
    /// List Rewardz redemption offers
    Offers {
        /// Offer category ID
        #[arg(long = "type")]
        offer_type: Option<u64>,
        /// Pagination start offset
        #[arg(long, default_value_t = 0)]
        start: u64,
        /// Max offers to display
        #[arg(long, default_value_t = 20)]
        limit: u64,
    },
    /// Redeem an offer by ID
    Redeem {
        /// Offer ID from `rewardz offers`
        id: u64,
        /// Skip confirmation prompt
        #[arg(long)]
        yes: bool,
        /// Preview without burning points
        #[arg(long)]
        dry_run: bool,
    },
    /// Points earn/burn history
    History {
        /// Filter transaction type
        #[arg(long = "type", value_enum, default_value = "all")]
        kind: RewardzHistoryType,
        /// Pagination start offset
        #[arg(long, default_value_t = 0)]
        start: u64,
        /// Max records to display
        #[arg(long, default_value_t = 20)]
        limit: u64,
    },
    /// Expiring loyalty points
    Expiring {
        /// Lookahead window in months
        #[arg(long)]
        months: Option<u64>,
        /// Pagination start offset
        #[arg(long, default_value_t = 0)]
        start: u64,
        /// Max records to display
        #[arg(long, default_value_t = 20)]
        limit: u64,
    },
}

#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
pub(super) enum RewardzHistoryType {
    All,
    Earn,
    Burn,
}

impl RewardzHistoryType {
    fn as_api_str(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Earn => "EARN",
            Self::Burn => "BURN",
        }
    }
}

pub(super) fn scalar_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => {
            let spaced = s.replace(['\r', '\n', '\t'], " ");
            clean(&spaced)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        }
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

fn display_metric(value: &Value) -> String {
    if value.is_object() {
        first_non_empty(value, &["displayText", "displayValue", "value"])
    } else {
        scalar_text(value)
    }
}

fn first_non_empty(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        let s = scalar_text(&value[*key]);
        if !s.is_empty() {
            return s;
        }
    }
    String::new()
}

fn format_date_text(value: &str) -> String {
    if value.trim().is_empty() {
        String::new()
    } else {
        ncell_cli::text::format_kathmandu_timestamp(value)
    }
}

fn first_non_empty_date(value: &Value, keys: &[&str]) -> String {
    format_date_text(&first_non_empty(value, keys))
}

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn terminal_columns() -> Option<usize> {
    (io::stdout().is_terminal() || std::env::var_os("NCELL_CAPTURED").is_some()).then(|| {
        crossterm::terminal::size()
            .map(|(cols, _)| usize::from(cols).saturating_sub(1).max(30))
            .unwrap_or(79)
    })
}

fn wrap_words(text: &str, max_width: usize) -> Vec<String> {
    let clean = collapse_ws(text);
    if clean.is_empty() || max_width == 0 {
        return vec![clean];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut cur_len = 0usize;
    for word in clean.split(' ') {
        let wlen = word.chars().count();
        let gap = usize::from(!current.is_empty());
        if cur_len + gap + wlen <= max_width {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
            cur_len += gap + wlen;
        } else {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                cur_len = 0;
            }
            if wlen <= max_width {
                current.push_str(word);
                cur_len = wlen;
            } else {
                for ch in word.chars() {
                    if cur_len >= max_width {
                        lines.push(std::mem::take(&mut current));
                        cur_len = 0;
                    }
                    current.push(ch);
                    cur_len += 1;
                }
            }
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn format_wrapped_prefixed(prefix: &str, text: &str, max_cols: Option<usize>) -> Vec<String> {
    let clean = collapse_ws(text);
    let prefix_len = prefix.chars().count();
    let Some(cols) =
        max_cols.filter(|&c| c > prefix_len + 12 && prefix_len + clean.chars().count() > c)
    else {
        return vec![format!("{prefix}{clean}")];
    };
    let indent = " ".repeat(prefix_len);
    wrap_words(&clean, cols - prefix_len)
        .into_iter()
        .enumerate()
        .map(|(i, part)| format!("{}{part}", if i == 0 { prefix } else { &indent }))
        .collect()
}

fn format_table_lines(
    headers: &[&str],
    rows: &[Vec<String>],
    max_cols: Option<usize>,
) -> Vec<String> {
    let clean_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(|c| collapse_ws(c)).collect())
        .collect();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in &clean_rows {
        for (i, cell) in row.iter().enumerate() {
            if let Some(w) = widths.get_mut(i) {
                *w = (*w).max(cell.chars().count());
            }
        }
    }
    let gap = headers.len().saturating_sub(1) * 2;
    let total_width = widths.iter().sum::<usize>() + gap;
    let mut wrap_cols = vec![false; widths.len()];
    if let Some(cols) = max_cols {
        let mut excess = total_width.saturating_sub(cols);
        while excess > 0 {
            let Some((idx, &max_w)) = widths.iter().enumerate().max_by_key(|&(i, &w)| (w, i))
            else {
                break;
            };
            let min_w = headers[idx].chars().count().max(16);
            if max_w <= min_w {
                break;
            }
            let step = excess.min(max_w - min_w);
            widths[idx] -= step;
            wrap_cols[idx] = true;
            excess -= step;
        }
    }

    let format_row = |cells: &[String]| {
        cells
            .iter()
            .enumerate()
            .map(|(i, cell)| {
                if i + 1 == cells.len() {
                    cell.clone()
                } else {
                    format!("{:<width$}", cell, width = widths[i])
                }
            })
            .collect::<Vec<_>>()
            .join("  ")
    };
    let header_cells: Vec<String> = headers.iter().map(|h| (*h).to_owned()).collect();
    let mut lines = vec![format_row(&header_cells)];
    let rendered_width = widths.iter().sum::<usize>() + gap;
    let sep_width = max_cols.map_or(rendered_width, |cols| rendered_width.min(cols));
    lines.push("-".repeat(sep_width));
    for row in &clean_rows {
        if wrap_cols.iter().any(|&w| w) {
            let per_col: Vec<Vec<String>> = row
                .iter()
                .enumerate()
                .map(|(i, cell)| {
                    if *wrap_cols.get(i).unwrap_or(&false) && cell.chars().count() > widths[i] {
                        wrap_words(cell, widths[i])
                    } else {
                        vec![cell.clone()]
                    }
                })
                .collect();
            let row_lines = per_col.iter().map(Vec::len).max().unwrap_or(1);
            for line_idx in 0..row_lines {
                let cells: Vec<String> = per_col
                    .iter()
                    .map(|parts| parts.get(line_idx).cloned().unwrap_or_default())
                    .collect();
                lines.push(format_row(&cells));
            }
        } else {
            lines.push(format_row(row));
        }
    }
    lines
}

fn print_table(headers: &[&str], rows: &[Vec<String>]) {
    for line in format_table_lines(headers, rows, terminal_columns()) {
        println!("{line}");
    }
}

fn profile_full_name(data: &Value) -> String {
    let account_name = text(&data["accountName"]).trim().to_owned();
    if !account_name.is_empty() {
        return account_name;
    }
    let sub = &data["subscriberDetail"];
    [
        text(&sub["firstName"]).trim().to_owned(),
        text(&sub["middleName"]).trim().to_owned(),
        text(&sub["lastName"]).trim().to_owned(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// Prints formatted, grouped profile sections while preserving existing labels.
pub(super) fn print_profile(number: &str, data: &Value) {
    let sub = &data["subscriberDetail"];
    let plan = {
        let display = text(&sub["ratePlanDisplayName"]).trim().to_owned();
        if display.is_empty() {
            text(&sub["ratePlanName"]).trim().to_owned()
        } else {
            display
        }
    };
    let registered = first_non_empty_date(
        sub,
        &["registrationPeriod", "registerDate", "registrationDate"],
    )
    .if_empty_then(|| {
        first_non_empty_date(
            data,
            &["registrationPeriod", "registerDate", "registrationDate"],
        )
    });
    let loan = first_non_empty(&data["paymentDetail"], &["loanAmount"])
        .if_empty_then(|| first_non_empty(data, &["loanAmount"]));
    let last_recharge = first_non_empty_date(
        &data["paymentDetail"]["paymentDetailObject"],
        &["lastRechargeDate"],
    );
    let unread_notifs = data["personalNotificationsCount"].as_u64().unwrap_or(0)
        + data["bulkNotificationsCount"].as_u64().unwrap_or(0);

    println!("Account");
    println!("  Number: {number}");
    print_kv_group(&[
        ("Name", profile_full_name(data)),
        ("Status", profile_status(&text(&data["status"])).into()),
        ("Email", text(&sub["email"]).trim().to_owned()),
        ("DOB", first_non_empty_date(sub, &["dateOfBirth", "dob"])),
        ("Registered", registered),
        (
            "Notifications",
            if unread_notifs > 0 {
                format!("{unread_notifs} unread")
            } else {
                String::new()
            },
        ),
    ]);

    println!("\nSIM & Plan");
    print_kv_group(&[
        ("SIM", text(&data["simType"]).trim().to_owned()),
        ("Plan", plan),
        (
            "Payment",
            text(&data["paymentDetail"]["paidMode"]).trim().to_owned(),
        ),
        (
            "IMSI",
            first_non_empty(&data["simDetail"], &["imsi"])
                .if_empty_then(|| first_non_empty(data, &["imsi"])),
        ),
        ("Last Recharge", last_recharge),
        ("Loan", loan),
    ]);

    let pin_puk_source = if data["pinPukDetails"].is_array() {
        data["pinPukDetails"]
            .as_array()
            .and_then(|arr| arr.first())
            .unwrap_or(&Value::Null)
    } else if data["pinPukDetails"].is_object() {
        &data["pinPukDetails"]
    } else {
        data
    };
    let pins = [
        ("PIN1", first_non_empty(pin_puk_source, &["pin1", "PIN1"])),
        ("PIN2", first_non_empty(pin_puk_source, &["pin2", "PIN2"])),
        ("PUK1", first_non_empty(pin_puk_source, &["puk1", "PUK1"])),
        ("PUK2", first_non_empty(pin_puk_source, &["puk2", "PUK2"])),
    ];
    if pins.iter().any(|(_, val)| !val.is_empty()) {
        println!("\nPIN / PUK");
        print_kv_group(&pins);
    }

    if let Some(sec) = data["supplementaryNumberList"]
        .as_array()
        .filter(|list| !list.is_empty())
    {
        let lines: Vec<String> = sec
            .iter()
            .filter_map(|item| {
                let line = if item.is_string() {
                    scalar_text(item)
                } else {
                    let num =
                        first_non_empty(item, &["id", "msisdn", "number", "supplementaryNumber"]);
                    let status = first_non_empty(item, &["paidMode", "status", "type"]);
                    if num.is_empty() {
                        String::new()
                    } else if status.is_empty() {
                        num
                    } else {
                        format!("{num} ({status})")
                    }
                };
                (!line.is_empty()).then_some(line)
            })
            .collect();
        if !lines.is_empty() {
            println!("\nSecondary Numbers");
            for line in lines {
                println!("  {line}");
            }
        }
    }

    let linked = data["linkedAccountDetails"]
        .as_array()
        .or_else(|| data["linkedAccountList"].as_array())
        .or_else(|| data["linkAccountList"].as_array());
    if let Some(list) = linked.filter(|list| !list.is_empty()) {
        let lines: Vec<String> = list
            .iter()
            .filter_map(|item| {
                let line = if item.is_string() {
                    scalar_text(item)
                } else {
                    let id = first_non_empty(item, &["msisdn", "accountId", "walletId", "name"]);
                    let label = first_non_empty(
                        item,
                        &["gatewayName", "paymentGatewayName", "accountName", "status"],
                    );
                    if id.is_empty() {
                        String::new()
                    } else if label.is_empty() {
                        id
                    } else {
                        format!("{id} ({label})")
                    }
                };
                (!line.is_empty()).then_some(line)
            })
            .collect();
        if !lines.is_empty() {
            println!("\nLinked Accounts");
            for line in lines {
                println!("  {line}");
            }
        }
    }
}

fn print_kv_group(pairs: &[(&str, String)]) {
    for (label, value) in pairs {
        if !value.is_empty() {
            println!("  {label}: {value}");
        }
    }
}

trait EmptyFallback {
    fn if_empty_then(self, f: impl FnOnce() -> String) -> String;
}

impl EmptyFallback for String {
    fn if_empty_then(self, f: impl FnOnce() -> String) -> String {
        if self.is_empty() { f() } else { self }
    }
}

fn parse_positive_amount(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let parsed: f64 = trimmed
        .parse()
        .map_err(|_| Error::InvalidInput("Amount must be a valid positive number"))?;
    if !parsed.is_finite()
        || parsed <= 0.0
        || !trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return Err(Error::InvalidInput("Amount must be a positive number"));
    }
    Ok(trimmed.to_owned())
}

fn validate_range(value: u64, min: u64, max: u64, label: &'static str) -> Result<u64> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(Error::InvalidInput(label))
    }
}

fn validate_card_pin(pin: &str) -> Result<&str> {
    let clean = pin.trim();
    if clean.len() < 6 || !clean.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::InvalidInput("Card PIN must be at least 6 digits"));
    }
    Ok(clean)
}

fn require_non_empty<'a>(raw: &'a str, label: &'static str) -> Result<&'a str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Err(Error::InvalidInput(label))
    } else {
        Ok(trimmed)
    }
}

pub(super) fn validate_command(command: &Command) -> std::result::Result<(), String> {
    let result: Result<()> = (|| {
        match command {
            Command::Sim { action } => match action {
                SimCommand::Services
                | SimCommand::Payg { .. }
                | SimCommand::Dnd { .. }
                | SimCommand::PinPuk { .. }
                | SimCommand::Volte
                | SimCommand::Tickets
                | SimCommand::ZeroBalance { .. } => {}
                SimCommand::Unsubscribe { service, .. } => {
                    require_non_empty(service, "Service code or name cannot be empty")?;
                }
                SimCommand::Block {
                    reason,
                    alt_number,
                    doc_type,
                    doc_id,
                    address,
                    ..
                } => {
                    normalize_number(alt_number)?;
                    require_non_empty(reason, "Reason cannot be empty")?;
                    require_non_empty(doc_type, "Document type cannot be empty")?;
                    require_non_empty(doc_id, "Document ID cannot be empty")?;
                    require_non_empty(address, "Address cannot be empty")?;
                }
            },
            Command::Usage { days, action: None } => {
                validate_range(*days, 1, 30, "Days must be between 1 and 30")?;
            }
            Command::Usage {
                action:
                    Some(UsageCommand::Details {
                        days,
                        page,
                        limit,
                        otp,
                        ..
                    }),
                ..
            } => {
                validate_range(*days, 1, 30, "Days must be between 1 and 30")?;
                if *page == 0 {
                    return Err(Error::InvalidInput("Page must be at least 1"));
                }
                validate_range(*limit, 1, 200, "Limit must be between 1 and 200")?;
                if let Some(code) = otp {
                    require_non_empty(code, "OTP cannot be empty")?;
                }
            }
            Command::History {
                action: HistoryCommand::Packs { days, page, limit },
            } => {
                validate_range(*days, 1, 90, "Days must be between 1 and 90")?;
                if *page == 0 {
                    return Err(Error::InvalidInput("Page must be at least 1"));
                }
                validate_range(*limit, 1, 200, "Limit must be between 1 and 200")?;
            }
            Command::Saapati {
                action: Some(SaapatiCommand::Apply { target, .. }),
            } => {
                require_non_empty(target, "Specify a loan amount or option ID")?;
            }
            Command::Transfer { action } => match action {
                TransferCommand::Send {
                    number,
                    amount,
                    otp,
                    ..
                } => {
                    normalize_number(number)?;
                    parse_positive_amount(amount)?;
                    if let Some(code) = otp {
                        require_non_empty(code, "OTP cannot be empty")?;
                    }
                }
                TransferCommand::Request { number, amount, .. } => {
                    normalize_number(number)?;
                    parse_positive_amount(amount)?;
                }
                TransferCommand::Requests => {}
                TransferCommand::Respond { id, .. } => {
                    require_non_empty(id, "Request ID cannot be empty")?;
                }
            },
            Command::Gift { action } => match action {
                GiftCommand::Send {
                    number, id, online, ..
                } => {
                    normalize_number(number)?;
                    require_non_empty(id, "Gift product ID cannot be empty")?;
                    if let Some(gw) = online {
                        require_non_empty(gw, "Payment gateway cannot be empty")?;
                    }
                }
                GiftCommand::Activate { code, .. } => {
                    require_non_empty(code, "Voucher code cannot be empty")?;
                }
                GiftCommand::List { .. } | GiftCommand::Vouchers | GiftCommand::History { .. } => {}
            },
            Command::Recharge { action } => match action {
                RechargeCommand::Info => {}
                RechargeCommand::Card { pin, number, .. } => {
                    validate_card_pin(pin)?;
                    if let Some(target) = number {
                        normalize_number(target)?;
                    }
                }
                RechargeCommand::Online {
                    amount,
                    gateway,
                    number,
                    ..
                } => {
                    parse_positive_amount(amount)?;
                    require_non_empty(gateway, "Payment gateway cannot be empty")?;
                    if let Some(target) = number {
                        normalize_number(target)?;
                    }
                }
            },
            Command::Shake {
                action: Some(ShakeCommand::Claim { id, .. }),
            } => {
                require_non_empty(id, "Shake offer ID cannot be empty")?;
            }
            Command::Rewardz {
                action:
                    Some(
                        RewardzCommand::Offers { limit, .. }
                        | RewardzCommand::History { limit, .. }
                        | RewardzCommand::Expiring { limit, .. },
                    ),
            } => {
                validate_range(*limit, 1, 100, "Limit must be between 1 and 100")?;
            }
            _ => {}
        }
        Ok(())
    })();
    result.map_err(|e| e.to_string())
}

fn mask_pin(pin: &str) -> String {
    let digits: Vec<char> = pin.chars().collect();
    if digits.len() <= 4 {
        return "*".repeat(digits.len());
    }
    let tail: String = digits[digits.len() - 4..].iter().collect();
    format!("{}{tail}", "*".repeat(digits.len() - 4))
}

fn deactivation_allowed(value: &Value) -> bool {
    value == true
        || value == 1
        || value
            .as_str()
            .is_some_and(|s| s == "1" || s.eq_ignore_ascii_case("true"))
}

fn parse_dnd_enabled(response: &Value) -> bool {
    let field = &response["dndMode"];
    if !field.is_null() {
        return field == true
            || field == 1
            || field.as_str().is_some_and(|s| {
                s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("on")
            });
    }
    response["dndStatus"] == true
        || response["dndStatus"].as_str().is_some_and(|s| {
            s == "1" || s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("on")
        })
}

fn is_payg_block_item(item: &Value) -> bool {
    let code = first_non_empty(item, &["subscriptionCode", "productCode"]);
    let name = first_non_empty(item, &["ncellName", "productName", "name"]);
    code == "5014427"
        || code.eq_ignore_ascii_case(ncell_cli::api::PAYG_BLOCK_CODE)
        || name.eq_ignore_ascii_case("Mobile Data PAYG")
        || name.eq_ignore_ascii_case("SadhaiON_PAYGBlock")
}

pub(super) fn handle_sim(runtime: &mut Runtime, action: SimCommand, json_out: bool) -> Result<()> {
    match action {
        SimCommand::Services => {
            let data = authenticated(runtime.client()?, |client, account, device_id| {
                client.subscribed_services(&account.msisdn, &account.access_token, device_id)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let mut rows = Vec::new();
            for (kind, key) in [
                ("Plan/VAS", "productList"),
                ("Digital VAS", "digitalVASList"),
            ] {
                for item in data[key].as_array().into_iter().flatten() {
                    let name = first_non_empty(item, &["ncellName", "productName", "name"]);
                    let code =
                        first_non_empty(item, &["subscriptionCode", "productCode", "serviceId"]);
                    let cat = first_non_empty(item, &["categoryName", "serviceType"]);
                    let deact = if deactivation_allowed(&item["isDeactivationAllowed"]) {
                        "Yes"
                    } else {
                        "No"
                    };
                    let expires =
                        first_non_empty_date(item, &["expiryDate", "validTill", "expDate"]);
                    rows.push(vec![
                        kind.to_owned(),
                        if code.is_empty() { "-".into() } else { code },
                        if name.is_empty() { "-".into() } else { name },
                        if cat.is_empty() { "-".into() } else { cat },
                        deact.to_owned(),
                        if expires.is_empty() {
                            "-".into()
                        } else {
                            expires
                        },
                    ]);
                }
            }
            if rows.is_empty() {
                println!("No active subscribed services.");
            } else {
                print_table(
                    &[
                        "Kind",
                        "Code",
                        "Service",
                        "Category",
                        "Deactivate",
                        "Expires",
                    ],
                    &rows,
                );
            }
        }
        SimCommand::Unsubscribe {
            service,
            yes,
            dry_run,
        } => {
            let needle = service.trim();
            if needle.is_empty() {
                return Err(Error::InvalidInput("Service code or name cannot be empty"));
            }
            let client = runtime.client()?;
            let (selected, is_digital, profile) =
                authenticated(client.clone(), |client, account, device_id| {
                    let services = client.subscribed_services(
                        &account.msisdn,
                        &account.access_token,
                        device_id,
                    )?;
                    let (item, is_digital) = find_subscribed_service(&services, needle)?;
                    let profile = client.profile(&account.msisdn, &account.access_token)?;
                    Ok((item, is_digital, profile))
                })?;
            if !deactivation_allowed(&selected["isDeactivationAllowed"]) {
                return Err(Error::InvalidInput(
                    "Ncell does not allow deactivating this service",
                ));
            }
            let code = first_non_empty(&selected, &["subscriptionCode", "productCode"]);
            let name = first_non_empty(&selected, &["productName", "ncellName", "name"]);
            if code.is_empty() || name.is_empty() {
                return Err(Error::InvalidResponse);
            }
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "unsubscribe_service",
                        "subscription_code": code,
                        "name": name,
                        "digital_vas": is_digital,
                    }),
                    format!("Would deactivate service '{name}' (code {code})."),
                );
                return Ok(());
            }
            confirm_action(
                &format!("Deactivate '{name}' (code {code})? [y/N] "),
                yes,
                "Refusing to deactivate a service without --yes in non-interactive mode",
                "Deactivation cancelled",
            )?;
            let rate_plan = text(&profile["subscriberDetail"]["ratePlanName"])
                .trim()
                .to_owned();
            let paid_mode = text(&profile["paymentDetail"]["paidMode"])
                .trim()
                .to_owned();
            let response = authenticated(client, |client, account, device_id| {
                if is_digital {
                    let vendor_id = first_non_empty(&selected, &["vendorId"]);
                    let service_id = first_non_empty(&selected, &["serviceId"]);
                    client.deactivate_digital_vas(
                        &account.msisdn,
                        &account.access_token,
                        &DigitalVasDeactivateRequest {
                            device_id,
                            subscription_code: &code,
                            product_name: &name,
                            vendor_id: &vendor_id,
                            service_id: &service_id,
                            rate_plan: &rate_plan,
                            paid_mode: &paid_mode,
                        },
                    )
                } else {
                    client.unsubscribe_product(
                        &account.msisdn,
                        &account.access_token,
                        &UnsubscribeRequest {
                            device_id,
                            subscription_code: &code,
                            product_name: &name,
                            rate_plan: &rate_plan,
                            paid_mode: &paid_mode,
                        },
                    )
                }
            })?;
            output(
                json_out,
                response,
                format!("Deactivated '{name}' (code {code})."),
            );
        }
        SimCommand::Payg {
            state,
            yes,
            dry_run,
        } => {
            let target = state.unwrap_or(PaygState::Status);
            if target == PaygState::Status {
                let services = authenticated(runtime.client()?, |client, account, device_id| {
                    client.subscribed_services(&account.msisdn, &account.access_token, device_id)
                })?;
                let matched = services["productList"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|item| is_payg_block_item(item))
                    .cloned();
                let blocked = matched.is_some();
                let sub_code = matched
                    .as_ref()
                    .map(|item| first_non_empty(item, &["subscriptionCode"]))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "5014427".into());
                output(
                    json_out,
                    json!({
                        "payg_enabled": !blocked,
                        "payg_blocked": blocked,
                        "product_code": ncell_cli::api::PAYG_BLOCK_CODE,
                        "subscription_code": sub_code,
                    }),
                    if blocked {
                        "Pay-As-You-Go (PAYG) mobile data: Disabled (PAYGBLOCK active)"
                    } else {
                        "Pay-As-You-Go (PAYG) mobile data: Enabled"
                    },
                );
                return Ok(());
            }
            let enable = target == PaygState::Enable;
            let verb = if enable { "enable" } else { "disable" };
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": format!("payg_{verb}"),
                        "product_code": ncell_cli::api::PAYG_BLOCK_CODE,
                    }),
                    format!("Would {verb} Pay-As-You-Go mobile data."),
                );
                return Ok(());
            }
            confirm_action(
                &format!(
                    "{} Pay-As-You-Go mobile data? [y/N] ",
                    if enable { "Enable" } else { "Disable" }
                ),
                yes,
                "Refusing to change PAYG setting without --yes in non-interactive mode",
                "PAYG update cancelled",
            )?;
            let response = authenticated(runtime.client()?, |client, account, device_id| {
                client.set_payg_enabled(
                    &account.msisdn,
                    &account.access_token,
                    device_id,
                    enable,
                    None,
                )
            })?;
            output(
                json_out,
                response,
                format!("Pay-As-You-Go mobile data {}d.", verb),
            );
        }
        SimCommand::Dnd {
            state,
            yes,
            dry_run,
        } => {
            let target = state.unwrap_or(PaygState::Status);
            if target == PaygState::Status {
                let response = authenticated(runtime.client()?, |client, account, _| {
                    client.dnd_status(&account.msisdn, &account.access_token)
                })?;
                let enabled = parse_dnd_enabled(&response);
                output(
                    json_out,
                    json!({
                        "dnd_enabled": enabled,
                        "raw": response,
                    }),
                    if enabled {
                        "DVAS Global DND (promo SMS & calls): Enabled (ON)"
                    } else {
                        "DVAS Global DND (promo SMS & calls): Disabled (OFF)"
                    },
                );
                return Ok(());
            }
            let enable = target == PaygState::Enable;
            let verb = if enable { "enable" } else { "disable" };
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": format!("dnd_{verb}"),
                    }),
                    format!("Would {verb} DVAS Global DND."),
                );
                return Ok(());
            }
            confirm_action(
                &format!(
                    "{} DVAS Global DND (promo SMS & calls)? [y/N] ",
                    if enable { "Enable" } else { "Disable" }
                ),
                yes,
                "Refusing to change DND setting without --yes in non-interactive mode",
                "DND update cancelled",
            )?;
            let response = authenticated(runtime.client()?, |client, account, _| {
                client.set_dnd_enabled(&account.msisdn, &account.access_token, enable)
            })?;
            output(json_out, response, format!("DVAS Global DND {}d.", verb));
        }
        SimCommand::PinPuk { instructions } => {
            let (profile, instr) = authenticated(runtime.client()?, |client, account, _| {
                if instructions {
                    std::thread::scope(|scope| {
                        let p_handle =
                            scope.spawn(|| client.profile(&account.msisdn, &account.access_token));
                        let i_handle = scope.spawn(|| {
                            client.pin_puk_instructions(&account.msisdn, &account.access_token)
                        });
                        let prof = p_handle.join().map_err(|_| Error::Network)??;
                        let ins = i_handle.join().map_err(|_| Error::Network)??;
                        Ok((prof, Some(ins)))
                    })
                } else {
                    Ok((
                        client.profile(&account.msisdn, &account.access_token)?,
                        None,
                    ))
                }
            })?;
            let details = &profile["pinPukDetails"];
            let pin1 = first_non_empty(details, &["pin1"]);
            let pin2 = first_non_empty(details, &["pin2"]);
            let puk1 = first_non_empty(details, &["puk1"]);
            let puk2 = first_non_empty(details, &["puk2"]);
            let title = instr
                .as_ref()
                .map(|v| {
                    first_non_empty(
                        &v["uploadedTitleDetail"],
                        &["contentEnglish", "contentNepali"],
                    )
                })
                .unwrap_or_default();
            let steps: Vec<String> = instr
                .as_ref()
                .and_then(|v| v["uploadedInstructionsList"].as_array())
                .into_iter()
                .flatten()
                .map(|item| first_non_empty(item, &["contentEnglish", "contentNepali"]))
                .filter(|s| !s.is_empty())
                .collect();
            let mut lines = vec![
                format!("PIN 1: {}", if pin1.is_empty() { "N/A" } else { &pin1 }),
                format!("PIN 2: {}", if pin2.is_empty() { "N/A" } else { &pin2 }),
                format!("PUK 1: {}", if puk1.is_empty() { "N/A" } else { &puk1 }),
                format!("PUK 2: {}", if puk2.is_empty() { "N/A" } else { &puk2 }),
            ];
            if instructions {
                lines.push(String::new());
                if !title.is_empty() {
                    lines.push(title.clone());
                }
                if steps.is_empty() {
                    lines.push("No instructions available.".into());
                } else {
                    for (idx, step) in steps.iter().enumerate() {
                        lines.push(format!("{}. {step}", idx + 1));
                    }
                }
            }
            output(
                json_out,
                json!({
                    "pin1": pin1,
                    "pin2": pin2,
                    "puk1": puk1,
                    "puk2": puk2,
                    "title": title,
                    "instructions": steps,
                }),
                lines.join("\n"),
            );
        }
        SimCommand::Volte => {
            let resp = authenticated(runtime.client()?, |client, account, _| {
                client.volte_eligibility(&account.msisdn, &account.access_token)
            })?;
            let eligible = resp["voLteEligible"] == true
                || resp["voLteEligible"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("true") || s == "1");
            let msg = first_non_empty(&resp, &["message", "status", "description"]);
            output(
                json_out,
                json!({"volte_eligible": eligible, "raw": resp}),
                if msg.is_empty() {
                    format!(
                        "VoLTE / HD Voice: {}",
                        if eligible { "Eligible" } else { "Not eligible" }
                    )
                } else {
                    format!(
                        "VoLTE / HD Voice: {} ({msg})",
                        if eligible { "Eligible" } else { "Not eligible" }
                    )
                },
            );
        }
        SimCommand::Tickets => {
            let resp = authenticated(runtime.client()?, |client, account, _| {
                client.trouble_tickets(&account.msisdn, &account.access_token)
            })?;
            let list = resp["troubleTicketList"]
                .as_array()
                .or_else(|| resp["queryListTroubleTicketResponse"]["troubleTicketList"].as_array())
                .or_else(|| resp["ticketList"].as_array())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if json_out {
                output(true, resp, "");
                return Ok(());
            }
            if list.is_empty() {
                println!("No trouble tickets found.");
            } else {
                for item in list {
                    let id = first_non_empty(item, &["ticketId", "id", "srNo"]);
                    let title = first_non_empty(item, &["serviceTitle", "title", "category"]);
                    let status = first_non_empty(item, &["status", "ticketStatus"]);
                    let created =
                        first_non_empty_date(item, &["createdDate", "createDate", "date"]);
                    println!("{id}  [{status}]  {title}  {created}");
                }
            }
        }
        SimCommand::ZeroBalance {
            action,
            yes,
            dry_run,
        } => {
            let target = action.unwrap_or(ZeroBalanceAction::Status);
            if target == ZeroBalanceAction::Status {
                let resp = authenticated(runtime.client()?, |client, account, _| {
                    client.zero_balance_eligibility(&account.msisdn, &account.access_token)
                })?;
                let eligible = resp["eligible"] == true
                    || resp["isEligible"] == true
                    || resp["zeroBalanceEligible"] == true;
                output(
                    json_out,
                    json!({"eligible": eligible, "raw": resp}),
                    if eligible {
                        "Zero Balance Claim: Eligible"
                    } else {
                        "Zero Balance Claim: Not eligible"
                    },
                );
                return Ok(());
            }
            if dry_run {
                output(
                    json_out,
                    json!({"dry_run": true, "action": "zero_balance_claim"}),
                    "Would claim Zero Balance resource.",
                );
                return Ok(());
            }
            confirm_action(
                "Claim Zero Balance resource? [y/N] ",
                yes,
                "Refusing to claim Zero Balance resource without --yes in non-interactive mode",
                "Zero Balance claim cancelled",
            )?;
            let resp = authenticated(runtime.client()?, |client, account, _| {
                client.claim_zero_balance(&account.msisdn, &account.access_token)
            })?;
            output(json_out, resp, "Zero Balance resource claimed.");
        }
        SimCommand::Block {
            reason,
            alt_number,
            doc_type,
            doc_id,
            address,
            yes,
            dry_run,
        } => {
            let alt = normalize_number(&alt_number)?;
            for (field, label) in [
                (reason.trim(), "Reason cannot be empty"),
                (doc_type.trim(), "Document type cannot be empty"),
                (doc_id.trim(), "Document ID cannot be empty"),
                (address.trim(), "Address cannot be empty"),
            ] {
                if field.is_empty() {
                    return Err(Error::InvalidInput(label));
                }
            }
            let params = SimBlockRequest {
                reason: reason.trim().to_owned(),
                alt_number: alt.clone(),
                document_type: doc_type.trim().to_owned(),
                document_id: doc_id.trim().to_owned(),
                address: address.trim().to_owned(),
            };
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "sim_block",
                        "reason": params.reason,
                        "alt_number": params.alt_number,
                        "document_type": params.document_type,
                        "document_id": params.document_id,
                        "address": params.address,
                    }),
                    format!("Would submit SIM block request (alternate number {alt})."),
                );
                return Ok(());
            }
            confirm_action(
                "Submit SIM block request? This may suspend SIM services. [y/N] ",
                yes,
                "Refusing to submit SIM block request without --yes in non-interactive mode",
                "SIM block cancelled",
            )?;
            let response = authenticated(runtime.client()?, |client, account, _| {
                let profile = client.profile(&account.msisdn, &account.access_token)?;
                let sr_types = client.query_sr_types(
                    &account.msisdn,
                    &account.access_token,
                    &account.device_id,
                )?;
                let sr_id = find_sim_block_sr_id(&sr_types)?;
                client.submit_sim_block(
                    &account.msisdn,
                    &account.access_token,
                    &account.device_id,
                    &profile,
                    &sr_id,
                    &params,
                )
            })?;
            output(json_out, response, "SIM block request submitted.");
        }
    }
    Ok(())
}

fn find_subscribed_service(services: &Value, needle: &str) -> Result<(Value, bool)> {
    let lower = needle.to_ascii_lowercase();
    let mut matches: Vec<(Value, bool, bool)> = Vec::new();
    for (key, is_digital) in [("productList", false), ("digitalVASList", true)] {
        for item in services[key].as_array().into_iter().flatten() {
            let fields = [
                first_non_empty(item, &["subscriptionCode"]),
                first_non_empty(item, &["productCode"]),
                first_non_empty(item, &["productName"]),
                first_non_empty(item, &["ncellName"]),
                first_non_empty(item, &["name"]),
            ];
            let exact = fields.iter().any(|f| f.eq_ignore_ascii_case(needle));
            let contains = fields
                .iter()
                .any(|f| !f.is_empty() && f.to_ascii_lowercase().contains(&lower));
            if exact || contains {
                matches.push((item.clone(), is_digital, exact));
            }
        }
    }
    if let Some((item, is_digital, _)) = matches.iter().find(|(_, _, exact)| *exact).cloned() {
        return Ok((item, is_digital));
    }
    if matches.len() == 1 {
        let (item, is_digital, _) = matches.remove(0);
        return Ok((item, is_digital));
    }
    Err(Error::InvalidInput(
        "Subscribed service not found (run `ncell sim services` to inspect active codes)",
    ))
}

fn find_sim_block_sr_id(sr_types: &Value) -> Result<String> {
    let lists = [
        sr_types["srTypeInfo"].as_array(),
        sr_types["srTypeList"].as_array(),
        sr_types["srTypes"].as_array(),
        sr_types["querySRTypesResponse"]["srTypeInfo"].as_array(),
        sr_types["querySRTypesResponse"]["srTypeList"].as_array(),
        sr_types["querySRTypesResponse"].as_array(),
        sr_types["data"].as_array(),
    ];
    for item in lists.into_iter().flatten().flatten() {
        let name = first_non_empty(
            item,
            &["srTypeName", "srType", "serviceTitle", "title", "name"],
        );
        let lower = name.to_ascii_lowercase();
        if lower.contains("sim block") || lower.contains("block/unblock") {
            let id = first_non_empty(item, &["srTypeId", "srId", "srid", "id"]);
            if !id.is_empty() {
                return Ok(id);
            }
        }
    }
    Err(Error::InvalidResponse)
}

pub(super) fn handle_usage(
    runtime: &mut Runtime,
    days: u64,
    action: Option<UsageCommand>,
    json_out: bool,
) -> Result<()> {
    match action {
        None => {
            let days = validate_range(days, 1, 30, "Days must be between 1 and 30")?;
            let data = authenticated(runtime.client()?, |client, account, device_id| {
                let profile = client.profile(&account.msisdn, &account.access_token)?;
                let (sub_id, sig_id) = subscriber_identity(&profile)?;
                client.usage_summary(
                    &account.msisdn,
                    &account.access_token,
                    device_id,
                    sub_id,
                    sig_id,
                    days,
                )
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let from_d = first_non_empty_date(&data["period"], &["from"]);
            let to_d = first_non_empty_date(&data["period"], &["to"]);
            let fallback_year = to_d
                .split('-')
                .next()
                .and_then(|y| y.parse::<i32>().ok())
                .or_else(|| from_d.split('-').next().and_then(|y| y.parse::<i32>().ok()))
                .unwrap_or_else(|| {
                    chrono::Datelike::year(
                        &chrono::Utc::now().with_timezone(&ncell_cli::text::kathmandu_offset()),
                    )
                });
            if !from_d.is_empty() && !to_d.is_empty() {
                println!("Usage summary ({from_d} to {to_d})");
            } else {
                println!("Usage summary (last {days} days)");
            }
            let spent = display_metric(&data["usageSummary"]["balanceSpent"]);
            if !spent.is_empty() {
                println!("  Balance spent: {spent}");
            }
            if let Some(cats) = data["usageSummary"]["categories"]
                .as_array()
                .filter(|l| !l.is_empty())
            {
                let rows: Vec<Vec<String>> = cats
                    .iter()
                    .map(|item| {
                        vec![
                            first_non_empty(item, &["code", "name"]).if_empty_then(|| "-".into()),
                            first_non_empty(item, &["count"]).if_empty_then(|| "0".into()),
                            display_metric(&item["volume"]).if_empty_then(|| "-".into()),
                            display_metric(&item["amount"]).if_empty_then(|| "-".into()),
                        ]
                    })
                    .collect();
                print_table(&["Category", "Count", "Usage", "Amount"], &rows);
                if let Some(daily) = data["dailyUsage"].as_array() {
                    let active_days: Vec<Vec<String>> = daily
                        .iter()
                        .filter_map(|day| {
                            let cats = day["categories"].as_array()?;
                            let has_usage = cats.iter().any(|c| {
                                c["volume"]["value"].as_f64().is_some_and(|v| v > 0.0)
                                    || c["amount"]["value"].as_f64().is_some_and(|v| v > 0.0)
                            });
                            if !has_usage {
                                return None;
                            }
                            let label = ncell_cli::text::format_kathmandu_day(
                                &first_non_empty(day, &["date"]),
                                &first_non_empty(day, &["dateLabel"]),
                                fallback_year,
                            )
                            .if_empty_then(|| "-".into());
                            let day_name = first_non_empty(day, &["dayLabel"]);
                            let when = if day_name.is_empty() {
                                label
                            } else {
                                format!("{label} ({day_name})")
                            };
                            let metric_for = |code: &str| {
                                cats.iter()
                                    .find(|c| c["code"].as_str() == Some(code))
                                    .map(|c| display_metric(&c["volume"]))
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| "-".into())
                            };
                            Some(vec![
                                when,
                                metric_for("DATA"),
                                metric_for("VOICE"),
                                metric_for("SMS"),
                            ])
                        })
                        .collect();
                    if !active_days.is_empty() {
                        println!("\nDaily Breakdown");
                        print_table(&["Date", "Data", "Voice", "SMS"], &active_days);
                    }
                }
                if let Some(recent) = data["recentUsage"]["rows"]
                    .as_array()
                    .filter(|r| !r.is_empty())
                {
                    println!("\nRecent Usage");
                    let recent_rows: Vec<Vec<String>> = recent
                        .iter()
                        .take(10)
                        .map(|item| {
                            let d = first_non_empty(item, &["dateLabel"]);
                            let t = first_non_empty(item, &["timeLabel"]);
                            let when = if !d.is_empty() && !t.is_empty() {
                                format_date_text(&format!("{d} {t}"))
                            } else {
                                first_non_empty_date(item, &["dateTime"])
                                    .if_empty_then(|| "-".into())
                            };
                            vec![
                                when,
                                first_non_empty(
                                    item,
                                    &["serviceTypeName", "category", "transactionType"],
                                )
                                .if_empty_then(|| "-".into()),
                                first_non_empty(item, &["otherNumber"])
                                    .if_empty_then(|| "-".into()),
                                display_metric(&item["volume"]).if_empty_then(|| "-".into()),
                                display_metric(&item["amount"]).if_empty_then(|| "-".into()),
                            ]
                        })
                        .collect();
                    print_table(&["Time", "Type", "Target", "Usage", "Charge"], &recent_rows);
                }
            } else {
                let list = data["transactionSummaryList"]
                    .as_array()
                    .or_else(|| data["usageSummaryList"].as_array())
                    .or_else(|| data["summaryList"].as_array());
                if let Some(items) = list.filter(|l| !l.is_empty()) {
                    let rows: Vec<Vec<String>> = items
                        .iter()
                        .map(|item| {
                            vec![
                                first_non_empty(
                                    item,
                                    &["serviceType", "usageType", "type", "name"],
                                )
                                .if_empty_then(|| "-".into()),
                                first_non_empty(
                                    item,
                                    &["usage", "totalUsage", "volume", "duration"],
                                )
                                .if_empty_then(|| "-".into()),
                                first_non_empty(item, &["amount", "totalCharge", "charge", "cost"])
                                    .if_empty_then(|| "-".into()),
                            ]
                        })
                        .collect();
                    print_table(&["Type", "Usage", "Charge"], &rows);
                } else {
                    let pairs = [
                        (
                            "Data",
                            first_non_empty(&data, &["dataUsage", "totalData", "dataVolume"]),
                        ),
                        (
                            "Voice",
                            first_non_empty(&data, &["voiceUsage", "totalVoice", "voiceDuration"]),
                        ),
                        (
                            "SMS",
                            first_non_empty(&data, &["smsUsage", "totalSms", "smsCount"]),
                        ),
                        (
                            "Total Charge",
                            first_non_empty(&data, &["totalCharge", "totalAmount", "totalCost"]),
                        ),
                    ];
                    let mut printed = false;
                    for (label, value) in pairs {
                        if !value.is_empty() {
                            println!("  {label}: {value}");
                            printed = true;
                        }
                    }
                    if !printed {
                        println!("  No usage recorded for this period.");
                    }
                }
            }
        }
        Some(UsageCommand::Details {
            days,
            category,
            otp,
            page,
            limit,
        }) => {
            let days = validate_range(days, 1, 30, "Days must be between 1 and 30")?;
            let page = validate_range(page, 1, 10_000, "Page must be at least 1")?;
            let limit = validate_range(limit, 1, 200, "Limit must be between 1 and 200")?;
            let client = runtime.client()?;
            let (account_msisdn, sub_id) = authenticated(client.clone(), |client, account, _| {
                let profile = client.profile(&account.msisdn, &account.access_token)?;
                let (sub_id, _) = subscriber_identity(&profile)?;
                Ok((account.msisdn.clone(), sub_id.to_owned()))
            })?;
            let otp_code = match otp {
                Some(code) => {
                    let trimmed = code.trim().to_owned();
                    if trimmed.is_empty() {
                        return Err(Error::InvalidInput("OTP cannot be empty"));
                    }
                    trimmed
                }
                None => {
                    if !io::stdin().is_terminal() {
                        return Err(Error::InvalidInput(
                            "Pass --otp <code> in non-interactive mode",
                        ));
                    }
                    authenticated(client.clone(), |client, account, device_id| {
                        client.cdr_request_otp(
                            &account.msisdn,
                            &account.access_token,
                            device_id,
                            &sub_id,
                        )
                    })?;
                    let entered =
                        prompt_line(&format!("Enter CDR OTP sent to {account_msisdn}: "))?;
                    let trimmed = entered.trim().to_owned();
                    if trimmed.is_empty() {
                        return Err(Error::InvalidInput("OTP cannot be empty"));
                    }
                    trimmed
                }
            };
            let details = authenticated(client, |client, account, device_id| {
                client.cdr_validate_otp(
                    &account.msisdn,
                    &account.access_token,
                    device_id,
                    &sub_id,
                    &otp_code,
                )?;
                client.cdr_details(
                    &account.msisdn,
                    &account.access_token,
                    &CdrQuery {
                        device_id,
                        sub_id: &sub_id,
                        days,
                        page_offset: page,
                        range: limit,
                    },
                )
            })?;
            let filtered: Vec<Value> = extract_cdr_records(&details)
                .into_iter()
                .filter(|item| match category {
                    CdrCategory::All => true,
                    CdrCategory::Data | CdrCategory::Voice | CdrCategory::Sms => {
                        let kind = first_non_empty(
                            item,
                            &[
                                "serviceTypeName",
                                "serviceType",
                                "usageType",
                                "transactionType",
                                "category",
                                "type",
                                "title",
                            ],
                        )
                        .if_empty_then(|| {
                            first_non_empty(&item["product"], &["processId", "name", "type"])
                        })
                        .to_ascii_uppercase();
                        match category {
                            CdrCategory::Data => kind.contains("DATA") || kind.contains("GPRS"),
                            CdrCategory::Voice => kind.contains("VOICE") || kind.contains("CALL"),
                            CdrCategory::Sms => kind.contains("SMS"),
                            CdrCategory::All => true,
                        }
                    }
                })
                .collect();
            if json_out {
                if category == CdrCategory::All {
                    script::emit_json(details);
                } else {
                    script::emit_json(json!({ "details": filtered }));
                }
                return Ok(());
            }
            if filtered.is_empty() {
                println!("No usage detail records found.");
                return Ok(());
            }
            let rows: Vec<Vec<String>> = filtered.iter().map(cdr_row).collect();
            print_table(&["Time", "Type", "Target", "Usage", "Charge"], &rows);
        }
    }
    Ok(())
}

fn extract_cdr_records(details: &Value) -> Vec<Value> {
    details["transactionDetailResponse"]["productDetailList"]
        .as_array()
        .or_else(|| details["transactionDetailResponse"]["transactionDetails"].as_array())
        .or_else(|| details["transactionDetailResponse"]["detailList"].as_array())
        .or_else(|| details["transactionDetailResponse"]["productTypeList"].as_array())
        .or_else(|| details["activityResponse"]["recentActivities"]["rows"].as_array())
        .or_else(|| details["recentActivities"]["rows"].as_array())
        .or_else(|| details["productDetailList"].as_array())
        .or_else(|| details["transactionDetails"].as_array())
        .or_else(|| details["detailList"].as_array())
        .or_else(|| details["productTypeList"].as_array())
        .cloned()
        .unwrap_or_default()
}

fn format_uom_amount(value: &Value) -> String {
    let amount = first_non_empty(value, &["amount", "charge"]);
    if amount.is_empty() {
        return String::new();
    }
    let uom = first_non_empty(value, &["uom"]);
    if uom.is_empty() {
        amount
    } else {
        format!("{uom} {amount}")
    }
}

fn cdr_row(item: &Value) -> Vec<String> {
    let when = first_non_empty_date(item, &["transactionDate", "dateTime", "startTime"])
        .if_empty_then(|| {
            let date = first_non_empty(item, &["dateLabel", "date"]);
            let time = first_non_empty(item, &["timeLabel", "time"]);
            match (date.is_empty(), time.is_empty()) {
                (false, false) => format_date_text(&format!("{date} {time}")),
                (false, true) => format_date_text(&date),
                (true, false) => time,
                (true, true) => String::new(),
            }
        })
        .if_empty_then(|| "-".into());
    let kind = first_non_empty(
        item,
        &[
            "serviceTypeName",
            "serviceType",
            "usageType",
            "title",
            "category",
            "type",
        ],
    )
    .if_empty_then(|| first_non_empty(&item["product"], &["name", "processId", "type"]))
    .if_empty_then(|| "-".into());
    let target = first_non_empty(
        item,
        &[
            "otherNumber",
            "calledNumber",
            "destination",
            "bNumber",
            "apn",
            "directionLabel",
        ],
    )
    .if_empty_then(|| first_non_empty(&item["product"], &["value"]))
    .if_empty_then(|| "-".into());
    let usage = display_metric(&item["volume"])
        .if_empty_then(|| display_metric(&item["duration"]))
        .if_empty_then(|| first_non_empty(item, &["usage", "duration", "quantity"]))
        .if_empty_then(|| display_metric(&item["usage"]))
        .if_empty_then(|| "-".into());
    let charge = display_metric(&item["amount"])
        .if_empty_then(|| first_non_empty(item, &["charge", "cost"]))
        .if_empty_then(|| format_uom_amount(&item["usage"]))
        .if_empty_then(|| "-".into());
    vec![when, kind, target, usage, charge]
}

pub(super) fn handle_history(
    runtime: &mut Runtime,
    action: HistoryCommand,
    json_out: bool,
) -> Result<()> {
    match action {
        HistoryCommand::Packs { days, page, limit } => {
            let days = validate_range(days, 1, 90, "Days must be between 1 and 90")?;
            let page = validate_range(page, 1, 10_000, "Page must be at least 1")?;
            let limit = validate_range(limit, 1, 200, "Limit must be between 1 and 200")?;
            let data = authenticated(runtime.client()?, |client, account, _| {
                client.pack_history(&account.msisdn, &account.access_token, days, page, limit)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data["productSubscriptionHistoryResponse"]
                .as_array()
                .or_else(|| {
                    data["productSubscriptionHistoryResponse"]["subscriptionHistoryList"].as_array()
                })
                .or_else(|| data["subscriptionHistoryList"].as_array())
                .or_else(|| data["historyList"].as_array())
                .or_else(|| data["productSubscriptionHistoryResponse"]["historyList"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!("No pack subscription history for the last {days} days.");
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty_date(
                            item,
                            &[
                                "subscribedDate",
                                "consentActivationTime",
                                "subscriptionDate",
                                "date",
                                "createdDate",
                                "time",
                            ],
                        )
                        .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["productName", "ncellName", "packName", "name"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["price", "amount"])
                            .if_empty_then(|| {
                                first_non_empty(&item["productOfferingPriceList"][0], &["price"])
                            })
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["status", "subscriptionStatus"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["channel", "medium"])
                            .if_empty_then(|| first_non_empty(&item["subCategory"], &["name"]))
                            .if_empty_then(|| {
                                first_non_empty(&item["techInfo"], &["subscriptionCode"])
                            })
                            .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["Date", "Pack", "Price", "Status", "Channel"], &rows);
        }
        HistoryCommand::Recharge => {
            let data = authenticated(runtime.client()?, |client, account, _| {
                client.recharge_history(&account.msisdn, &account.access_token)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data["queryRechargeLogResponse"]
                .as_array()
                .or_else(|| data["queryRechargeLogResponse"]["rechargeLogList"].as_array())
                .or_else(|| data["rechargeLogList"].as_array())
                .or_else(|| data["rechargeHistoryList"].as_array())
                .or_else(|| data["historyList"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!("No recharge history found.");
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty_date(
                            item,
                            &["rechargeDate", "date", "transactionDate", "time"],
                        )
                        .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["rechargeAmount", "amount"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["rechargeMode", "channel", "paymentMode", "mode"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["status", "rechargeStatus"])
                            .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["Date", "Amount", "Mode", "Status"], &rows);
        }
        HistoryCommand::Transfer => {
            let data = authenticated(runtime.client()?, |client, account, _| {
                client.transfer_history(&account.msisdn, &account.access_token)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data["balanceTransferHistoryResponse"]
                .as_array()
                .or_else(|| {
                    data["balanceTransferHistoryResponse"]["balanceTransferHistoryList"].as_array()
                })
                .or_else(|| data["balanceTransferHistoryList"].as_array())
                .or_else(|| data["historyList"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!("No balance transfer history found.");
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty_date(item, &["transferDate", "transactionDate", "date"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(
                            item,
                            &[
                                "transfereeSubNo",
                                "receiver",
                                "receiverMsisdn",
                                "transferorSubNo",
                                "msisdn",
                                "number",
                            ],
                        )
                        .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["transferAmount", "amount"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["status", "transferStatus"])
                            .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["Date", "Number", "Amount", "Status"], &rows);
        }
        HistoryCommand::MissedCalls => {
            let data = authenticated(runtime.client()?, |client, account, _| {
                client.missed_calls(&account.msisdn, &account.access_token)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data["missedCallsList"]
                .as_array()
                .or_else(|| data["missedCallDetails"].as_array())
                .or_else(|| data["missedCalls"].as_array())
                .or_else(|| data["list"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!("No missed call alerts.");
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty(
                            item,
                            &[
                                "callingParty",
                                "callingNumber",
                                "callerNumber",
                                "msisdn",
                                "from",
                            ],
                        )
                        .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["missedCallCount", "count"])
                            .if_empty_then(|| "1".into()),
                        first_non_empty_date(
                            item,
                            &["dateTime", "lastCalledTime", "callTime", "date"],
                        )
                        .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["Caller", "Count", "Time"], &rows);
        }
    }
    Ok(())
}

fn loan_items(data: &Value) -> Option<&Vec<Value>> {
    data["loanAmount"]
        .as_array()
        .or_else(|| data["loanValues"].as_array())
        .or_else(|| data["loanList"].as_array())
        .or_else(|| data["values"].as_array())
        .or_else(|| data["data"].as_array())
}

fn format_saapati_amount(amt: String, uom: &str) -> String {
    if amt.is_empty() {
        "-".into()
    } else if uom.is_empty() || amt.to_ascii_lowercase().contains(&uom.to_ascii_lowercase()) {
        amt
    } else {
        format!("{amt} {uom}")
    }
}

pub(super) fn handle_saapati(
    runtime: &mut Runtime,
    action: Option<SaapatiCommand>,
    json_out: bool,
) -> Result<()> {
    match action.unwrap_or(SaapatiCommand::List {
        loan_type: LoanType::Balance,
    }) {
        SaapatiCommand::List { loan_type } => {
            let data = authenticated(runtime.client()?, |client, account, _| {
                client.loan_options(
                    &account.msisdn,
                    &account.access_token,
                    loan_type.as_api_str(),
                )
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let Some(list) = loan_items(&data).filter(|l| !l.is_empty()) else {
                println!(
                    "No {} loan options available.",
                    loan_type.as_api_str().to_ascii_lowercase()
                );
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    if item.is_number() || item.is_string() {
                        let s = scalar_text(item);
                        return vec![
                            s.clone(),
                            format!("Rs. {s}"),
                            "-".into(),
                            "-".into(),
                            loan_type.as_api_str().into(),
                        ];
                    }
                    let amt = first_non_empty(item, &["loanAmount", "amount", "value"]);
                    let amt_uom = first_non_empty(item, &["amountUom"]);
                    let amount_col = format_saapati_amount(amt, &amt_uom);
                    let price =
                        first_non_empty(item, &["price", "serviceFee", "serviceCharge", "fee"]);
                    let val = first_non_empty(item, &["validity"]);
                    let val_uom = first_non_empty(item, &["validityUom"]);
                    let validity_col = format_saapati_amount(val, &val_uom);
                    vec![
                        first_non_empty(item, &["id", "loanId"]).if_empty_then(|| "-".into()),
                        amount_col,
                        if price.is_empty() {
                            "-".into()
                        } else {
                            format!("Rs. {price}")
                        },
                        validity_col,
                        first_non_empty(
                            item,
                            &["title", "description", "loanCategory", "pricePlanCode"],
                        )
                        .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["ID", "Amount", "Price", "Validity", "Details"], &rows);
        }
        SaapatiCommand::Apply {
            target,
            category,
            yes,
            dry_run,
        } => {
            let trimmed = target.trim();
            if trimmed.is_empty() {
                return Err(Error::InvalidInput("Specify a loan amount or option ID"));
            }
            let client = runtime.client()?;
            let cat_str = category.as_api_str();
            let (resolved_amount, display_label) = if category == LoanType::Balance
                && trimmed.chars().all(|c| c.is_ascii_digit() || c == '.')
            {
                let amt = parse_positive_amount(trimmed)?;
                let label = format!("Rs. {amt}");
                (amt, label)
            } else {
                let options = authenticated(client.clone(), |client, account, _| {
                    client.loan_options(&account.msisdn, &account.access_token, cat_str)
                })?;
                let items = loan_items(&options).ok_or(Error::InvalidResponse)?;
                items
                    .iter()
                    .find_map(|item| {
                        if item.is_number() || item.is_string() {
                            let s = scalar_text(item);
                            return (s == trimmed).then(|| (s.clone(), format!("Rs. {s}")));
                        }
                        let matched = [
                            "id",
                            "loanId",
                            "loanAmount",
                            "amount",
                            "value",
                            "pricePlanCode",
                            "price",
                        ]
                        .into_iter()
                        .any(|k| {
                            let v = scalar_text(&item[k]);
                            !v.is_empty() && v.eq_ignore_ascii_case(trimmed)
                        });
                        if !matched {
                            return None;
                        }
                        let resolved = first_non_empty(item, &["loanAmount", "amount", "value"])
                            .if_empty_then(|| first_non_empty(item, &["price"]));
                        if resolved.is_empty() {
                            return None;
                        }
                        let uom = first_non_empty(item, &["amountUom"]);
                        let label = format_saapati_amount(resolved.clone(), &uom);
                        Some((resolved, label))
                    })
                    .ok_or(Error::InvalidInput("Loan option ID not found"))?
            };
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "apply_loan",
                        "amount": resolved_amount,
                        "category": cat_str,
                    }),
                    format!("Would apply for {display_label} {cat_str} Saapati loan."),
                );
                return Ok(());
            }
            confirm_action(
                &format!("Apply for {cat_str} Saapati loan ({display_label})? [y/N] "),
                yes,
                "Refusing to apply for a loan without --yes in non-interactive mode",
                "Loan application cancelled",
            )?;
            let response = authenticated(client, |client, account, _| {
                client.apply_loan(
                    &account.msisdn,
                    &account.access_token,
                    &resolved_amount,
                    cat_str,
                )
            })?;
            output(
                json_out,
                response,
                format!("Saapati {cat_str} loan applied for {display_label}."),
            );
        }
    }
    Ok(())
}

pub(super) fn handle_transfer(
    runtime: &mut Runtime,
    action: TransferCommand,
    json_out: bool,
) -> Result<()> {
    match action {
        TransferCommand::Send {
            number,
            amount,
            otp,
            yes,
            dry_run,
        } => {
            let receiver = normalize_number(&number)?;
            let amount = parse_positive_amount(&amount)?;
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "balance_transfer",
                        "to": receiver,
                        "amount": amount,
                    }),
                    format!("Would transfer Rs. {amount} to {receiver}."),
                );
                return Ok(());
            }
            confirm_action(
                &format!("Transfer Rs. {amount} to {receiver}? [y/N] "),
                yes,
                "Refusing to transfer balance without --yes in non-interactive mode",
                "Balance transfer cancelled",
            )?;
            let client = runtime.client()?;
            let otp_code = match otp {
                Some(code) => {
                    let trimmed = code.trim().to_owned();
                    if trimmed.is_empty() {
                        return Err(Error::InvalidInput("OTP cannot be empty"));
                    }
                    trimmed
                }
                None => {
                    let gen_resp = authenticated(client.clone(), |client, account, device_id| {
                        client.balance_transfer(
                            &account.msisdn,
                            &account.access_token,
                            device_id,
                            &receiver,
                            &amount,
                            None,
                        )
                    })?;
                    if !io::stdin().is_terminal() {
                        output(
                            json_out,
                            json!({
                                "otp_requested": true,
                                "to": receiver,
                                "amount": amount,
                                "response": gen_resp,
                            }),
                            format!(
                                "Transfer OTP sent. Re-run with `ncell transfer send {receiver} {amount} --otp <code> --yes`."
                            ),
                        );
                        return Ok(());
                    }
                    let entered = prompt_line("Enter transfer OTP sent via SMS: ")?;
                    let trimmed = entered.trim().to_owned();
                    if trimmed.is_empty() {
                        return Err(Error::InvalidInput("OTP cannot be empty"));
                    }
                    trimmed
                }
            };
            let response = authenticated(client, |client, account, device_id| {
                client.balance_transfer(
                    &account.msisdn,
                    &account.access_token,
                    device_id,
                    &receiver,
                    &amount,
                    Some(&otp_code),
                )
            })?;
            output(
                json_out,
                response,
                format!("Transferred Rs. {amount} to {receiver}."),
            );
        }
        TransferCommand::Request {
            number,
            amount,
            yes,
            dry_run,
        } => {
            let target = normalize_number(&number)?;
            let amount = parse_positive_amount(&amount)?;
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "request_balance",
                        "from": target,
                        "amount": amount,
                    }),
                    format!("Would request Rs. {amount} from {target}."),
                );
                return Ok(());
            }
            confirm_action(
                &format!("Request Rs. {amount} from {target}? [y/N] "),
                yes,
                "Refusing to send balance request without --yes in non-interactive mode",
                "Balance request cancelled",
            )?;
            let response = authenticated(runtime.client()?, |client, account, _| {
                client.request_balance(&account.msisdn, &account.access_token, &target, &amount)
            })?;
            output(
                json_out,
                response,
                format!("Requested Rs. {amount} from {target}."),
            );
        }
        TransferCommand::Requests => {
            let data = authenticated(runtime.client()?, |client, account, _| {
                client.balance_requests(&account.msisdn, &account.access_token)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data["requestForBalanceList"]
                .as_array()
                .or_else(|| data["balanceRequests"].as_array())
                .or_else(|| data["requests"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!("No pending balance requests.");
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty(item, &["requestForBalanceId", "id", "requestId"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(
                            item,
                            &[
                                "requestedBy",
                                "requestFrom",
                                "requesterMsisdn",
                                "msisdn",
                                "from",
                            ],
                        )
                        .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["requestedAmount", "amount", "requestAmount"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["status"]).if_empty_then(|| "-".into()),
                        first_non_empty_date(
                            item,
                            &["requestedDate", "requestDate", "createdDate", "date"],
                        )
                        .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["ID", "From", "Amount", "Status", "Date"], &rows);
        }
        TransferCommand::Respond {
            id,
            decision,
            yes,
            dry_run,
        } => {
            let req_id = id.trim();
            if req_id.is_empty() {
                return Err(Error::InvalidInput("Request ID cannot be empty"));
            }
            let accept = decision == RequestDecision::Accept;
            let verb = if accept { "accept" } else { "reject" };
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "respond_balance_request",
                        "id": req_id,
                        "accept": accept,
                    }),
                    format!("Would {verb} balance request {req_id}."),
                );
                return Ok(());
            }
            confirm_action(
                &format!(
                    "{} balance request {req_id}? [y/N] ",
                    if accept { "Accept" } else { "Reject" }
                ),
                yes,
                "Refusing to respond to a balance request without --yes in non-interactive mode",
                "Response cancelled",
            )?;
            let response = authenticated(runtime.client()?, |client, account, _| {
                client.respond_balance_request(
                    &account.msisdn,
                    &account.access_token,
                    req_id,
                    accept,
                )
            })?;
            output(
                json_out,
                response,
                format!("Balance request {req_id} {verb}ed."),
            );
        }
    }
    Ok(())
}

pub(super) fn handle_gift(
    runtime: &mut Runtime,
    action: GiftCommand,
    json_out: bool,
) -> Result<()> {
    match action {
        GiftCommand::List {
            gift_type,
            sort,
            desc,
        } => {
            let sort_dir = if desc { "desc" } else { "asc" };
            let api_sort = match sort {
                GiftSort::Price => "price",
                GiftSort::Validity => "validity",
                GiftSort::Name => "price",
            };
            let mut data = authenticated(runtime.client()?, |client, account, device_id| {
                client.gift_products(
                    &account.msisdn,
                    &account.access_token,
                    device_id,
                    "instant",
                    Some(sort_dir),
                    api_sort,
                )
            })?;
            if let Some(products) = data["products"].as_array_mut() {
                if gift_type != GiftFilterType::All {
                    let needle = match gift_type {
                        GiftFilterType::Data => "data",
                        GiftFilterType::Voice => "voice",
                        GiftFilterType::Sms => "sms",
                        GiftFilterType::All => "",
                    };
                    products.retain(|item| {
                        let hay = format!(
                            "{} {} {}",
                            first_non_empty(item, &["name", "productName", "ncellName"]),
                            first_non_empty(item, &["description"]),
                            first_non_empty(item, &["type", "productType", "productCategory"])
                        )
                        .to_ascii_lowercase();
                        hay.contains(needle)
                    });
                }
                if sort == GiftSort::Name {
                    products.sort_by(|a, b| {
                        let na = first_non_empty(a, &["name", "productName", "ncellName"]);
                        let nb = first_non_empty(b, &["name", "productName", "ncellName"]);
                        if desc { nb.cmp(&na) } else { na.cmp(&nb) }
                    });
                }
            }
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data["products"]
                .as_array()
                .or_else(|| data["productList"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!("No gift packs available.");
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    let price = first_non_empty(item, &["totalPrice", "price"]);
                    vec![
                        first_non_empty(item, &["id", "productId"]).if_empty_then(|| "-".into()),
                        first_non_empty(item, &["name", "productName", "ncellName"])
                            .if_empty_then(|| "-".into()),
                        if price.is_empty() {
                            "-".into()
                        } else {
                            format!("Rs. {price}")
                        },
                        first_non_empty(item, &["giftingMethod", "type", "productType"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["description", "validity", "validityPeriod"])
                            .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["ID", "Name", "Price", "Method", "Description"], &rows);
        }
        GiftCommand::Send {
            number,
            id,
            from,
            message,
            online,
            yes,
            dry_run,
        } => {
            let giftee = normalize_number(&number)?;
            let product_id = id.trim();
            if product_id.is_empty() {
                return Err(Error::InvalidInput("Gift product ID cannot be empty"));
            }
            let client = runtime.client()?;
            let (product, default_name, gateway_id) =
                authenticated(client.clone(), |client, account, device_id| {
                    let catalog = client.gift_products(
                        &account.msisdn,
                        &account.access_token,
                        device_id,
                        "instant",
                        None,
                        "price",
                    )?;
                    let products = catalog["products"]
                        .as_array()
                        .or_else(|| catalog["productList"].as_array())
                        .ok_or(Error::InvalidResponse)?;
                    let product = products
                        .iter()
                        .find(|p| first_non_empty(p, &["id", "productId"]) == product_id)
                        .cloned()
                        .ok_or(Error::InvalidInput("Gift product ID not found"))?;
                    let gifter_name = match &from {
                        Some(name) if !name.trim().is_empty() => name.trim().to_owned(),
                        _ => {
                            let prof = client.profile(&account.msisdn, &account.access_token)?;
                            let name = profile_full_name(&prof);
                            if name.is_empty() {
                                account.msisdn.clone()
                            } else {
                                name
                            }
                        }
                    };
                    let gw = match &online {
                        Some(spec) => Some(resolve_gateway_id(
                            &client.payment_gateways(&account.msisdn, &account.access_token)?,
                            Some(spec),
                        )?),
                        None => None,
                    };
                    Ok((product, gifter_name, gw))
                })?;
            let product_name = first_non_empty(&product, &["name", "productName", "ncellName"]);
            let price = first_non_empty(&product, &["totalPrice", "price"]);
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "gift_send",
                        "to": giftee,
                        "product_id": product_id,
                        "name": product_name,
                        "price": price,
                        "online_gateway": gateway_id,
                    }),
                    format!("Would gift '{product_name}' (Rs. {price}) to {giftee}."),
                );
                return Ok(());
            }
            confirm_action(
                &format!("Gift '{product_name}' (Rs. {price}) to {giftee}? [y/N] "),
                yes,
                "Refusing to send a gift without --yes in non-interactive mode",
                "Gift cancelled",
            )?;
            let response = authenticated(client, |client, account, device_id| {
                if let Some(ref gw) = gateway_id {
                    client.initiate_online_gift(
                        &account.msisdn,
                        &account.access_token,
                        &OnlineGiftRequest {
                            device_id,
                            gateway_id: gw,
                            product: &product,
                            giftee_msisdn: &giftee,
                            gifter_name: &default_name,
                            message: message.as_deref(),
                        },
                    )
                } else {
                    client.gift_purchase(
                        &account.msisdn,
                        &account.access_token,
                        product_id,
                        &giftee,
                        &default_name,
                        message.as_deref(),
                    )
                }
            })?;
            if json_out {
                script::emit_json(response);
            } else if gateway_id.is_some() {
                println!("Online gift payment initiated for '{product_name}' to {giftee}.");
                print_payment_redirect(&response);
            } else {
                println!("Gift '{product_name}' sent to {giftee}.");
            }
        }
        GiftCommand::Vouchers => {
            let data = authenticated(runtime.client()?, |client, account, device_id| {
                client.gift_vouchers(&account.msisdn, &account.access_token, device_id)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data["products"]
                .as_array()
                .or_else(|| data["voucherList"].as_array())
                .or_else(|| data["vouchers"].as_array())
                .or_else(|| data["receivedVouchers"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!("No received gift vouchers.");
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty(item, &["voucherCode", "code", "id"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["productName", "name", "voucherName"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["status", "gifterName"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty_date(item, &["voucherExpiry", "expiryDate", "validTill"])
                            .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["Code", "Voucher", "Status", "Expires"], &rows);
        }
        GiftCommand::Activate { code, yes, dry_run } => {
            let voucher_code = code.trim();
            if voucher_code.is_empty() {
                return Err(Error::InvalidInput("Voucher code cannot be empty"));
            }
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "activate_voucher",
                        "code": voucher_code,
                    }),
                    format!("Would activate gift voucher {voucher_code}."),
                );
                return Ok(());
            }
            confirm_action(
                &format!("Activate gift voucher {voucher_code}? [y/N] "),
                yes,
                "Refusing to activate voucher without --yes in non-interactive mode",
                "Voucher activation cancelled",
            )?;
            let response = authenticated(runtime.client()?, |client, account, device_id| {
                client.activate_voucher(
                    &account.msisdn,
                    &account.access_token,
                    device_id,
                    voucher_code,
                )
            })?;
            output(
                json_out,
                response,
                format!("Activated gift voucher {voucher_code}."),
            );
        }
        GiftCommand::History { kind, desc } => {
            let api_kind = match kind {
                GiftHistoryType::Sent => "purchased",
                GiftHistoryType::Received => "received",
            };
            let sort_dir = if desc { "desc" } else { "asc" };
            let data = authenticated(runtime.client()?, |client, account, device_id| {
                client.gift_history(
                    &account.msisdn,
                    &account.access_token,
                    device_id,
                    api_kind,
                    sort_dir,
                    "validity",
                )
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data["products"]
                .as_array()
                .or_else(|| data["giftHistoryList"].as_array())
                .or_else(|| data["historyList"].as_array())
                .or_else(|| data["gifts"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!(
                    "No {} gift history found.",
                    match kind {
                        GiftHistoryType::Sent => "sent",
                        GiftHistoryType::Received => "received",
                    }
                );
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty_date(
                            item,
                            &["purchasedDate", "date", "giftDate", "createdDate"],
                        )
                        .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["productName", "name", "packName"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["gifteeMsisdn", "gifterMsisdn", "msisdn"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["status"]).if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["Date", "Pack", "Number", "Status"], &rows);
        }
    }
    Ok(())
}

fn gateway_list(gateways_resp: &Value) -> &[Value] {
    gateways_resp["responseData"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|entry| entry["paymentGateways"].as_array())
        .or_else(|| gateways_resp["paymentGatewayList"].as_array())
        .or_else(|| gateways_resp["paymentGateways"].as_array())
        .or_else(|| gateways_resp["gatewayList"].as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn resolve_gateway_id(gateways_resp: &Value, spec: Option<&str>) -> Result<String> {
    let list = gateway_list(gateways_resp);
    if list.is_empty() {
        return Err(Error::InvalidInput("No payment gateways returned by Ncell"));
    }
    if let Some(raw) = spec {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        for item in list {
            let id = first_non_empty(
                item,
                &["paymentGatewayIdentifier", "gatewayIdentifier", "id"],
            );
            let name = first_non_empty(
                item,
                &["displayName", "gatewayName", "paymentGatewayName", "name"],
            );
            if !id.is_empty()
                && (id.eq_ignore_ascii_case(trimmed)
                    || name.eq_ignore_ascii_case(trimmed)
                    || (!name.is_empty() && name.to_ascii_lowercase().contains(&lower)))
            {
                return Ok(id);
            }
        }
        return Err(Error::InvalidInput(
            "Payment gateway not found (run `ncell recharge info` to list gateways)",
        ));
    }
    if list.len() == 1 {
        let id = first_non_empty(
            &list[0],
            &["paymentGatewayIdentifier", "gatewayIdentifier", "id"],
        );
        if !id.is_empty() {
            return Ok(id);
        }
    }
    Err(Error::InvalidInput(
        "Multiple payment gateways available; pass --gateway <name_or_id> (see `ncell recharge info`)",
    ))
}

fn print_payment_redirect(response: &Value) {
    let payload = if response["payload"].is_object() {
        &response["payload"]
    } else {
        response
    };
    let url = first_non_empty(
        payload,
        &["paymentUrl", "redirectUrl", "url", "paymentGatewayUrl"],
    );
    if !url.is_empty() {
        println!("Payment URL: {url}");
    }
    let tx = first_non_empty(payload, &["transactionId", "referenceId", "transaction_id"]);
    if !tx.is_empty() {
        println!("Transaction ID: {tx}");
    }
}

pub(super) fn handle_recharge(
    runtime: &mut Runtime,
    action: RechargeCommand,
    json_out: bool,
) -> Result<()> {
    match action {
        RechargeCommand::Info => {
            let (rates, quick, gateways) =
                authenticated(runtime.client()?, |client, account, _| {
                    let rates = client.recharge_rates(&account.msisdn, &account.access_token)?;
                    let quick =
                        client.recharge_quick_amounts(&account.msisdn, &account.access_token)?;
                    let gateways =
                        client.payment_gateways(&account.msisdn, &account.access_token)?;
                    Ok((rates, quick, gateways))
                })?;
            if json_out {
                script::emit_json(json!({
                    "rates": rates,
                    "quick_amounts": quick,
                    "gateways": gateways,
                }));
                return Ok(());
            }
            let gw_items = gateway_list(&gateways);
            if !gw_items.is_empty() {
                println!("Payment Gateways");
                let rows: Vec<Vec<String>> = gw_items
                    .iter()
                    .map(|item| {
                        vec![
                            first_non_empty(
                                item,
                                &["paymentGatewayIdentifier", "gatewayIdentifier", "id"],
                            )
                            .if_empty_then(|| "-".into()),
                            first_non_empty(
                                item,
                                &["displayName", "gatewayName", "paymentGatewayName", "name"],
                            )
                            .if_empty_then(|| "-".into()),
                            first_non_empty(item, &["status"]).if_empty_then(|| "-".into()),
                        ]
                    })
                    .collect();
                print_table(&["ID", "Gateway", "Status"], &rows);
            }
            if let Some(amounts) = quick["quickAmounts"]
                .as_array()
                .or_else(|| quick["quickAmountList"].as_array())
                .or_else(|| quick["rechargeQuickAmountList"].as_array())
                .filter(|l| !l.is_empty())
            {
                let vals: Vec<String> = amounts
                    .iter()
                    .map(|a| {
                        if a.is_string() || a.is_number() {
                            scalar_text(a)
                        } else {
                            let amt = first_non_empty(a, &["amount", "rechargeAmount", "value"]);
                            let badge = first_non_empty(a, &["badgeText"]);
                            if badge.is_empty() {
                                amt
                            } else {
                                format!("Rs. {amt} ({badge})")
                            }
                        }
                    })
                    .filter(|s| !s.is_empty())
                    .collect();
                if !vals.is_empty() {
                    println!("\nQuick Amounts: {}", vals.join(", "));
                }
            }
            let min_amt = first_non_empty(&rates["rates"], &["rechargeMinAmount", "minAmount"])
                .if_empty_then(|| first_non_empty(&rates, &["minAmount", "minRechargeAmount"]));
            let max_amt = first_non_empty(&rates["rates"], &["rechargeMaxAmount", "maxAmount"])
                .if_empty_then(|| first_non_empty(&rates, &["maxAmount", "maxRechargeAmount"]));
            if !min_amt.is_empty() || !max_amt.is_empty() {
                println!("\nRecharge Limits: Rs. {min_amt} - Rs. {max_amt}");
            }
            if let Some(bands) = quick["bands"].as_array().filter(|b| !b.is_empty()) {
                let band_rows: Vec<Vec<String>> = bands
                    .iter()
                    .filter_map(|band| {
                        let start = first_non_empty(band, &["startBand"]);
                        let end = first_non_empty(band, &["endBand"]);
                        let bonus = first_non_empty(band, &["resourceAmount"]);
                        let uom = first_non_empty(band, &["resourceUOM"]);
                        if start.is_empty() || bonus.is_empty() {
                            return None;
                        }
                        let end_val = end.parse::<f64>().unwrap_or(0.0);
                        let range = if end.is_empty() || end_val >= 1_000_000.0 {
                            format!("Rs. {start}+")
                        } else {
                            format!("Rs. {start} - {end}")
                        };
                        let bonus_text = if uom.eq_ignore_ascii_case("rs") {
                            format!("+Rs. {bonus}")
                        } else if uom.is_empty() {
                            format!("+{bonus}")
                        } else {
                            format!("+{bonus} {uom}")
                        };
                        Some(vec![range, bonus_text])
                    })
                    .collect();
                if !band_rows.is_empty() {
                    println!("\nBonus Tiers");
                    print_table(&["Recharge Range", "Bonus"], &band_rows);
                }
            }
        }
        RechargeCommand::Card {
            pin,
            number,
            yes,
            dry_run,
        } => {
            let clean_pin = validate_card_pin(&pin)?;
            let explicit_target = number.as_deref().map(normalize_number).transpose()?;
            if dry_run {
                let target_label = explicit_target
                    .clone()
                    .unwrap_or_else(|| "active account".into());
                let masked = mask_pin(clean_pin);
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "manual_recharge",
                        "target": target_label,
                        "pin_masked": masked,
                    }),
                    format!("Would recharge {target_label} using PIN {masked}."),
                );
                return Ok(());
            }
            let masked = mask_pin(clean_pin);
            confirm_action(
                &format!(
                    "Recharge {} using card PIN {masked}? [y/N] ",
                    explicit_target.as_deref().unwrap_or("your number")
                ),
                yes,
                "Refusing to recharge without --yes in non-interactive mode",
                "Recharge cancelled",
            )?;
            let response = authenticated(runtime.client()?, |client, account, device_id| {
                let target = explicit_target.as_deref().unwrap_or(&account.msisdn);
                client.manual_recharge(
                    &account.msisdn,
                    &account.access_token,
                    device_id,
                    target,
                    clean_pin,
                )
            })?;
            output(json_out, response, "Card recharge submitted.");
        }
        RechargeCommand::Online {
            amount,
            gateway,
            number,
            yes,
            dry_run,
        } => {
            let amount = parse_positive_amount(&amount)?;
            let explicit_target = number.as_deref().map(normalize_number).transpose()?;
            let client = runtime.client()?;
            let (gw_id, active_msisdn) = authenticated(client.clone(), |client, account, _| {
                let gateways = client.payment_gateways(&account.msisdn, &account.access_token)?;
                let gw_id = resolve_gateway_id(&gateways, Some(&gateway))?;
                Ok((gw_id, account.msisdn.clone()))
            })?;
            let target = explicit_target.unwrap_or(active_msisdn);
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "online_recharge",
                        "target": target,
                        "amount": amount,
                        "gateway": gw_id,
                    }),
                    format!(
                        "Would initiate Rs. {amount} online recharge for {target} via {gw_id}."
                    ),
                );
                return Ok(());
            }
            confirm_action(
                &format!("Initiate Rs. {amount} online recharge for {target} via {gw_id}? [y/N] "),
                yes,
                "Refusing to initiate online recharge without --yes in non-interactive mode",
                "Online recharge cancelled",
            )?;
            let response = authenticated(client, |client, account, _| {
                client.initiate_online_recharge(
                    &account.msisdn,
                    &account.access_token,
                    &gw_id,
                    &amount,
                    &target,
                )
            })?;
            if json_out {
                script::emit_json(response);
            } else {
                println!("Online recharge initiated for {target} (Rs. {amount}).");
                print_payment_redirect(&response);
            }
        }
    }
    Ok(())
}

pub(super) fn loyalty_cache_path(dir: &Path, msisdn: &str) -> Option<PathBuf> {
    let digits: String = msisdn.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    Some(dir.join(format!("loyalty-{digits}.json")))
}

fn load_cached_loyalty(msisdn: &str) -> Option<LoyaltySession> {
    let path = loyalty_cache_path(&plan_cache_dir()?, msisdn)?;
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_cached_loyalty(msisdn: &str, session: &LoyaltySession) {
    let Some(dir) = plan_cache_dir() else {
        return;
    };
    let Some(path) = loyalty_cache_path(&dir, msisdn) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(json) = serde_json::to_vec(session) else {
        return;
    };
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
        {
            let _ = file.write_all(&json);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::write(path, json);
    }
}

fn ensure_loyalty_session(client: &Client, account: &Account) -> Result<LoyaltySession> {
    if let Some(cached) = load_cached_loyalty(&account.msisdn) {
        if !cached.is_expired() {
            return Ok(cached);
        }
        if let Some(ref refresh_tok) = cached.refresh_token
            && let Ok(refreshed) = client.loyalty_refresh(&cached.encrypted_msisdn, refresh_tok)
        {
            save_cached_loyalty(&account.msisdn, &refreshed);
            return Ok(refreshed);
        }
    }
    let encrypted = client.loyalty_encrypt_msisdn(&account.msisdn, &account.access_token)?;
    let fresh = client.loyalty_token(&encrypted)?;
    save_cached_loyalty(&account.msisdn, &fresh);
    Ok(fresh)
}

pub(super) fn handle_rewardz(
    runtime: &mut Runtime,
    action: Option<RewardzCommand>,
    json_out: bool,
) -> Result<()> {
    match action.unwrap_or(RewardzCommand::Status) {
        RewardzCommand::Status => {
            let (card, details) = authenticated(runtime.client()?, |client, account, _| {
                let card = client.loyalty_card(&account.msisdn, &account.access_token)?;
                let loyalty = ensure_loyalty_session(client, account)?;
                let details = client.loyalty_details(&loyalty)?;
                Ok((card, details))
            })?;
            if json_out {
                script::emit_json(json!({ "card": card, "details": details }));
                return Ok(());
            }
            println!("Ncell Rewardz");
            let member = if details["loyaltyDetails"].is_object() {
                &details["loyaltyDetails"]
            } else {
                &details
            };
            let next_tier_text = member["nextTier"]
                .as_array()
                .and_then(|arr| arr.first())
                .map(|next| {
                    let name = first_non_empty(next, &["tierName", "name"]);
                    let rem = next["remainingValue"]
                        .as_f64()
                        .or_else(|| member["progress"]["remainingValue"].as_f64());
                    let pct = member["progress"]["progressPercentage"].as_f64();
                    match (rem, pct) {
                        (Some(r), Some(p)) => format!("{name} ({p:.1}% — spend Rs. {r:.2} more)"),
                        (Some(r), None) => format!("{name} (spend Rs. {r:.2} more)"),
                        _ => name,
                    }
                })
                .unwrap_or_default();
            print_kv_group(&[
                (
                    "Tier",
                    first_non_empty(&card, &["loyalty", "loyaltyTier", "tierName", "tier"])
                        .if_empty_then(|| {
                            first_non_empty(&member["currentTier"], &["tierName", "name"])
                        })
                        .if_empty_then(|| first_non_empty(member, &["tierName", "tier"])),
                ),
                (
                    "Points",
                    first_non_empty(
                        member,
                        &[
                            "currentPoints",
                            "availablePoints",
                            "pointsBalance",
                            "totalPoints",
                            "points",
                        ],
                    )
                    .if_empty_then(|| {
                        first_non_empty(&card, &["loyaltyPoints", "availablePoints", "points"])
                    }),
                ),
                (
                    "Card",
                    first_non_empty(&card, &["loyaltyCardNumber", "cardNumber", "loyaltyId"]),
                ),
                (
                    "Status",
                    first_non_empty(&card, &["loyaltyStatus", "status"])
                        .if_empty_then(|| first_non_empty(member, &["status"])),
                ),
                (
                    "Enrolled",
                    first_non_empty_date(member, &["enrollmentDate"]),
                ),
                (
                    "Valid Till",
                    first_non_empty_date(&member["currentTier"]["validity"], &["to"]),
                ),
                ("Next Tier", next_tier_text),
            ]);
            let tier_desc = first_non_empty(&member["currentTier"], &["tierDescription"]);
            if !tier_desc.is_empty() {
                for line in format_wrapped_prefixed("  Info: ", &tier_desc, terminal_columns()) {
                    println!("{line}");
                }
            }
        }
        RewardzCommand::Offers {
            offer_type,
            start,
            limit,
        } => {
            let limit = validate_range(limit, 1, 100, "Limit must be between 1 and 100")?;
            let data = authenticated(runtime.client()?, |client, account, _| {
                let loyalty = ensure_loyalty_session(client, account)?;
                client.loyalty_offers(&loyalty, offer_type, start, limit)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data["redemptionProducts"]
                .as_array()
                .or_else(|| data["offers"].as_array())
                .or_else(|| data["data"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                let notice = first_non_empty(&data, &["respDesc", "message"]);
                if notice.is_empty() {
                    println!("No Rewardz offers found.");
                } else {
                    for line in format_wrapped_prefixed("", &notice, terminal_columns()) {
                        println!("{line}");
                    }
                }
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty(item, &["offerId", "id"]).if_empty_then(|| "-".into()),
                        first_non_empty(item, &["offerName", "name"]).if_empty_then(|| "-".into()),
                        first_non_empty(item, &["points", "pointsRequired", "loyaltyPoints"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["subOfferTypeName", "offerTypeName", "category"])
                            .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["ID", "Offer", "Points", "Category"], &rows);
        }
        RewardzCommand::Redeem { id, yes, dry_run } => {
            let client = runtime.client()?;
            let offer = authenticated(client.clone(), |client, account, _| {
                let loyalty = ensure_loyalty_session(client, account)?;
                let offers = client.loyalty_offers(&loyalty, None, 0, 100)?;
                let list = offers["redemptionProducts"]
                    .as_array()
                    .or_else(|| offers["offers"].as_array())
                    .or_else(|| offers["data"].as_array())
                    .ok_or(Error::InvalidResponse)?;
                list.iter()
                    .find(|item| item["offerId"].as_u64() == Some(id))
                    .cloned()
                    .ok_or(Error::InvalidInput("Rewardz offer ID not found"))
            })?;
            let name = first_non_empty(&offer, &["offerName", "offerDescription"]);
            let points = first_non_empty(&offer, &["points", "pointsRequired", "loyaltyPoints"]);
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "rewardz_redeem",
                        "offer_id": id,
                        "name": name,
                        "points": points,
                    }),
                    format!("Would redeem '{name}' (ID {id}) for {points} points."),
                );
                return Ok(());
            }
            confirm_action(
                &format!("Redeem '{name}' for {points} points? [y/N] "),
                yes,
                "Refusing to redeem Rewardz offer without --yes in non-interactive mode",
                "Redemption cancelled",
            )?;
            let response = authenticated(client, |client, account, _| {
                let loyalty = ensure_loyalty_session(client, account)?;
                client.loyalty_redeem(&loyalty, &offer)
            })?;
            output(json_out, response, format!("Redeemed '{name}'."));
        }
        RewardzCommand::History { kind, start, limit } => {
            let limit = validate_range(limit, 1, 100, "Limit must be between 1 and 100")?;
            let data = authenticated(runtime.client()?, |client, account, _| {
                let loyalty = ensure_loyalty_session(client, account)?;
                client.loyalty_history(&loyalty, kind.as_api_str(), start, limit)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data
                .as_array()
                .or_else(|| data["transactions"].as_array())
                .or_else(|| data["history"].as_array())
                .or_else(|| data["data"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!("No Rewardz history found.");
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty_date(item, &["date", "transactionDate", "createdDate"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["activity", "transactionType", "type"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["rewardPoints", "points", "transactionPoints"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(
                            item,
                            &["productname", "description", "remarks", "offerName"],
                        )
                        .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["Date", "Type", "Points", "Description"], &rows);
        }
        RewardzCommand::Expiring {
            months,
            start,
            limit,
        } => {
            let limit = validate_range(limit, 1, 100, "Limit must be between 1 and 100")?;
            let data = authenticated(runtime.client()?, |client, account, _| {
                let loyalty = ensure_loyalty_session(client, account)?;
                client.loyalty_expiring(&loyalty, months, start, limit)
            })?;
            if json_out {
                script::emit_json(data);
                return Ok(());
            }
            let items = data
                .as_array()
                .or_else(|| data["expiryPoints"].as_array())
                .or_else(|| data["expiringPoints"].as_array())
                .or_else(|| data["data"].as_array());
            let Some(list) = items.filter(|l| !l.is_empty()) else {
                println!("No expiring Rewardz points found.");
                return Ok(());
            };
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|item| {
                    vec![
                        first_non_empty_date(item, &["expiryDate", "validTill", "date"])
                            .if_empty_then(|| "-".into()),
                        first_non_empty(item, &["points", "expiringPoints"])
                            .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["Expiry Date", "Points"], &rows);
        }
    }
    Ok(())
}

pub(super) fn handle_centers(
    runtime: &mut Runtime,
    query: Option<String>,
    json_out: bool,
) -> Result<()> {
    let mut data = authenticated(runtime.client()?, |client, account, _| {
        client.centers(&account.msisdn, &account.access_token)
    })?;
    let filter_lower = query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_ascii_lowercase);
    if let Some(ref needle) = filter_lower
        && let Some(list) = data["locationList"].as_array_mut()
    {
        list.retain(|loc| {
            [
                "locationName",
                "centerName",
                "name",
                "city",
                "district",
                "address",
                "street",
                "telephoneNumber",
            ]
            .iter()
            .any(|k| scalar_text(&loc[*k]).to_ascii_lowercase().contains(needle))
        });
    }
    if json_out {
        script::emit_json(data);
        return Ok(());
    }
    let Some(list) = data["locationList"].as_array().filter(|l| !l.is_empty()) else {
        println!("No Ncell Centers matched.");
        return Ok(());
    };
    let rows: Vec<Vec<String>> = list
        .iter()
        .map(|loc| {
            let addr = [
                first_non_empty(loc, &["address", "street"]),
                first_non_empty(loc, &["city", "district"]),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
            let lat = first_non_empty(loc, &["latitude"]);
            let lon = first_non_empty(loc, &["longitude"]);
            let coords = if !lat.is_empty() && !lon.is_empty() {
                format!("{lat},{lon}")
            } else {
                "-".into()
            };
            vec![
                first_non_empty(loc, &["locationName", "centerName", "name", "city"])
                    .if_empty_then(|| "-".into()),
                if addr.is_empty() { "-".into() } else { addr },
                first_non_empty(
                    loc,
                    &["telephoneNumber", "contactNumber", "phone", "mobile"],
                )
                .if_empty_then(|| "-".into()),
                first_non_empty(loc, &["openingHours", "workingHours", "hours"])
                    .if_empty_then(|| "-".into()),
                coords,
            ]
        })
        .collect();
    print_table(&["Center", "Address", "Phone", "Hours", "Coords"], &rows);
    Ok(())
}

pub(super) fn print_linked_accounts(active_msisdn: &str, profile: &Value, json_out: bool) {
    let primary_mode = first_non_empty(&profile["paymentDetail"], &["paidMode"])
        .if_empty_then(|| "Prepaid".into());
    let mut list = vec![json!({
        "msisdn": active_msisdn,
        "role": "Primary",
        "paidMode": primary_mode,
        "active": true,
    })];
    if let Some(supps) = profile["supplementaryNumberList"].as_array() {
        for item in supps {
            let num = if let Some(s) = item.as_str() {
                s.trim().to_owned()
            } else {
                first_non_empty(
                    item,
                    &[
                        "msisdn",
                        "supplementaryNum",
                        "supplementaryPhoneNumber",
                        "id",
                    ],
                )
            };
            if num.is_empty() || num == active_msisdn {
                continue;
            }
            let mode = if item.is_object() {
                first_non_empty(item, &["paidMode"]).if_empty_then(|| "Prepaid".into())
            } else {
                "Prepaid".into()
            };
            list.push(json!({
                "msisdn": num,
                "role": "Secondary",
                "paidMode": mode,
                "active": false,
            }));
        }
    }
    if json_out {
        output(true, json!(list), "");
        return;
    }
    let rows: Vec<Vec<String>> = list
        .iter()
        .map(|a| {
            vec![
                first_non_empty(a, &["msisdn"]),
                first_non_empty(a, &["role"]),
                first_non_empty(a, &["paidMode"]),
                if a["active"] == true {
                    "Active".into()
                } else {
                    String::new()
                },
            ]
        })
        .collect();
    print_table(&["Number", "Role", "Mode", "Status"], &rows);
}

pub(super) fn print_favorite_plans(resp: &Value, json_out: bool) {
    let list = resp["favoriteProductList"]
        .as_array()
        .or_else(|| resp["availablePackages"].as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if json_out {
        output(true, resp.clone(), "");
        return;
    }
    if list.is_empty() {
        println!("No favorite plans saved.");
        return;
    }
    let rows: Vec<Vec<String>> = list
        .iter()
        .map(|p| {
            vec![
                first_non_empty(p, &["id", "productId"]).if_empty_then(|| "-".into()),
                first_non_empty(&p["displayInfo"], &["displayName"])
                    .if_empty_then(|| first_non_empty(p, &["ncellName", "name"])),
                first_non_empty(&p["productOfferingPrice"], &["price"])
                    .if_empty_then(|| first_non_empty(p, &["price"])),
                first_non_empty(p, &["categoryName"]).if_empty_then(|| "-".into()),
            ]
        })
        .collect();
    print_table(&["ID", "Plan", "Price", "Category"], &rows);
}

pub(super) fn handle_roaming(
    runtime: &mut Runtime,
    action: RoamingCommand,
    json_out: bool,
) -> Result<()> {
    match action {
        RoamingCommand::Countries { query } => {
            let resp = authenticated(runtime.client()?, |client, account, _| {
                let prof = client.profile(&account.msisdn, &account.access_token)?;
                let rate_plan =
                    first_non_empty(&prof["subscriberDetail"], &["ratePlanId", "ratePlanName"]);
                let paid_mode = first_non_empty(&prof["paymentDetail"], &["paidMode"]);
                client.roaming_countries(
                    &account.msisdn,
                    &account.access_token,
                    &rate_plan,
                    &paid_mode,
                )
            })?;
            let q = query.unwrap_or_default().trim().to_ascii_lowercase();
            let list: Vec<&Value> = resp["countryList"]
                .as_array()
                .or_else(|| resp["countries"].as_array())
                .into_iter()
                .flatten()
                .filter(|c| {
                    q.is_empty()
                        || first_non_empty(c, &["countryName", "name", "countryCode"])
                            .to_ascii_lowercase()
                            .contains(&q)
                })
                .collect();
            if json_out {
                output(true, json!({"countries": list}), "");
                return Ok(());
            }
            if list.is_empty() {
                println!("No roaming countries matched.");
                return Ok(());
            }
            let rows: Vec<Vec<String>> = list
                .iter()
                .map(|c| {
                    vec![
                        first_non_empty(c, &["countryId", "id"]).if_empty_then(|| "-".into()),
                        first_non_empty(c, &["countryName", "name"]).if_empty_then(|| "-".into()),
                        first_non_empty(c, &["countryCode", "isoCode"])
                            .if_empty_then(|| "-".into()),
                    ]
                })
                .collect();
            print_table(&["ID", "Country", "Code"], &rows);
        }
        RoamingCommand::Rates { country } => {
            let needle = require_non_empty(&country, "Country ID or name cannot be empty")?;
            let resp = authenticated(runtime.client()?, |client, account, _| {
                let prof = client.profile(&account.msisdn, &account.access_token)?;
                let rate_plan =
                    first_non_empty(&prof["subscriberDetail"], &["ratePlanId", "ratePlanName"]);
                let paid_mode = first_non_empty(&prof["paymentDetail"], &["paidMode"]);
                let is_prepaid = !paid_mode.to_ascii_lowercase().contains("post");
                let country_id = if needle.chars().all(|c| c.is_ascii_digit()) {
                    needle.to_owned()
                } else {
                    let countries = client.roaming_countries(
                        &account.msisdn,
                        &account.access_token,
                        &rate_plan,
                        &paid_mode,
                    )?;
                    let lower = needle.to_ascii_lowercase();
                    countries["countryList"]
                        .as_array()
                        .or_else(|| countries["countries"].as_array())
                        .into_iter()
                        .flatten()
                        .find(|c| {
                            first_non_empty(c, &["countryName", "name"])
                                .to_ascii_lowercase()
                                .contains(&lower)
                        })
                        .map(|c| first_non_empty(c, &["countryId", "id"]))
                        .filter(|s| !s.is_empty())
                        .ok_or(Error::InvalidInput("Roaming country not found"))?
                };
                client.roaming_rates(
                    &account.msisdn,
                    &account.access_token,
                    &country_id,
                    is_prepaid,
                )
            })?;
            if json_out {
                output(true, resp, "");
                return Ok(());
            }
            let pretty = serde_json::to_string_pretty(&resp).unwrap_or_else(|_| resp.to_string());
            println!("{pretty}");
        }
    }
    Ok(())
}

fn shake_offer_list(resp: &Value) -> Vec<Value> {
    resp["availableShakeOffers"]
        .as_array()
        .or_else(|| resp["shakeOffersList"].as_array())
        .or_else(|| resp["shakeOffers"].as_array())
        .or_else(|| resp["payload"]["availableShakeOffers"].as_array())
        .or_else(|| resp["payload"]["shakeOffersList"].as_array())
        .cloned()
        .unwrap_or_default()
}

fn shake_offer_id(item: &Value) -> String {
    let pkg = item.get("queryDataPackage").unwrap_or(item);
    first_non_empty(item, &["shakeOfferId", "id"])
        .if_empty_then(|| first_non_empty(&pkg["techInfo"], &["subscriptionCode"]))
}

fn shake_offer_title(item: &Value) -> String {
    let pkg = item.get("queryDataPackage").unwrap_or(item);
    let disp_name = pkg["displayInfo"]["displayName"]
        .as_str()
        .or_else(|| {
            pkg["displayInfo"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|d| d["displayName"].as_str())
        })
        .unwrap_or("");
    first_non_empty(item, &["offerTitle", "title"]).if_empty_then(|| {
        if !disp_name.is_empty() {
            disp_name.to_owned()
        } else {
            first_non_empty(pkg, &["ncellName", "productName"])
                .if_empty_then(|| "Surprise Offer".into())
        }
    })
}

fn shake_offer_prices(item: &Value) -> (String, String) {
    let pkg = item.get("queryDataPackage").unwrap_or(item);
    let orig = pkg["productOfferingPriceList"]
        .as_array()
        .and_then(|a| a.first())
        .map(|o| scalar_text(&o["price"]))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let p = scalar_text(&pkg["productOfferingPrice"]["price"]);
            (!p.is_empty()).then_some(p)
        })
        .unwrap_or_default();
    let disc = scalar_text(&item["discountedPrice"]);
    let active = if !disc.is_empty() { disc } else { orig.clone() };
    let price_str = match active.parse::<f64>() {
        Ok(v) if v <= 0.0 => "FREE".into(),
        Ok(v) if v.fract() == 0.0 => format!("Rs. {}", v as i64),
        Ok(v) => format!("Rs. {v:.2}"),
        Err(_) if active.is_empty() => "-".into(),
        Err(_) => format!("Rs. {active}"),
    };
    let orig_str = match (orig.parse::<f64>(), active.parse::<f64>()) {
        (Ok(o), Ok(a)) if o > a => {
            if o.fract() == 0.0 {
                format!("Rs. {}", o as i64)
            } else {
                format!("Rs. {o:.2}")
            }
        }
        _ => "-".into(),
    };
    (price_str, orig_str)
}

fn shake_offer_validity(item: &Value) -> String {
    let pkg = item.get("queryDataPackage").unwrap_or(item);
    let v = first_non_empty(&pkg["techInfo"], &["validity", "validityDays"]);
    let u = first_non_empty(&pkg["techInfo"], &["validityUom"]);
    if v.is_empty() {
        "-".into()
    } else if u.is_empty() {
        v
    } else {
        format!("{v} {u}")
    }
}

pub(super) fn handle_shake(
    runtime: &mut Runtime,
    action: Option<ShakeCommand>,
    json_out: bool,
) -> Result<()> {
    match action.unwrap_or(ShakeCommand::List) {
        ShakeCommand::List => {
            let resp = authenticated(runtime.client()?, |client, account, _| {
                client.shake_offers(&account.msisdn, &account.access_token)
            })?;
            if json_out {
                script::emit_json(resp);
                return Ok(());
            }
            let offers = shake_offer_list(&resp);
            if offers.is_empty() {
                println!("No Shake & Win offers available right now.");
                return Ok(());
            }
            let rows: Vec<Vec<String>> = offers
                .iter()
                .map(|item| {
                    let (price, orig) = shake_offer_prices(item);
                    vec![
                        shake_offer_id(item).if_empty_then(|| "-".into()),
                        shake_offer_title(item),
                        price,
                        orig,
                        shake_offer_validity(item),
                    ]
                })
                .collect();
            print_table(&["ID", "Offer", "Price", "Original", "Validity"], &rows);
        }
        ShakeCommand::Claim { id, yes, dry_run } => {
            let needle = require_non_empty(&id, "Shake offer ID cannot be empty")?.to_owned();
            let client = runtime.client()?;
            let offer = authenticated(client.clone(), |client, account, _| {
                let resp = client.shake_offers(&account.msisdn, &account.access_token)?;
                shake_offer_list(&resp)
                    .into_iter()
                    .find(|item| {
                        let oid = shake_offer_id(item);
                        let sub = first_non_empty(
                            &item.get("queryDataPackage").unwrap_or(item)["techInfo"],
                            &["subscriptionCode"],
                        );
                        oid.eq_ignore_ascii_case(&needle) || sub.eq_ignore_ascii_case(&needle)
                    })
                    .ok_or(Error::InvalidInput("Shake offer ID not found"))
            })?;
            let oid = shake_offer_id(&offer);
            let title = shake_offer_title(&offer);
            let (price, _) = shake_offer_prices(&offer);
            if dry_run {
                output(
                    json_out,
                    json!({
                        "dry_run": true,
                        "action": "shake_claim",
                        "shake_offer_id": oid,
                        "title": title,
                        "price": price,
                    }),
                    format!("Would claim Shake & Win offer '{title}' (ID {oid}) for {price}."),
                );
                return Ok(());
            }
            confirm_action(
                &format!("Claim Shake & Win offer '{title}' for {price}? [y/N] "),
                yes,
                "Refusing to claim Shake & Win offer without --yes in non-interactive mode",
                "Claim cancelled",
            )?;
            let response = authenticated(client, |client, account, device_id| {
                let sub = client.subscribe_shake_offer(
                    &account.msisdn,
                    &account.access_token,
                    device_id,
                    &offer,
                )?;
                if !oid.is_empty() {
                    let _ = client.log_shake_offer_subscription(
                        &account.msisdn,
                        &account.access_token,
                        &oid,
                    );
                }
                Ok(sub)
            })?;
            output(json_out, response, format!("Claimed '{title}'."));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/cli_extra.rs"]
mod tests;
