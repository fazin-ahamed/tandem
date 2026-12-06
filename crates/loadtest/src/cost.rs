// SPDX-License-Identifier: AGPL-3.0-only
//! The cost model, as arithmetic on two inputs: what the run measured, and a price list the operator supplies.
//! Nothing here knows a provider or a product. A number only appears if it came from the prices file, so the tool
//! cannot invent a bill, and it never reports the bounty cap as met without invoices.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The bounty ceiling in USD a month: `Tandem_PRD_TRD.md:104` and `:121` set recurring hosting at `<=$500/month`
/// for the reference workload, and Addendum 11 repeats it for every hosted component.
pub const BOUNTY_CAP_USD: f64 = 500.0;
/// The planning envelope in USD a month: Addendum 11's table, `400 + 25 + 10 + 5 + 0 + 35 = 475`, which is the
/// $25-below-ceiling figure it describes. The PRD's own base estimate is 400 (`Tandem_PRD_TRD.md:918`).
pub const PLANNED_ALLOC_USD: f64 = 475.0;

/// One month of prices, in USD. Every field is optional because a price the operator cannot cite must stay empty
/// rather than be guessed. `prices.example.toml` shows the shape with one cited basket filled in.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Prices {
    /// Per vCPU-month of compute.
    pub compute_vcpu_month: Option<f64>,
    /// Per GiB-month of resident memory.
    pub compute_memory_gib_month: Option<f64>,
    /// Per GiB-month of database storage.
    pub database_storage_gib_month: Option<f64>,
    /// Per million database read or write operations.
    pub database_io_per_million: Option<f64>,
    /// Per GiB-month of object storage, which is where backups live.
    pub object_storage_gib_month: Option<f64>,
    /// Per GiB of egress out to members and apps.
    pub egress_per_gib: Option<f64>,
    /// Free egress the provider includes, in GiB a month.
    pub egress_free_gib: Option<f64>,
    /// Per monitoring unit-month, with `monitoring_unit` saying what a unit is.
    pub monitoring_per_unit_month: Option<f64>,
    pub monitoring_unit: Option<String>,
    /// Where each price came from: a provider page, with URL and the date it was read.
    #[serde(default)]
    pub sources: BTreeMap<String, String>,
}

impl Prices {
    /// Reads a prices file. A missing file is an empty price list, which prices nothing.
    pub fn load(path: Option<&Path>) -> anyhow::Result<Prices> {
        let Some(path) = path else {
            return Ok(Prices::default());
        };
        let text = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?;
        let prices: Prices = toml::from_str(&text)
            .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?;
        Ok(prices)
    }

    /// The components with no price, so a report can say what is unknown instead of showing a small total.
    pub fn missing(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for (name, set) in [
            ("compute_vcpu_month", self.compute_vcpu_month),
            ("compute_memory_gib_month", self.compute_memory_gib_month),
            (
                "database_storage_gib_month",
                self.database_storage_gib_month,
            ),
            ("database_io_per_million", self.database_io_per_million),
            ("object_storage_gib_month", self.object_storage_gib_month),
            ("egress_per_gib", self.egress_per_gib),
            ("monitoring_per_unit_month", self.monitoring_per_unit_month),
        ] {
            if set.is_none() {
                out.push(name);
            }
        }
        if self.monitoring_per_unit_month.is_some() && self.monitoring_unit.is_none() {
            out.push("monitoring_unit");
        }
        out
    }
}

/// Invoice numbers the operator supplied, from a second file so a price list alone cannot claim verification.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Invoices {
    /// Real invoice or statement numbers, one per line of a month, as the provider wrote them.
    #[serde(default)]
    pub numbers: Vec<String>,
    /// Who issued them.
    #[serde(default)]
    pub provider: Option<String>,
    /// The month they cover, such as "2026-11".
    #[serde(default)]
    pub month: Option<String>,
}

impl Invoices {
    pub fn load(path: Option<&Path>) -> anyhow::Result<Invoices> {
        let Some(path) = path else {
            return Ok(Invoices::default());
        };
        let text = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?;
        Ok(toml::from_str(&text)
            .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?)
    }

    pub fn any(&self) -> bool {
        self.numbers.iter().any(|n| !n.trim().is_empty())
    }
}

/// What a month of the service is expected to consume. Every figure traces back to a measured run: this struct is
/// the only way usage reaches money.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct Usage {
    /// vCPU held for the month, averaged or peaked, as the `basis` in the report says.
    pub vcpu: f64,
    /// GiB of RAM held for the month.
    pub memory_gib: f64,
    /// GiB of database storage at month end.
    pub database_storage_gib: f64,
    /// Million database read or write operations in the month.
    pub database_io_millions: f64,
    /// GiB of backups in object storage, all retained copies.
    pub backup_storage_gib: f64,
    /// GiB sent out in the month.
    pub egress_gib: f64,
    /// Monitoring units in the month, whatever `monitoring_unit` names.
    pub monitoring_units: f64,
}

