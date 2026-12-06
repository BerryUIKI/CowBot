//! Turn recorded token counts into an estimated cost.
//!
//! Cost is derived, never stored: a usage row keeps tokens only, and this
//! module prices them against the device's provider configuration at the
//! moment a report is shown. Correcting a price therefore corrects the whole
//! history, and a row whose provider reported no usage is not silently priced
//! as if it cost nothing (ADR-0076).
//!
//! Every price is optional and a price the user did not enter produces no
//! cost. CowBot never invents a number: a wrong price is worse than none, and
//! a bundled catalogue would go stale without anyone noticing.

use std::collections::BTreeMap;

use cowbot_core::usage::{UsageReport, UsageTotals};
use serde::Serialize;

use crate::config::ModelMetadata;

/// A price per one million tokens, in the currency the user chose.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Price {
    input: Option<f64>,
    output: Option<f64>,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
}

impl Price {
    /// Whether any field is set, which decides if a model can be priced.
    fn is_priced(&self) -> bool {
        self.input.is_some() || self.output.is_some() || self.cache_read.is_some()
    }

    /// Cost of the tokens, or `None` when any token kind present has no price.
    ///
    /// A partially priced model returns `None` rather than a number that
    /// undercounts: a user who set only an input price would otherwise see a
    /// lower cost than they paid, with nothing on screen saying why.
    fn cost(&self, totals: &UsageTotals) -> Option<f64> {
        if !self.is_priced() {
            return None;
        }
        let mut total = 0.0;
        let mut add = |tokens: u64, rate: Option<f64>| -> Option<()> {
            if tokens == 0 {
                return Some(());
            }
            total += (tokens as f64 / 1_000_000.0) * rate?;
            Some(())
        };
        add(totals.uncached_input_tokens, self.input)?;
        add(totals.output_tokens, self.output)?;
        // A cached read with no cache price is billed at the input rate, which
        // is the common default; a cache *write* is only priced when given,
        // because assuming it costs nothing would understate the bill.
        add(totals.cached_input_tokens, self.cache_read.or(self.input))?;
        add(totals.cache_write_input_tokens, self.cache_write)?;
        Some(total)
    }
}

/// Parse a user-entered price. Blank means "not set"; anything that is not a
/// finite, non-negative number is rejected rather than treated as zero.
fn parse_price(value: Option<&String>) -> Option<f64> {
    let text = value?.trim();
    if text.is_empty() {
        return None;
    }
    text.parse::<f64>()
        .ok()
        .filter(|price| price.is_finite() && *price >= 0.0)
}

fn price_of(metadata: Option<&ModelMetadata>) -> Price {
    let Some(metadata) = metadata else {
        return Price::default();
    };
    Price {
        input: parse_price(metadata.input_per_million.as_ref()),
        output: parse_price(metadata.output_per_million.as_ref()),
        cache_read: parse_price(metadata.cache_read_per_million.as_ref()),
        cache_write: parse_price(metadata.cache_write_per_million.as_ref()),
    }
}

/// One priced row of a report, as the view consumes it.
#[derive(Debug, Clone, Serialize)]
pub struct UsageCostRow {
    /// The group this row prices, copied from the report row.
    pub id: Option<String>,
    pub label: Option<String>,
    pub totals: UsageTotals,
    /// `None` when the model has no usable price.
    pub cost: Option<f64>,
}

/// The cost view of one report.
#[derive(Debug, Clone, Serialize)]
pub struct UsageCosts {
    /// Rows in the same order as the report's, priced.
    pub rows: Vec<UsageCostRow>,
    /// Summed cost of every row that could be priced.
    pub total: f64,
    /// Whether any group could be priced at all. A view hides the cost column
    /// when this is false, so a user who entered no prices sees tokens only.
    pub priced: bool,
    /// Currency the numbers are in, taken from the first price that names one.
    pub currency: Option<String>,
    /// Models that had tokens in the window but no usable price, so a total
    /// that looks low can be explained instead of trusted.
    pub unpriced_models: Vec<String>,
}

