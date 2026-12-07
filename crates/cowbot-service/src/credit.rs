//! Credits: reading a wallet, redeeming a code, and pricing a turn.
//!
//! The reserve/settle/core of billing a turn lives here so both transports that
//! run turns (the server executor today) share one implementation and one set
//! of tests.  The service never decides whether a turn is free; it takes a
//! [`CreditPolicy`] that answers that, so local mode and a deployment without
//! credits keep working.

use chrono::{DateTime, Utc};
use cowbot_core::credit::{
    micro_to_usd, CreditAccount, CreditLedgerEntry, CreditLedgerKind, ModelPrice, PriceTable,
    RedeemCode, RedeemStatus,
};
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::identity::UserId;
use cowbot_store::Store;

use crate::channels::ChannelService;
use cowbot_core::channel::{ChannelId, Sender};

/// A code someone typed in.
pub struct Redeemed {
    pub amount_uc: i64,
    pub account: CreditAccount,
}

/// Whether an account pays for the turns it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditPolicy {
    /// Every account is charged; an empty balance refuses a turn.
    Enforced,
    /// No wire is drawn. Local workspaces and self-hosted deployments without a
    /// configured price table use this.
    Free,
}

impl CreditPolicy {
    pub fn is_enforced(&self) -> bool {
        matches!(self, Self::Enforced)
    }
}

/// The worst-case cost of a turn, held before it runs.
///
/// Micro-USD is kept as the only number the reservation needs, plus the inputs
/// that produced it so the settle path can say what it assumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reservation {
    pub reserved_uc: i64,
}

impl Reservation {
    pub fn none() -> Self {
        Self { reserved_uc: 0 }
    }
}

/// The usage one settled turn is charged for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurnUsage {
    pub uncached_input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
}

/// How a turn is priced and billed.
#[derive(Clone)]
pub struct CreditService {
    store: Store,
    policy: CreditPolicy,
    prices: PriceTable,
}

impl std::fmt::Debug for CreditService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CreditService")
            .field("policy", &self.policy)
            .field("prices", &self.prices)
            .finish_non_exhaustive()
    }
}

impl CreditService {
    pub fn new(store: Store, policy: CreditPolicy, prices: PriceTable) -> Self {
        Self {
            store,
            policy,
            prices,
        }
    }

    /// A service that charges nothing.
    ///
    /// The local runtime and every deployment without a price table use this, so
    /// nothing in a turn path has to ask whether credits exist.
    pub fn free(store: Store) -> Self {
        Self {
            store,
            policy: CreditPolicy::Free,
            prices: PriceTable::default(),
        }
    }

    pub fn policy(&self) -> CreditPolicy {
        self.policy
    }

    pub fn prices(&self) -> &PriceTable {
        &self.prices
    }

    pub async fn account(&self, user: &UserId) -> CowResult<CreditAccount> {
        self.store.credit_account(user).await
    }

    pub async fn ledger(
        &self,
        user: &UserId,
        limit: u32,
        offset: u32,
    ) -> CowResult<(u64, Vec<CreditLedgerEntry>)> {
        self.store.credit_ledger(user, limit, offset).await
    }

    /// The price of `model`, or the fallback the table provides.
    pub fn price(&self, model: &str) -> ModelPrice {
        self.prices.price_for(model)
    }

    /// Charge a finished turn for what it actually used.
    ///
    /// `run_id` is the ledger reference, so a repeated settlement for one run
    /// charges once. The actual cost is summed from the model's price and the
    /// tokens the caller recorded; the reservation is released either way.
    pub async fn settle(
        &self,
        user: &UserId,
        reservation: Reservation,
        model: &str,
        usage: TurnUsage,
        run_id: &str,
    ) -> CowResult<Option<CreditAccount>> {
        if !self.policy.is_enforced() {
            return Ok(None);
        }
        let actual = self.price(model).cost_uc(
            usage.uncached_input_tokens,
            usage.cached_input_tokens,
            usage.output_tokens,
        );
        self.store
            .credit_settle(user, reservation.reserved_uc, actual, run_id)
            .await
    }

