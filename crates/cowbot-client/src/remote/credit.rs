//! Credit wallet calls for the remote client (ADR-0077).
//!
//! A child module of `remote.rs` split out for the source ratchet (ADR-0095).

use super::*;

impl RemoteClient {
    pub(super) async fn credit_statement(
        &self,
        limit: u32,
        offset: u32,
    ) -> CowResult<CreditStatement> {
        let body: CreditPageBody = self
            .request(
                Method::GET,
                format!("/api/v1/credit?limit={limit}&offset={offset}"),
                None,
            )
            .await?;
        Ok(CreditStatement {
            credit: body.credit,
            total: body.ledger.total,
            entries: body
                .ledger
                .data
                .into_iter()
                .map(|entry| LedgerEntryView {
                    id: entry.id,
                    amount_usd: entry.amount_usd,
                    kind: entry.kind,
                    note: entry.note,
                    created_at: entry.created_at,
                })
                .collect(),
        })
    }

    pub(super) async fn redeem_credit_code(&self, code: &str) -> CowResult<CreditView> {
        let body: RedeemBody = self
            .request(
                Method::POST,
                "/api/v1/credit/redeem".to_string(),
                Some(json!({ "code": code })),
            )
            .await?;
        Ok(CreditView {
            balance_usd: body.balance_usd,
            reserved_usd: 0.0,
            // The server answers the balance after the credit; the hold is
            // whatever it already reported, so a fresh read is the honest
            // source. The redeem response is enough to tell the screen the
            // balance moved, and the caller re-reads for the full picture.
            available_usd: body.balance_usd,
            can_call: body.balance_usd > 0.0,
        })
    }
}
