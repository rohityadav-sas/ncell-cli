mod account;
mod auth;
mod client;
mod commerce;
mod history;
mod loyalty;
pub mod models;
mod otp_crypto;
pub mod sim;
pub use client::Client;
pub use commerce::{OnlineGiftRequest, config_str};
pub use history::{CdrQuery, nepal_today_plus_days_check, subscriber_identity};
pub use loyalty::LoyaltySession;
pub use otp_crypto::encrypt_otp;
pub use sim::{DigitalVasDeactivateRequest, PAYG_BLOCK_CODE, SimBlockRequest, UnsubscribeRequest};

mod check_in;
pub use check_in::{GameSession, already_checked_in, already_claimed};

mod game_crypto;
mod game_math;
mod game_ranks;
mod game_runner;

/// Default data catalog used by both CLI arguments and API requests.
pub const DEFAULT_PLAN_CATEGORY: u64 = 66;

/// App version string sent to Ncell (mimics the Android app).
pub const APP_VERSION: &str = "8.4.0.0";

/// Third-party client ID used for the encrypted-MSISDN handshake.
pub const GAME_CLIENT_ID: &str = "47c0b8f2-1766-c12a-5c88-519e40af83b4";

/// Third-party client ID used for Ncell Rewardz (Loyalty) authentication.
pub const LOYALTY_CLIENT_ID: &str = "3f557520-f864-04a5-819e-13bc236cd68d";

/// Loyalty portal REST API origin.
pub const LOYALTY_BASE_URL: &str = "https://loyalty.ncell.com.np";

/// Tokens charged per game entry (spin, scratch and math all charge this).
pub const GAME_TOKEN_COST: u64 = 25;

/// How long category and game-session caches are trusted.
pub const CATEGORY_TTL_SECS: u64 = 600;

const GAME_BASE_URL: &str = "https://sajeeb.com.np/ncellapp/checkin";

fn game_endpoint(path: &str) -> String {
    format!("{GAME_BASE_URL}/{path}")
}