/// One priced component.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Line {
    pub usd: f64,
    pub priced: bool,
}

/// A month's cost, component by component. `total` is `None` unless every component was priced, because a partial
/// total read as a monthly bill would be a false claim.
#[derive(Clone, Debug, Serialize)]
pub struct Cost {
    pub compute: Option<Line>,
    pub database: Option<Line>,
    pub objects: Option<Line>,
    pub egress: Option<Line>,
    pub monitoring: Option<Line>,
    pub total: Option<f64>,
    pub cap_usd: f64,
    /// Whether the total is under the cap: `None` when there is no total to compare.
    pub within_cap: Option<bool>,
    /// `no invoice` unless invoice numbers were supplied, whatever the arithmetic says.
    pub unverified: Option<String>,
    pub invoices: Vec<String>,
    /// Which price fields were empty.
    pub missing: Vec<&'static str>,
    /// `measured` or `extrapolated`, carried through from the usage so a cost can never look harder than it is.
    pub basis: String,
}

impl Cost {
    /// I42 needs invoices *and* benchmark evidence for the cost claim. Without invoices the answer is a fixed
    /// string, so a report can never read as a verified cost.
    pub fn verified(&self) -> bool {
        self.unverified.is_none()
    }

    pub fn claim(&self) -> String {
        match (&self.total, self.unverified.as_deref()) {
            (Some(total), None) if *total <= BOUNTY_CAP_USD => {
                format!(
                    "{total:.2} USD a month, under the {BOUNTY_CAP_USD:.0} cap, against {:?}",
                    self.invoices
                )
            }
            (Some(total), None) => {
                format!(
                    "{total:.2} USD a month, over the {BOUNTY_CAP_USD:.0} cap, against {:?}",
                    self.invoices
                )
            }
            (Some(total), Some(why)) => format!("{total:.2} USD a month: {why}"),
            (None, Some(why)) => {
                format!("not priced: {} fields empty, and {why}", self.missing.len())
            }
            (None, None) => "not priced: price fields empty".to_owned(),
        }
    }
}

/// The model: compute + database storage and I/O + object storage and backups + egress + monitoring.
pub fn monthly_cost(prices: &Prices, usage: &Usage, invoices: &Invoices, basis: &str) -> Cost {
    let money = |usd: Option<f64>, amount: f64| -> Option<Line> {
        usd.map(|rate| Line {
            usd: rate * amount,
            priced: true,
        })
    };
    let compute = match (prices.compute_vcpu_month, prices.compute_memory_gib_month) {
        (Some(cpu), Some(mem)) => Some(Line {
            usd: cpu * usage.vcpu + mem * usage.memory_gib,
            priced: true,
        }),
        _ => None,
    };
    let database = match (
        prices.database_storage_gib_month,
        prices.database_io_per_million,
    ) {
        (Some(storage), Some(io)) => Some(Line {
            usd: storage * usage.database_storage_gib + io * usage.database_io_millions,
            priced: true,
        }),
        _ => None,
    };
    let objects = money(prices.object_storage_gib_month, usage.backup_storage_gib);
    let billable = (usage.egress_gib - prices.egress_free_gib.unwrap_or(0.0)).max(0.0);
    let egress = money(prices.egress_per_gib, billable);
    let monitoring = money(prices.monitoring_per_unit_month, usage.monitoring_units);
    let parts = [&compute, &database, &objects, &egress, &monitoring];
    let total = parts
        .iter()
        .all(|p| p.is_some())
        .then(|| parts.iter().filter_map(|p| p.as_ref()).map(|p| p.usd).sum());
    let missing = prices.missing();
    let unverified = if invoices.any() {
        None
    } else {
        Some("no invoice".to_owned())
    };
    Cost {
        compute,
        database,
        objects,
        egress,
        monitoring,
        within_cap: total.map(|t| t <= BOUNTY_CAP_USD),
        total,
        cap_usd: BOUNTY_CAP_USD,
        unverified,
        invoices: invoices.numbers.clone(),
        missing,
        basis: basis.to_owned(),
    }
}