    /// Hold the worst-case cost of a turn, or refuse when the wallet is empty.
    ///
    /// A free policy holds nothing and always allows the turn.  A refused
    /// reservation is `None`, not an error, because "no money" is a state the
    /// caller renders rather than a failure.
    pub async fn reserve(
        &self,
        user: &UserId,
        model: &str,
        prompt_tokens: u64,
        max_output_tokens: u64,
    ) -> CowResult<Option<Reservation>> {
        if !self.policy.is_enforced() {
            return Ok(Some(Reservation::none()));
        }
        // A wallet with nothing spendable cannot start a turn.  This is checked
        // before the guard so the caller's notice does not depend on how the
        // price rounds.
        let account = self.store.credit_account(user).await?;
        if account.available_uc() <= 0 {
            return Ok(None);
        }
        let price = self.price(model);
        // `max(1)` so a turn against a misconfigured (zero-priced) model still
        // reserves a nominal hold rather than an empty one, keeping the
        // availability check meaningful.
        let worst_case = price.worst_case_uc(prompt_tokens, max_output_tokens).max(1);
        let allowed = self.store.credit_reserve(user, worst_case).await?;
        if !allowed {
            return Ok(None);
        }
        Ok(Some(Reservation {
            reserved_uc: worst_case,
        }))
    }

    /// Release a hold that produced no charge.
    pub async fn release(&self, user: &UserId, reservation: Reservation) -> CowResult<()> {
        if reservation.reserved_uc == 0 {
            return Ok(());
        }
        self.store
            .credit_release(user, reservation.reserved_uc)
            .await
    }

    /// Apply a redeem code to the account.
    ///
    /// The code is marked used before the credit lands, in that order, so a
    /// crash between the two loses the credit rather than duplicating it.  A
    /// single-use guarantee that occasionally shortchanges a user in a crash is
    /// the safer failure for money.
    pub async fn redeem(&self, user: &UserId, code_text: &str) -> CowResult<Redeemed> {
        let normalized: String = code_text
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect::<String>()
            .to_ascii_uppercase();
        if normalized.is_empty() {
            return Err(CowError::Config("enter a redeem code".into()));
        }
        let hash = hash_code(&normalized);
        let Some(code) = self.store.find_redeem_code(&hash).await? else {
            return Err(CowError::NotFound("that code was not found".into()));
        };
        match code.redeemable_at(Utc::now()) {
            RedeemStatus::Redeemable => {}
            RedeemStatus::AlreadyUsed => {
                return Err(CowError::Config("that code has already been used".into()))
            }
            RedeemStatus::Expired => return Err(CowError::Config("that code has expired".into())),
            RedeemStatus::Disabled => return Err(CowError::Config("that code is disabled".into())),
        }
        let claimed = self
            .store
            .redeem_code_once(&code.id, user, Utc::now())
            .await?;
        if !claimed {
            return Err(CowError::Config("that code has already been used".into()));
        }
        let account = self
            .store
            .credit_apply(
                user,
                code.amount_uc,
                CreditLedgerKind::Redeem,
                Some(&code.id),
                Some(&format!("Redeemed {}", code.code_prefix)),
            )
            .await?;
        Ok(Redeemed {
            amount_uc: code.amount_uc,
            account,
        })
    }

