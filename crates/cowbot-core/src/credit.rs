//! Account credits: a prepaid USD balance that pays for model traffic.
//!
//! Money is stored and carried as micro-USD integers (1 USD = 1,000,000 uc), so
//! arithmetic is exact and a ledger sum does not drift.  The types here never
//! touch the database; [`crate::credit`] in `cowbot-store` persists them.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::error::{CowError, CowResult};
use crate::identity::UserId;

/// Micro-USD in one US dollar.
pub const MICRO_USD: i64 = 1_000_000;

/// Convert a dollar amount to micro-USD, rounding to the nearest unit.
pub fn usd_to_micro(usd: f64) -> i64 {
    (usd * MICRO_USD as f64).round() as i64
}

/// Convert micro-USD to dollars for display.
pub fn micro_to_usd(micro: i64) -> f64 {
    micro as f64 / MICRO_USD as f64
}

/// One account's wallet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditAccount {
    pub user_id: UserId,
    /// Prepaid money, never negative.
    pub balance_uc: i64,
    /// Worst-case cost of the turns currently in flight.
    pub reserved_uc: i64,
    pub updated_at: DateTime<Utc>,
}

impl CreditAccount {
    /// What is actually spendable right now.
    pub fn available_uc(&self) -> i64 {
        (self.balance_uc - self.reserved_uc).max(0)
    }

    /// Whether a turn may start: any positive available balance.
    pub fn can_call(&self) -> bool {
        self.available_uc() > 0
    }
}

/// What a ledger row records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditLedgerKind {
    /// Trial credit granted at registration.
    Signup,
    /// A redeem code.
    Redeem,
    /// An operator credit or correction.
    Manual,
    /// A settled turn. Always a negative amount.
    Usage,
    /// A correction that is neither a manual credit nor a charge.
    Adjust,
}

impl CreditLedgerKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Signup => "signup",
            Self::Redeem => "redeem",
            Self::Manual => "manual",
            Self::Usage => "usage",
            Self::Adjust => "adjust",
        }
    }

    pub fn parse(value: &str) -> CowResult<Self> {
        match value {
            "signup" => Ok(Self::Signup),
            "redeem" => Ok(Self::Redeem),
            "manual" => Ok(Self::Manual),
            "usage" => Ok(Self::Usage),
            "adjust" => Ok(Self::Adjust),
            other => Err(CowError::Storage(format!(
                "unknown credit ledger kind '{other}'"
            ))),
        }
    }
}

/// One movement of money.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditLedgerEntry {
    pub id: String,
    pub user_id: UserId,
    /// Positive for credit, negative for a charge.
    pub amount_uc: i64,
    pub kind: CreditLedgerKind,
    /// The run id for a settlement, the redeem code id for a redemption.
    pub reference: Option<String>,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// A one-time prepaid code, sold outside the system.
///
/// The plaintext exists only in the response that minted it; the database keeps
/// a hash and a short prefix, exactly as it does for a session token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedeemCode {
    pub id: String,
    pub code_prefix: String,
    pub amount_uc: i64,
    pub batch: Option<String>,
    /// `active`, `redeemed`, or `disabled`.
    pub status: String,
    pub redeemed_by: Option<UserId>,
    pub redeemed_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl RedeemCode {
    pub fn new(amount_uc: i64, batch: Option<String>, expires_at: Option<DateTime<Utc>>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            code_prefix: String::new(),
            amount_uc,
            batch,
            status: "active".to_string(),
            redeemed_by: None,
            redeemed_at: None,
            expires_at,
            created_at: Utc::now(),
        }
    }

    /// Whether this code may still be redeemed at `now`.
    pub fn redeemable_at(&self, now: DateTime<Utc>) -> RedeemStatus {
        if self.status == "redeemed" {
            return RedeemStatus::AlreadyUsed;
        }
        if self.status == "disabled" {
            return RedeemStatus::Disabled;
        }
        if self.expires_at.is_some_and(|expires| expires <= now) {
            return RedeemStatus::Expired;
        }
        RedeemStatus::Redeemable
    }
}

/// How a redeem attempt may proceed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedeemStatus {
    Redeemable,
    AlreadyUsed,
    Expired,
    Disabled,
}

/// A price for one model, in USD per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelPrice {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    /// Cache reads; `None` bills at the input rate.
    pub cached_per_mtok: Option<f64>,
}