/// Multiply a month's usage component by component, so a 2x or 4x month is the same arithmetic on screen rather
/// than a new figure. A component that measured zero stays zero: a factor cannot create a number.
pub fn scale_usage(measured: &Usage, factors: &Usage) -> Usage {
    let times = |have: f64, factor: f64| if have == 0.0 { 0.0 } else { have * factor };
    Usage {
        vcpu: times(measured.vcpu, factors.vcpu),
        memory_gib: times(measured.memory_gib, factors.memory_gib),
        database_storage_gib: times(measured.database_storage_gib, factors.database_storage_gib),
        database_io_millions: times(measured.database_io_millions, factors.database_io_millions),
        backup_storage_gib: times(measured.backup_storage_gib, factors.backup_storage_gib),
        egress_gib: times(measured.egress_gib, factors.egress_gib),
        monitoring_units: times(measured.monitoring_units, factors.monitoring_units),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage() -> Usage {
        Usage {
            vcpu: 2.0,
            memory_gib: 4.0,
            database_storage_gib: 30.0,
            database_io_millions: 5.0,
            backup_storage_gib: 10.0,
            egress_gib: 100.0,
            monitoring_units: 3.0,
        }
    }

    fn prices() -> Prices {
        Prices {
            compute_vcpu_month: Some(30.0),
            compute_memory_gib_month: Some(4.0),
            database_storage_gib_month: Some(0.17),
            database_io_per_million: Some(0.2),
            object_storage_gib_month: Some(0.02),
            egress_per_gib: Some(0.085),
            egress_free_gib: Some(1.0),
            monitoring_per_unit_month: Some(0.5),
            monitoring_unit: Some("metric".into()),
            sources: BTreeMap::new(),
        }
    }

    #[test]
    fn an_empty_price_list_prices_nothing_and_invents_no_total() {
        // The honest default: no prices means no claim.
        let empty = Prices::default();
        let cost = monthly_cost(&empty, &usage(), &Invoices::default(), "measured");
        assert_eq!(cost.total, None);
        assert_eq!(cost.within_cap, None);
        assert_eq!(cost.missing.len(), 7, "{:?}", cost.missing);
        assert_eq!(cost.unverified.as_deref(), Some("no invoice"));
        assert!(!cost.verified());
        assert!(cost.claim().contains("not priced"));
        assert!(cost.claim().contains("no invoice"));
    }

    #[test]
    fn each_component_is_the_price_times_the_usage() {
        let cost = monthly_cost(&prices(), &usage(), &Invoices::default(), "extrapolated");
        // compute: 2 x 30 + 4 x 4 = 76
        assert_eq!(cost.compute.unwrap().usd, 76.0);
        // database: 30 x 0.17 + 5 x 0.2 = 6.1
        assert!((cost.database.unwrap().usd - 6.1).abs() < 1e-9);
        // objects: 10 x 0.02
        assert!((cost.objects.unwrap().usd - 0.2).abs() < 1e-9);
        // egress: the 1 GiB free allowance is subtracted first
        assert!((cost.egress.unwrap().usd - 99.0 * 0.085).abs() < 1e-9);
        // monitoring: 3 x 0.5
        assert!((cost.monitoring.unwrap().usd - 1.5).abs() < 1e-9);
        let total = cost.total.unwrap();
        // 76 + 6.1 + 0.2 + 8.415 + 1.5, the five components above added once.
        assert!((total - 92.215).abs() < 1e-9, "total {total}");
        assert_eq!(cost.basis, "extrapolated");
    }

    #[test]
    fn a_partially_priced_month_has_no_total() {
        let mut p = prices();
        p.egress_per_gib = None;
        let cost = monthly_cost(&p, &usage(), &Invoices::default(), "measured");
        assert_eq!(cost.total, None, "a partial sum is not a monthly cost");
        assert!(cost.egress.is_none());
        assert!(cost.missing.contains(&"egress_per_gib"));
    }

    #[test]
    fn the_cap_is_never_claimed_met_without_invoices() {
        // I42: cost under the ceiling needs actual invoices, not a model.
        let mut p = prices();
        p.compute_vcpu_month = Some(1.0);
        p.compute_memory_gib_month = Some(1.0);
        let cost = monthly_cost(&p, &usage(), &Invoices::default(), "measured");
        assert_eq!(cost.within_cap, Some(true), "the arithmetic is under 500");
        assert_eq!(cost.unverified.as_deref(), Some("no invoice"));
        assert!(
            !cost.claim().contains("under the 500 cap"),
            "an unverified run must not read as a met requirement: {}",
            cost.claim()
        );
        assert!(cost.claim().contains("no invoice"));
    }

    #[test]
    fn supplied_invoices_switch_the_verdict_and_are_recorded() {
        let invoices = Invoices {
            numbers: vec!["INV-2026-11-001".into()],
            provider: Some("example cloud".into()),
            month: Some("2026-11".into()),
        };
        let cost = monthly_cost(&prices(), &usage(), &invoices, "measured");
        assert_eq!(cost.unverified, None);
        assert!(cost.verified());
        assert_eq!(cost.invoices, vec!["INV-2026-11-001"]);
        assert!(cost.claim().contains("under the 500 cap"));
        // And an over-cap month says so, with the invoice still named.
        let big = Usage {
            vcpu: 40.0,
            ..usage()
        };
        let over = monthly_cost(&prices(), &big, &invoices, "measured");
        assert_eq!(over.within_cap, Some(false));
        assert!(over.claim().contains("over the 500 cap"));
        assert!(over.total.unwrap() > BOUNTY_CAP_USD);
    }

    #[test]
    fn the_prices_file_shape_is_toml_and_rejects_unknown_keys() {
        let text =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/prices.example.toml"))
                .expect("prices.example.toml ships with the crate");
        let parsed: Prices = toml::from_str(&text).expect("the example file parses");
        // A field the operator cannot cite stays commented out, so the model prices nothing instead of guessing.
        for field in parsed.missing() {
            assert!(
                field.starts_with("compute")
                    || field.starts_with("database")
                    || field.starts_with("object")
                    || field.starts_with("egress")
                    || field.starts_with("monitoring"),
                "unknown field {field}"
            );
        }
        // A price that is filled in must be traceable: the example file names where each came from.
        for (key, url) in &parsed.sources {
            assert!(url.contains("://"), "{key} does not cite a URL");
            assert!(url.contains("20"), "{key} does not give a date");
        }
        let fields = [
            ("compute_vcpu_month", parsed.compute_vcpu_month.is_some()),
            (
                "compute_memory_gib_month",
                parsed.compute_memory_gib_month.is_some(),
            ),
            (
                "database_storage_gib_month",
                parsed.database_storage_gib_month.is_some(),
            ),
            (
                "database_io_per_million",
                parsed.database_io_per_million.is_some(),
            ),
            (
                "object_storage_gib_month",
                parsed.object_storage_gib_month.is_some(),
            ),
            ("egress_per_gib", parsed.egress_per_gib.is_some()),
            ("egress_free_gib", parsed.egress_free_gib.is_some()),
            (
                "monitoring_per_unit_month",
                parsed.monitoring_per_unit_month.is_some(),
            ),
            ("monitoring_unit", parsed.monitoring_unit.is_some()),
        ];
        for (key, filled) in fields {
            if filled {
                assert!(
                    parsed.sources.contains_key(key),
                    "{key} has a price but no source"
                );
            }
        }
        assert_eq!(
            fields.iter().filter(|(_, filled)| *filled).count(),
            parsed.sources.len(),
            "the example file cites a source for every price it fills, and no others"
        );
        // A cited zero is a price, not a gap: it says the shape charges nothing per unit.
        assert_eq!(parsed.missing(), Vec::<&'static str>::new());
        let bad: Result<Prices, _> = toml::from_str("compute_vcpu_hour = 0.04");
        assert!(
            bad.is_err(),
            "a typo in a price key is an error, not a zero"
        );
    }

    #[test]
    fn a_cited_zero_prices_a_component_instead_of_leaving_it_out() {
        let prices = Prices {
            compute_vcpu_month: Some(9.18),
            compute_memory_gib_month: Some(0.0),
            database_storage_gib_month: Some(0.0),
            database_io_per_million: Some(0.0),
            object_storage_gib_month: Some(0.0074),
            egress_per_gib: Some(0.0012),
            monitoring_per_unit_month: Some(0.0),
            monitoring_unit: Some("metric series".into()),
            ..Default::default()
        };
        let cost = monthly_cost(&prices, &usage(), &Invoices::default(), "extrapolated");
        // Nothing is missing, so there is a total, and it is the sum of the parts that actually cost money.
        assert!(cost.missing.is_empty(), "{:?}", cost.missing);
        assert_eq!(cost.database.unwrap().usd, 0.0);
        assert_eq!(cost.monitoring.unwrap().usd, 0.0);
        let total = cost.total.expect("every component is priced");
        // 2 x 9.18 + 0 + 10 x 0.0074 + (100 - 0) x 0.0012 + 0
        assert!(
            (total - (18.36 + 0.074 + 0.12)).abs() < 1e-9,
            "total {total}"
        );
        // Still no claim of a verified month, because there is no invoice.
        assert_eq!(cost.unverified.as_deref(), Some("no invoice"));
        assert!(cost.claim().contains("no invoice"));
    }

    #[test]
    fn scaling_usage_is_visible_arithmetic() {
        let measured = Usage {
            vcpu: 1.0,
            database_storage_gib: 2.0,
            ..Default::default()
        };
        let wanted = Usage {
            vcpu: 10.0,
            database_storage_gib: 20.0,
            ..Default::default()
        };
        let scaled = scale_usage(&measured, &wanted);
        assert_eq!(scaled.vcpu, 10.0);
        assert_eq!(scaled.database_storage_gib, 40.0);
        // A component with no measurement stays at zero instead of becoming a guess.
        assert_eq!(scaled.egress_gib, 0.0);
    }
}