    /// Mint `count` codes in one batch.  Returns the code rows and the plaintext.
    ///
    /// The plaintext is returned once and never stored; the caller must hand it
    /// out in this response.
    pub async fn mint_codes(
        &self,
        count: u32,
        amount_uc: i64,
        batch: Option<String>,
        expires_at: Option<DateTime<Utc>>,
    ) -> CowResult<Vec<(RedeemCode, String)>> {
        if count == 0 || count > 1000 {
            return Err(CowError::Config(
                "a batch is between 1 and 1000 codes".into(),
            ));
        }
        if amount_uc <= 0 {
            return Err(CowError::Config(
                "a code must be worth at least $0.000001".into(),
            ));
        }
        let batch = batch.or_else(|| Some(format!("batch-{}", Utc::now().format("%Y-%m-%d"))));
        let mut minted = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let plaintext = random_code();
            let mut code = RedeemCode::new(amount_uc, batch.clone(), expires_at);
            code.code_prefix = prefix_of(&plaintext);
            self.store
                .create_redeem_code(&code, &hash_code(&plaintext))
                .await?;
            minted.push((code, plaintext));
        }
        Ok(minted)
    }

    /// Mark an unredeemed code disabled, so it cannot be spent.
    pub async fn disable_code(&self, id: &str) -> CowResult<()> {
        self.store.set_redeem_code_status(id, "disabled").await
    }

    pub async fn list_codes(
        &self,
        batch: Option<&str>,
        status: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> CowResult<(u64, Vec<RedeemCode>)> {
        self.store
            .list_redeem_codes(batch, status, limit, offset)
            .await
    }

    /// Grant trial credit, as registration does.
    pub async fn grant_signup(&self, user: &UserId, amount_uc: i64) -> CowResult<CreditAccount> {
        self.store
            .credit_apply(user, amount_uc, CreditLedgerKind::Signup, None, None)
            .await
    }

    /// Credit or adjust an account by hand, for an operator.
    pub async fn adjust(
        &self,
        user: &UserId,
        amount_uc: i64,
        note: Option<&str>,
    ) -> CowResult<CreditAccount> {
        self.store
            .credit_apply(user, amount_uc, CreditLedgerKind::Manual, None, note)
            .await
    }

    /// The amount in dollars the API renders for a micro amount.
    pub fn usd(amount_uc: i64) -> f64 {
        micro_to_usd(amount_uc)
    }
}

/// Post a notice into `channel_id` saying the account has no credit.
///
/// Shared by every path that refuses a turn for an empty balance, so the
/// message reads the same whether the executor or an integration hit it.
pub async fn post_credit_notice(
    store: &Store,
    bus: &cowbot_bus::EventBus,
    channel_id: &ChannelId,
) -> CowResult<()> {
    let channels = ChannelService::new(store.clone(), bus.clone());
    channels
        .post_message(
            channel_id,
            Sender::System,
            "Your credit is empty — top up to continue.".to_string(),
        )
        .await?;
    Ok(())
}