impl ModelPrice {
    /// Cost of one call in micro-USD.
    pub fn cost_uc(
        &self,
        uncached_input_tokens: u64,
        cached_input_tokens: u64,
        output_tokens: u64,
    ) -> i64 {
        let per_mtok = |tokens: u64, price: f64| -> f64 { (tokens as f64) * price / 1_000_000.0 };
        let cached_price = self.cached_per_mtok.unwrap_or(self.input_per_mtok);
        let usd = per_mtok(uncached_input_tokens, self.input_per_mtok)
            + per_mtok(cached_input_tokens, cached_price)
            + per_mtok(output_tokens, self.output_per_mtok);
        usd_to_micro(usd).max(0)
    }

    /// Worst-case cost of a call, before it runs.
    pub fn worst_case_uc(&self, prompt_tokens: u64, max_output_tokens: u64) -> i64 {
        self.cost_uc(prompt_tokens, 0, max_output_tokens)
    }
}

/// Every model a deployment can price, with a fallback for one it cannot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PriceTable {
    models: std::collections::BTreeMap<String, ModelPrice>,
    default: Option<ModelPrice>,
}

impl PriceTable {
    pub fn new(models: std::collections::BTreeMap<String, ModelPrice>) -> Self {
        Self {
            models,
            default: None,
        }
    }

    pub fn with_default(mut self, default: ModelPrice) -> Self {
        self.default = Some(default);
        self
    }

    pub fn get(&self, model: &str) -> Option<&ModelPrice> {
        self.models.get(model).or(self.default.as_ref())
    }

    /// A price for `model`, or the fallback, or zero.
    ///
    /// Zero rather than an error: a deployment that forgot to price a model
    /// should not fail a user's turn, and an operator sees the warning the
    /// settlement logs.
    pub fn price_for(&self, model: &str) -> ModelPrice {
        self.get(model).copied().unwrap_or(ModelPrice {
            input_per_mtok: 0.0,
            output_per_mtok: 0.0,
            cached_per_mtok: None,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty() && self.default.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_round_trips_through_micro_units() {
        assert_eq!(usd_to_micro(1.0), MICRO_USD);
        assert_eq!(usd_to_micro(0.000_001), 1);
        assert!((micro_to_usd(MICRO_USD) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_price_charges_each_bucket_at_its_rate() {
        let price = ModelPrice {
            input_per_mtok: 0.27,
            output_per_mtok: 1.1,
            cached_per_mtok: Some(0.07),
        };
        // 1M input at 0.27 + 1M output at 1.1 + 1M cached at 0.07.
        assert_eq!(price.cost_uc(1_000_000, 1_000_000, 1_000_000), 1_440_000);
    }

    #[test]
    fn an_unpriced_model_falls_back_to_the_default_then_to_zero() {
        let table = PriceTable::new(Default::default());
        assert_eq!(table.price_for("anything").input_per_mtok, 0.0);
        let table = table.with_default(ModelPrice {
            input_per_mtok: 1.0,
            output_per_mtok: 3.0,
            cached_per_mtok: None,
        });
        assert_eq!(table.price_for("anything").output_per_mtok, 3.0);
    }

    #[test]
    fn a_code_reports_why_it_cannot_be_redeemed() {
        let mut code = RedeemCode::new(1_000_000, None, None);
        assert_eq!(code.redeemable_at(Utc::now()), RedeemStatus::Redeemable);
        code.status = "redeemed".into();
        assert_eq!(code.redeemable_at(Utc::now()), RedeemStatus::AlreadyUsed);
        code.status = "active".into();
        code.expires_at = Some(Utc::now() - chrono::Duration::days(1));
        assert_eq!(code.redeemable_at(Utc::now()), RedeemStatus::Expired);
        code.expires_at = None;
        code.status = "disabled".into();
        assert_eq!(code.redeemable_at(Utc::now()), RedeemStatus::Disabled);
    }

    #[test]
    fn availability_never_goes_negative() {
        let account = CreditAccount {
            user_id: UserId::random(),
            balance_uc: 10,
            reserved_uc: 50,
            updated_at: Utc::now(),
        };
        assert_eq!(account.available_uc(), 0);
        assert!(!account.can_call());
    }
}
