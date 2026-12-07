//! Account credits, the ledger behind them, and redemption codes.
//!
//! Money lives in the database as signed micro-USD integers (1 USD = 1,000,000
//! uc) and crosses this repository as `i64` for the same reason: a balance is
//! summed often and a float would drift.  The boundary that renders dollars is
//! the API layer.

use chrono::{DateTime, Utc};
use cowbot_core::credit::{CreditAccount, CreditLedgerEntry, CreditLedgerKind, RedeemCode};
use cowbot_core::error::CowResult;
use cowbot_core::identity::UserId;
use uuid::Uuid;

use crate::error::{db, parse_datetime, parse_optional_datetime};
use crate::store::Store;

#[derive(sqlx::FromRow)]
struct AccountRow {
    user_id: String,
    balance_uc: i64,
    reserved_uc: i64,
    updated_at: String,
}

impl AccountRow {
    fn into_domain(self) -> CowResult<CreditAccount> {
        Ok(CreditAccount {
            user_id: UserId(self.user_id),
            balance_uc: self.balance_uc,
            reserved_uc: self.reserved_uc,
            updated_at: parse_datetime(&self.updated_at)?,
        })
    }
}

#[derive(sqlx::FromRow)]
struct LedgerRow {
    id: String,
    user_id: String,
    amount_uc: i64,
    kind: String,
    reference: Option<String>,
    note: Option<String>,
    created_at: String,
}

impl LedgerRow {
    fn into_domain(self) -> CowResult<CreditLedgerEntry> {
        Ok(CreditLedgerEntry {
            id: self.id,
            user_id: UserId(self.user_id),
            amount_uc: self.amount_uc,
            kind: CreditLedgerKind::parse(&self.kind)?,
            reference: self.reference,
            note: self.note,
            created_at: parse_datetime(&self.created_at)?,
        })
    }
}

#[derive(sqlx::FromRow)]
struct RedeemRow {
    id: String,
    code_prefix: String,
    amount_uc: i64,
    batch: Option<String>,
    status: String,
    redeemed_by: Option<String>,
    redeemed_at: Option<String>,
    expires_at: Option<String>,
    created_at: String,
}

impl RedeemRow {
    fn into_domain(self) -> CowResult<RedeemCode> {
        Ok(RedeemCode {
            id: self.id,
            code_prefix: self.code_prefix,
            amount_uc: self.amount_uc,
            batch: self.batch,
            status: self.status,
            redeemed_by: self.redeemed_by.map(UserId),
            redeemed_at: parse_optional_datetime(self.redeemed_at.as_deref())?,
            expires_at: parse_optional_datetime(self.expires_at.as_deref())?,
            created_at: parse_datetime(&self.created_at)?,
        })
    }
}

impl Store {
    /// The account's wallet, or one at zero for an account that never had
    /// money.  A read is therefore always safe to render.
    pub async fn credit_account(&self, user_id: &UserId) -> CowResult<CreditAccount> {
        let row = sqlx::query_as::<_, AccountRow>(
            "SELECT user_id, balance_uc, reserved_uc, updated_at
             FROM credit_accounts WHERE user_id = ?",
        )
        .bind(&user_id.0)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        match row {
            Some(row) => row.into_domain(),
            None => Ok(CreditAccount {
                user_id: user_id.clone(),
                balance_uc: 0,
                reserved_uc: 0,
                updated_at: Utc::now(),
            }),
        }
    }