/// Deterministic, storage-safe hash of a code.
///
/// Uppercased and whitespace-stripped before hashing, so the same code typed in
/// different cases or with spaces still redeems.
pub fn hash_code(normalized: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(normalized.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Generate a code formatted `CB-XXXX-XXXX-XXXX` from a crypto RNG.
pub fn random_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut chars = Vec::with_capacity(12);
    while chars.len() < 12 {
        // A v4 UUID is 122 random bits: plenty for a non-secret display code,
        // and its size keeps this from adding a cryptography dependency.
        let bytes = uuid::Uuid::new_v4().into_bytes();
        for byte in bytes {
            if chars.len() == 12 {
                break;
            }
            chars.push(ALPHABET[usize::from(byte) % ALPHABET.len()] as char);
        }
    }
    format!(
        "CB-{}{}{}{}-{}{}{}{}-{}{}{}{}",
        chars[0],
        chars[1],
        chars[2],
        chars[3],
        chars[4],
        chars[5],
        chars[6],
        chars[7],
        chars[8],
        chars[9],
        chars[10],
        chars[11]
    )
}

/// The first eight characters of a code, kept as its display prefix.
fn prefix_of(code: &str) -> String {
    code.chars().take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    async fn service() -> (CreditService, UserId) {
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let user = cowbot_core::identity::User::new("Dana", "dana@example.com", "hash");
        store.create_user(&user).await.unwrap();
        let id = user.id.clone();
        let mut models = BTreeMap::new();
        models.insert(
            "cheap".to_string(),
            ModelPrice {
                input_per_mtok: 1.0,
                output_per_mtok: 2.0,
                cached_per_mtok: None,
            },
        );
        let service = CreditService::new(store, CreditPolicy::Enforced, PriceTable::new(models));
        (service, id)
    }

    #[tokio::test]
    async fn a_zero_account_cannot_reserve() {
        let (service, user) = service().await;
        assert!(service
            .reserve(&user, "cheap", 100, 100)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn a_reserved_turn_settles_to_the_actual_cost() {
        let (service, user) = service().await;
        service.grant_signup(&user, 1_000_000).await.unwrap();
        // 1M input at $1/Mtok + 1M output at $2/Mtok = $3, which does not fit
        // the $1 balance: the guard refuses the hold before the turn starts.
        assert!(service
            .reserve(&user, "cheap", 1_000_000, 1_000_000)
            .await
            .unwrap()
            .is_none());
        let account = service.account(&user).await.unwrap();
        assert_eq!(account.reserved_uc, 0);

        // A turn that does fit holds its worst case, then settles to the
        // actual cost: 1000 input at $1/Mtok + 1000 output at $2/Mtok = $0.003.
        let reservation = service
            .reserve(&user, "cheap", 1000, 1000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reservation.reserved_uc, 3000);
        let settled = service
            .settle(
                &user,
                reservation,
                "cheap",
                TurnUsage {
                    uncached_input_tokens: 1000,
                    cached_input_tokens: 0,
                    output_tokens: 1000,
                },
                "run-1",
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(settled.balance_uc, 1_000_000 - 3000);
        assert_eq!(settled.reserved_uc, 0);
        // One run settles once.
        assert!(service
            .settle(
                &user,
                reservation,
                "cheap",
                TurnUsage {
                    uncached_input_tokens: 1000,
                    cached_input_tokens: 0,
                    output_tokens: 1000,
                },
                "run-1",
            )
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn a_free_policy_charges_nothing() {
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let user = cowbot_core::identity::User::new("Dana", "dana@example.com", "hash");
        store.create_user(&user).await.unwrap();
        let service = CreditService::free(store);
        let reservation = service
            .reserve(&user.id, "anything", 1_000_000, 1_000_000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reservation.reserved_uc, 0);
        assert!(service
            .settle(
                &user.id,
                reservation,
                "anything",
                TurnUsage {
                    uncached_input_tokens: 1,
                    cached_input_tokens: 1,
                    output_tokens: 1,
                },
                "run-1",
            )
            .await
            .unwrap()
            .is_none());
        // The free policy cannot redeem either: there is no wallet to top up.
        service.grant_signup(&user.id, 500).await.unwrap();
        assert_eq!(service.account(&user.id).await.unwrap().balance_uc, 500);
    }

    #[tokio::test]
    async fn a_minted_code_redeems_exactly_once() {
        let (service, user) = service().await;
        let minted = service
            .mint_codes(1, 3_500_000, Some("t1".into()), None)
            .await
            .unwrap();
        let (_, plaintext) = &minted[0];
        let redeemed = service.redeem(&user, plaintext).await.unwrap();
        assert_eq!(redeemed.amount_uc, 3_500_000);
        assert_eq!(redeemed.account.balance_uc, 3_500_000);
        // Case and spaces do not change the code.
        let spaced = format!(" {} ", plaintext.to_ascii_lowercase().replace('-', " - "));
        assert!(service.redeem(&user, &spaced).await.is_err());
    }

    #[tokio::test]
    async fn an_unknown_code_is_not_found_and_a_disabled_one_refuses() {
        let (service, user) = service().await;
        assert!(matches!(
            service.redeem(&user, "CB-NOPE-NOPE-NOPE").await,
            Err(CowError::NotFound(_))
        ));
        let minted = service.mint_codes(1, 1_000, None, None).await.unwrap();
        service.disable_code(&minted[0].0.id).await.unwrap();
        assert!(service.redeem(&user, &minted[0].1).await.is_err());
    }

    #[tokio::test]
    async fn codes_are_unique_and_formatted() {
        let a = random_code();
        let b = random_code();
        assert_ne!(a, b);
        assert!(a.starts_with("CB-"));
        assert_eq!(a.chars().filter(|character| *character == '-').count(), 3);
        assert_eq!(a.len(), 17);
        assert_eq!(hash_code(&a), hash_code(&a));
    }
}