/// Price every model group of a report.
///
/// Pricing needs model ids, so it is meaningful only for a report grouped by
/// model; any other grouping returns `priced: false` with the rows copied
/// through, because a token bucket that spans models cannot be attributed to
/// one price without inventing a blend.
pub fn price_report(
    report: &UsageReport,
    metadata: &BTreeMap<String, ModelMetadata>,
) -> UsageCosts {
    let mut rows = Vec::with_capacity(report.groups.len());
    let mut total = 0.0;
    let mut priced = false;
    let mut currency = None;
    let mut unpriced_models = Vec::new();

    if report.group_by != cowbot_core::usage::UsageGroupBy::Model {
        return UsageCosts {
            rows: report
                .groups
                .iter()
                .map(|group| UsageCostRow {
                    id: group.id.clone(),
                    label: group.label.clone(),
                    totals: group.totals.clone(),
                    cost: None,
                })
                .collect(),
            total,
            priced,
            currency,
            unpriced_models,
        };
    }

    for group in &report.groups {
        let model = group.id.as_deref().unwrap_or_default();
        let metadata = metadata.get(model);
        let price = price_of(metadata);
        let cost = price.cost(&group.totals);
        if cost.is_some() {
            priced = true;
            total += cost.unwrap_or_default();
            currency = currency.or_else(|| {
                metadata
                    .and_then(|entry| entry.pricing_currency.clone())
                    .filter(|value| !value.trim().is_empty())
            });
        } else if !model.is_empty() && group.totals.calls > 0 {
            unpriced_models.push(model.to_string());
        }
        rows.push(UsageCostRow {
            id: group.id.clone(),
            label: group.label.clone(),
            totals: group.totals.clone(),
            cost,
        });
    }

    UsageCosts {
        rows,
        total,
        priced,
        currency,
        unpriced_models,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn totals(input: u64, cached: u64, output: u64) -> UsageTotals {
        UsageTotals {
            calls: 1,
            uncached_input_tokens: input,
            cached_input_tokens: cached,
            cache_write_input_tokens: 0,
            output_tokens: output,
            reasoning_tokens: 0,
        }
    }

    fn metadata(input: &str, output: &str) -> ModelMetadata {
        ModelMetadata {
            input_per_million: Some(input.to_string()),
            output_per_million: Some(output.to_string()),
            pricing_currency: Some("USD".to_string()),
            ..ModelMetadata::default()
        }
    }

    #[test]
    fn a_fully_priced_model_adds_input_and_output() {
        let price = price_of(Some(&metadata("3", "15")));
        // 1M input at 3 + 1M output at 15.
        let cost = price.cost(&totals(1_000_000, 0, 1_000_000)).unwrap();
        assert!((cost - 18.0).abs() < 1e-9, "got {cost}");
    }

    #[test]
    fn a_partially_priced_model_reports_no_cost() {
        // Only input priced: output tokens are present and would be unpriced.
        let price = price_of(Some(&ModelMetadata {
            input_per_million: Some("3".to_string()),
            ..ModelMetadata::default()
        }));
        assert_eq!(price.cost(&totals(1_000_000, 0, 1_000_000)), None);
        // With no output tokens, the input price alone is enough.
        assert!(price.cost(&totals(1_000_000, 0, 0)).is_some());
    }

    #[test]
    fn a_cached_read_falls_back_to_the_input_price() {
        let price = price_of(Some(&metadata("4", "8")));
        let cost = price.cost(&totals(0, 1_000_000, 0)).unwrap();
        assert!((cost - 4.0).abs() < 1e-9, "got {cost}");
    }

    #[test]
    fn blank_and_invalid_prices_are_not_a_zero_price() {
        assert_eq!(parse_price(Some(&"".to_string())), None);
        assert_eq!(parse_price(Some(&"   ".to_string())), None);
        assert_eq!(parse_price(Some(&"free".to_string())), None);
        assert_eq!(parse_price(Some(&"-1".to_string())), None);
        assert_eq!(parse_price(Some(&"0".to_string())), Some(0.0));
        assert_eq!(parse_price(None), None);
    }

    #[test]
    fn a_model_without_metadata_is_unpriced_and_listed() {
        let report = UsageReport {
            range: cowbot_core::usage::UsageRange::Today,
            totals: totals(100, 0, 50),
            days: Vec::new(),
            group_by: cowbot_core::usage::UsageGroupBy::Model,
            groups: vec![cowbot_core::usage::UsageGroupRow {
                id: Some("mystery-model".to_string()),
                label: Some("mystery-model".to_string()),
                totals: totals(100, 0, 50),
            }],
        };
        let costs = price_report(&report, &BTreeMap::new());
        assert!(!costs.priced);
        assert_eq!(costs.rows[0].cost, None);
        assert_eq!(costs.unpriced_models, vec!["mystery-model".to_string()]);
    }
}