    /// Credit money and write the ledger row in one transaction.
    ///
    /// A negative `amount_uc` is allowed by the caller's policy, not here: the
    /// `CHECK` on `balance_uc` is what refuses a balance below zero.
    pub async fn credit_apply(
        &self,
        user_id: &UserId,
        amount_uc: i64,
        kind: CreditLedgerKind,
        reference: Option<&str>,
        note: Option<&str>,
    ) -> CowResult<CreditAccount> {
        let now = Utc::now();
        let mut tx = self.pool().begin().await.map_err(db)?;
        sqlx::query(
            "INSERT INTO credit_accounts (user_id, balance_uc, reserved_uc, updated_at)
             VALUES (?, ?, 0, ?)
             ON CONFLICT(user_id) DO UPDATE SET
                 balance_uc = balance_uc + excluded.balance_uc,
                 updated_at = excluded.updated_at",
        )
        .bind(&user_id.0)
        .bind(amount_uc)
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "INSERT INTO credit_ledger (id, user_id, amount_uc, kind, reference, note, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&user_id.0)
        .bind(amount_uc)
        .bind(kind.as_str())
        .bind(reference)
        .bind(note)
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let row = sqlx::query_as::<_, AccountRow>(
            "SELECT user_id, balance_uc, reserved_uc, updated_at
             FROM credit_accounts WHERE user_id = ?",
        )
        .bind(&user_id.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        row.into_domain()
    }

    /// Hold `amount_uc` back from the balance, or refuse when it is not
    /// available.
    ///
    /// The check and the write are one statement, so two concurrent turns
    /// cannot both pass a check that only one of them can afford.
    pub async fn credit_reserve(&self, user_id: &UserId, amount_uc: i64) -> CowResult<bool> {
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO credit_accounts (user_id, balance_uc, reserved_uc, updated_at)
             VALUES (?, 0, 0, ?)
             ON CONFLICT(user_id) DO NOTHING",
        )
        .bind(&user_id.0)
        .bind(now.to_rfc3339())
        .execute(self.pool())
        .await
        .map_err(db)?;
        let changed = sqlx::query(
            "UPDATE credit_accounts
             SET reserved_uc = reserved_uc + ?, updated_at = ?
             WHERE user_id = ? AND balance_uc - reserved_uc >= ?",
        )
        .bind(amount_uc)
        .bind(now.to_rfc3339())
        .bind(&user_id.0)
        .bind(amount_uc)
        .execute(self.pool())
        .await
        .map_err(db)?
        .rows_affected();
        Ok(changed == 1)
    }

    /// Release a reservation without charging it.
    ///
    /// Clamped at zero so a double release cannot make the reserved total
    /// negative.
    pub async fn credit_release(&self, user_id: &UserId, amount_uc: i64) -> CowResult<()> {
        sqlx::query(
            "UPDATE credit_accounts
             SET reserved_uc = MAX(reserved_uc - ?, 0), updated_at = ?
             WHERE user_id = ?",
        )
        .bind(amount_uc)
        .bind(Utc::now().to_rfc3339())
        .bind(&user_id.0)
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(())
    }

    /// Turn a reservation into a charge of `actual_uc` and write the usage row.
    ///
    /// `reference` is the run id; the unique index on usage rows makes a
    /// repeated settlement a no-op that changes nothing.  Returns the balance
    /// after the settlement.
    pub async fn credit_settle(
        &self,
        user_id: &UserId,
        reserved_uc: i64,
        actual_uc: i64,
        run_id: &str,
    ) -> CowResult<Option<CreditAccount>> {
        let now = Utc::now();
        let mut tx = self.pool().begin().await.map_err(db)?;
        let inserted = sqlx::query(
            "INSERT INTO credit_ledger (id, user_id, amount_uc, kind, reference, note, created_at)
             VALUES (?, ?, ?, 'usage', ?, NULL, ?)
             ON CONFLICT(reference) WHERE kind = 'usage' DO NOTHING",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&user_id.0)
        .bind(-actual_uc)
        .bind(run_id)
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected();
        if inserted == 0 {
            // Already settled: release nothing (the earlier settlement did)
            // and report the current balance unchanged.
            tx.rollback().await.map_err(db)?;
            return Ok(None);
        }
        sqlx::query(
            "UPDATE credit_accounts
             SET balance_uc = MAX(balance_uc - ?, 0),
                 reserved_uc = MAX(reserved_uc - ?, 0),
                 updated_at = ?
             WHERE user_id = ?",
        )
        .bind(actual_uc)
        .bind(reserved_uc)
        .bind(now.to_rfc3339())
        .bind(&user_id.0)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let row = sqlx::query_as::<_, AccountRow>(
            "SELECT user_id, balance_uc, reserved_uc, updated_at
             FROM credit_accounts WHERE user_id = ?",
        )
        .bind(&user_id.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(Some(row.into_domain()?))
    }

    /// One page of the account's ledger, newest first, with the total count.
    pub async fn credit_ledger(
        &self,
        user_id: &UserId,
        limit: u32,
        offset: u32,
    ) -> CowResult<(u64, Vec<CreditLedgerEntry>)> {
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM credit_ledger WHERE user_id = ?")
            .bind(&user_id.0)
            .fetch_one(self.pool())
            .await
            .map_err(db)?;
        let rows = sqlx::query_as::<_, LedgerRow>(
            "SELECT id, user_id, amount_uc, kind, reference, note, created_at
             FROM credit_ledger WHERE user_id = ?
             ORDER BY created_at DESC, id DESC
             LIMIT ? OFFSET ?",
        )
        .bind(&user_id.0)
        .bind(i64::from(limit))
        .bind(i64::from(offset))
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        let entries = rows
            .into_iter()
            .map(LedgerRow::into_domain)
            .collect::<CowResult<Vec<_>>>()?;
        Ok((total as u64, entries))
    }

    // ---- redeem codes ---------------------------------------------------

    /// Store a freshly minted code. The plaintext is not passed in: the
    /// caller keeps it and stores only the hash.
    pub async fn create_redeem_code(&self, code: &RedeemCode, code_hash: &str) -> CowResult<()> {
        sqlx::query(
            "INSERT INTO redeem_codes
                (id, code_hash, code_prefix, amount_uc, batch, status,
                 redeemed_by, redeemed_at, expires_at, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&code.id)
        .bind(code_hash)
        .bind(&code.code_prefix)
        .bind(code.amount_uc)
        .bind(&code.batch)
        .bind(&code.status)
        .bind(code.redeemed_by.as_ref().map(|user| &user.0))
        .bind(code.redeemed_at.map(|at| at.to_rfc3339()))
        .bind(code.expires_at.map(|at| at.to_rfc3339()))
        .bind(code.created_at.to_rfc3339())
        .execute(self.pool())
        .await
        .map_err(db)?;
        Ok(())
    }

    /// The code behind a hash. Only the redeem route calls this, which is why
    /// it is the one method that can find a code by its secret.
    pub async fn find_redeem_code(&self, code_hash: &str) -> CowResult<Option<RedeemCode>> {
        let row = sqlx::query_as::<_, RedeemRow>(
            "SELECT id, code_prefix, amount_uc, batch, status, redeemed_by,
                    redeemed_at, expires_at, created_at
             FROM redeem_codes WHERE code_hash = ?",
        )
        .bind(code_hash)
        .fetch_optional(self.pool())
        .await
        .map_err(db)?;
        row.map(RedeemRow::into_domain).transpose()
    }

    /// A page of codes, newest first, without plaintext.
    pub async fn list_redeem_codes(
        &self,
        batch: Option<&str>,
        status: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> CowResult<(u64, Vec<RedeemCode>)> {
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM redeem_codes
             WHERE (?1 IS NULL OR batch = ?1) AND (?2 IS NULL OR status = ?2)",
        )
        .bind(batch)
        .bind(status)
        .fetch_one(self.pool())
        .await
        .map_err(db)?;
        let rows = sqlx::query_as::<_, RedeemRow>(
            "SELECT id, code_prefix, amount_uc, batch, status, redeemed_by,
                    redeemed_at, expires_at, created_at
             FROM redeem_codes
             WHERE (?1 IS NULL OR batch = ?1) AND (?2 IS NULL OR status = ?2)
             ORDER BY created_at DESC, id DESC
             LIMIT ?3 OFFSET ?4",
        )
        .bind(batch)
        .bind(status)
        .bind(i64::from(limit))
        .bind(i64::from(offset))
        .fetch_all(self.pool())
        .await
        .map_err(db)?;
        let codes = rows
            .into_iter()
            .map(RedeemRow::into_domain)
            .collect::<CowResult<Vec<_>>>()?;
        Ok((total as u64, codes))
    }

    pub async fn set_redeem_code_status(&self, id: &str, status: &str) -> CowResult<()> {
        sqlx::query("UPDATE redeem_codes SET status = ? WHERE id = ?")
            .bind(status)
            .bind(id)
            .execute(self.pool())
            .await
            .map_err(db)?;
        Ok(())
    }

    /// Mark a code redeemed, exactly once.
    ///
    /// The `status = 'active'` predicate is the concurrency guard: a second
    /// caller updates no row and learns it lost the race.
    pub async fn redeem_code_once(
        &self,
        id: &str,
        user_id: &UserId,
        at: DateTime<Utc>,
    ) -> CowResult<bool> {
        let changed = sqlx::query(
            "UPDATE redeem_codes SET status = 'redeemed', redeemed_by = ?, redeemed_at = ?
             WHERE id = ? AND status = 'active'",
        )
        .bind(&user_id.0)
        .bind(at.to_rfc3339())
        .bind(id)
        .execute(self.pool())
        .await
        .map_err(db)?
        .rows_affected();
        Ok(changed == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cowbot_core::identity::User;

    async fn store_with_user() -> (Store, UserId) {
        let store = Store::connect_in_memory().await.unwrap();
        store.migrate().await.unwrap();
        let user = User::new("Dana", "dana@example.com", "hash");
        store.create_user(&user).await.unwrap();
        let id = user.id.clone();
        (store, id)
    }

    #[tokio::test]
    async fn a_missing_wallet_reads_as_zero() {
        let (store, user) = store_with_user().await;
        let account = store.credit_account(&user).await.unwrap();
        assert_eq!(account.balance_uc, 0);
        assert_eq!(account.reserved_uc, 0);
    }

    #[tokio::test]
    async fn applying_credit_writes_the_ledger() {
        let (store, user) = store_with_user().await;
        let account = store
            .credit_apply(
                &user,
                5_000_000,
                CreditLedgerKind::Manual,
                None,
                Some("bank"),
            )
            .await
            .unwrap();
        assert_eq!(account.balance_uc, 5_000_000);
        let (total, entries) = store.credit_ledger(&user, 10, 0).await.unwrap();
        assert_eq!(total, 1);
        assert_eq!(entries[0].amount_uc, 5_000_000);
        assert_eq!(entries[0].kind, CreditLedgerKind::Manual);
    }

    #[tokio::test]
    async fn a_reservation_holds_money_and_a_release_returns_it() {
        let (store, user) = store_with_user().await;
        store
            .credit_apply(&user, 1_000_000, CreditLedgerKind::Manual, None, None)
            .await
            .unwrap();
        assert!(store.credit_reserve(&user, 400_000).await.unwrap());
        let account = store.credit_account(&user).await.unwrap();
        assert_eq!(account.reserved_uc, 400_000);
        // A second reservation that does not fit is refused.
        assert!(!store.credit_reserve(&user, 700_000).await.unwrap());
        store.credit_release(&user, 400_000).await.unwrap();
        let account = store.credit_account(&user).await.unwrap();
        assert_eq!(account.reserved_uc, 0);
    }

    #[tokio::test]
    async fn settlement_charges_once_for_a_run() {
        let (store, user) = store_with_user().await;
        store
            .credit_apply(&user, 1_000_000, CreditLedgerKind::Manual, None, None)
            .await
            .unwrap();
        store.credit_reserve(&user, 300_000).await.unwrap();
        let settled = store
            .credit_settle(&user, 300_000, 120_000, "run-1")
            .await
            .unwrap();
        assert!(settled.is_some());
        assert_eq!(settled.unwrap().balance_uc, 880_000);
        // The same run never charges twice.
        assert!(store
            .credit_settle(&user, 300_000, 120_000, "run-1")
            .await
            .unwrap()
            .is_none());
        let account = store.credit_account(&user).await.unwrap();
        assert_eq!(account.balance_uc, 880_000);
        assert_eq!(account.reserved_uc, 0);
    }

    #[tokio::test]
    async fn a_code_redeems_exactly_once() {
        let (store, user) = store_with_user().await;
        let code = RedeemCode::new(250_000, Some("t1".into()), None);
        store.create_redeem_code(&code, "hash-1").await.unwrap();
        let found = store.find_redeem_code("hash-1").await.unwrap().unwrap();
        assert_eq!(found.id, code.id);
        assert!(store
            .redeem_code_once(&code.id, &user, Utc::now())
            .await
            .unwrap());
        assert!(!store
            .redeem_code_once(&code.id, &user, Utc::now())
            .await
            .unwrap());
    }
}
