//! Robust price statistics and barter-quote valuation.
//!
//! - [`price_stats`]: interpolated percentiles, an IQR "ceiling" and a sample/spread confidence,
//!   ported from `stats.py` / `valuation.py` of nickell-andrew/diabloItemEvaluator-codex (MIT,
//!   Copyright (c) 2026 Andrew Nickell).
//! - [`AnchorSolver`]: values items relative to an anchor item from barter trades ("Ber + Jah OR
//!   3× Lo"), seeded from single-item offers in the anchor and propagated in layers with a
//!   retail-first median and a trimmed second pass. Ported from `anchor_layered.py` of
//!   sun2002lsw/D2R-Traderie-Tracker-Appraiser (MIT).
//!
//! See `licenses/THIRD-PARTY-CODE.md` for the full notices.

use indexmap::IndexMap;
use std::collections::BTreeSet;

/// Linear-interpolated percentile of an ascending slice (`p` in 0..=1).
pub fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    match sorted.len() {
        0 => None,
        1 => Some(sorted[0]),
        n => {
            let rank = p.clamp(0.0, 1.0) * (n - 1) as f64;
            let (lo, hi) = (rank.floor() as usize, rank.ceil() as usize);
            Some(sorted[lo] + (sorted[hi] - sorted[lo]) * (rank - lo as f64))
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PriceStats {
    pub count: usize,
    pub min: f64,
    pub p10: f64,
    pub p25: f64,
    pub median: f64,
    pub p75: f64,
    pub p90: f64,
    pub max: f64,
    /// Highest price that is not an outlier: `max(p90, q3 + 1.5 × IQR)`.
    pub ceiling: f64,
    /// "높음" (≥20 prices, p90/p10 ≤ 4), "보통" (≥8, ≤ 8) or "낮음".
    pub confidence: &'static str,
}

pub fn price_stats(values: &[f64]) -> Option<PriceStats> {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let q = |p| percentile(&v, p).unwrap_or(f64::NAN);
    let (p10, p25, median, p75, p90) = (q(0.10), q(0.25), q(0.5), q(0.75), q(0.90));
    let ceiling = p90.max(p75 + 1.5 * (p75 - p25).max(0.0));
    let spread = p90 / p10.max(0.0001);
    let confidence = if v.len() >= 20 && spread <= 4.0 {
        "높음"
    } else if v.len() >= 8 && spread <= 8.0 {
        "보통"
    } else {
        "낮음"
    };
    Some(PriceStats {
        count: v.len(),
        min: v[0],
        p10,
        p25,
        median,
        p75,
        p90,
        max: v[v.len() - 1],
        ceiling,
        confidence,
    })
}

/// One way to pay: `(quantity, item name)` parts, e.g. Ber + 2× Lo.
pub type Offer = Vec<(f64, String)>;

/// Parses the app's Traderie price text ("2× Ber Rune + Lo Rune OR Jah Rune") into alternatives.
pub fn parse_offers(price: &str) -> Vec<Offer> {
    price
        .split(" OR ")
        .filter_map(|alt| {
            let parts: Option<Offer> = alt
                .split(" + ")
                .map(|part| {
                    let part = part.trim();
                    let (qty, name) = match part.split_once('×') {
                        Some((q, n)) => (q.trim().parse::<f64>().ok()?, n.trim()),
                        None => (1.0, part),
                    };
                    (qty > 0.0 && qty.is_finite() && !name.is_empty()).then(|| (qty, name.to_string()))
                })
                .collect();
            parts.filter(|p| !p.is_empty())
        })
        .collect()
}

/// `(count sold, alternative offers)` — "sold `count` of the item for any one of these".
pub type Trade = (f64, Vec<Offer>);

#[derive(Debug, Clone)]
pub struct AnchorSolver {
    pub anchor: String,
    pub max_iters: usize,
    /// Trades selling at most this many units are "retail" and preferred when aggregating.
    pub retail_cnt_max: f64,
    pub agg_quantile: f64,
    /// Fraction cut from each end of an item's unit prices in the trimmed pass.
    pub trim_alpha: f64,
    pub trim_min_trades: usize,
}

impl AnchorSolver {
    pub fn new(anchor: &str) -> Self {
        Self {
            anchor: anchor.to_string(),
            max_iters: 50,
            retail_cnt_max: 5.0,
            agg_quantile: 0.5,
            trim_alpha: 0.10,
            trim_min_trades: 10,
        }
    }

    fn nearest_quantile(sorted: &[f64], q: f64) -> f64 {
        let idx = (q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64).round() as usize;
        sorted[idx]
    }

    fn offer_cost(offer: &Offer, values: &IndexMap<String, f64>) -> Option<f64> {
        offer.iter().try_fold(0.0, |acc, (m, name)| {
            let v = *values.get(name)?;
            (v.is_finite() && v > 0.0).then_some(acc + m * v)
        })
    }

    /// Cheapest known alternative per unit sold.
    fn unit_cost(trade: &Trade, values: &IndexMap<String, f64>) -> Option<f64> {
        let (cnt, offers) = trade;
        if *cnt <= 0.0 {
            return None;
        }
        offers
            .iter()
            .filter_map(|o| Self::offer_cost(o, values))
            .map(|c| c / cnt)
            .min_by(f64::total_cmp)
    }

    fn aggregate(&self, units: &[(f64, f64)]) -> Option<f64> {
        let retail: Vec<f64> = units.iter().filter(|(c, _)| *c <= self.retail_cnt_max).map(|u| u.1).collect();
        let mut pool = if retail.is_empty() { units.iter().map(|u| u.1).collect() } else { retail };
        if pool.is_empty() {
            return None;
        }
        pool.sort_by(f64::total_cmp);
        Some(Self::nearest_quantile(&pool, self.agg_quantile))
    }

    /// Seed from single-item anchor offers, then relax monotonically (Bellman-Ford style): every
    /// pass evaluates each non-seed item from the previous pass's values and updates it only when
    /// newly valued or strictly cheaper (so a cheaper `OR` alternative valued later still lowers
    /// it and input order never matters, while positive-sum cycles can never diverge upward).
    /// Unvalued items are left out.
    pub fn appraise(&self, trades: &IndexMap<String, Vec<Trade>>) -> IndexMap<String, f64> {
        let mut values: IndexMap<String, f64> = IndexMap::new();
        values.insert(self.anchor.clone(), 1.0);
        for (cnt, offers) in trades.get(&self.anchor).into_iter().flatten() {
            if *cnt <= 0.0 {
                continue;
            }
            for offer in offers {
                if let [(m, name)] = offer.as_slice() {
                    if *m > 0.0 && name != &self.anchor {
                        let v = cnt / m;
                        if values.get(name).is_none_or(|&old| v < old) {
                            values.insert(name.clone(), v);
                        }
                    }
                }
            }
        }
        let seeds: BTreeSet<String> = values.keys().cloned().collect();
        for _ in 0..self.max_iters {
            let prev = values.clone();
            let mut changed = false;
            for (item, list) in trades {
                if seeds.contains(item) {
                    continue;
                }
                let units: Vec<(f64, f64)> =
                    list.iter().filter_map(|t| Self::unit_cost(t, &prev).map(|u| (t.0, u))).collect();
                let Some(v) = self.aggregate(&units) else { continue };
                let improved = prev
                    .get(item)
                    .is_none_or(|&old| v < old - 1e-9 * old.abs().max(1.0));
                if improved {
                    values.insert(item.clone(), v);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        values
    }

    /// `appraise`, then drop each item's trades outside its [alpha, 1-alpha] unit-price band
    /// (items with at least `trim_min_trades` trades) and appraise again.
    pub fn solve_with_trimming(&self, trades: &IndexMap<String, Vec<Trade>>, passes: usize) -> IndexMap<String, f64> {
        let mut values = self.appraise(trades);
        let mut filtered = trades.clone();
        for _ in 0..passes.max(2) - 1 {
            for list in filtered.values_mut() {
                let units: Vec<(usize, f64)> = list
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| Self::unit_cost(t, &values).map(|u| (i, u)))
                    .collect();
                if units.len() < self.trim_min_trades || !(0.0 < self.trim_alpha && self.trim_alpha < 0.5) {
                    continue;
                }
                let mut sorted: Vec<f64> = units.iter().map(|u| u.1).collect();
                sorted.sort_by(f64::total_cmp);
                let lo = Self::nearest_quantile(&sorted, self.trim_alpha);
                let hi = Self::nearest_quantile(&sorted, 1.0 - self.trim_alpha);
                let keep: BTreeSet<usize> = units.iter().filter(|(_, u)| lo <= *u && *u <= hi).map(|(i, _)| *i).collect();
                let mut i = 0;
                list.retain(|_| {
                    let k = keep.contains(&i);
                    i += 1;
                    k
                });
            }
            values = self.appraise(&filtered);
        }
        values
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuoteValue {
    /// Unit the prices are expressed in (the most common single-item payment).
    pub anchor: String,
    pub stats: PriceStats,
}

/// Values a set of barter quotes for the same item in one common unit. Alternatives inside a
/// quote ("2× Ber OR 3× Lo") are treated as equal-value trades between the payment items, which
/// lets the anchor solver price the other payments; each quote then costs its cheapest
/// alternative. `None` without a single-item payment or with fewer than two priced quotes.
pub fn value_quotes(quotes: &[&str]) -> Option<QuoteValue> {
    let parsed: Vec<Vec<Offer>> = quotes.iter().map(|q| parse_offers(q)).filter(|o| !o.is_empty()).collect();
    let mut freq: IndexMap<String, usize> = IndexMap::new();
    for offers in &parsed {
        let singles: BTreeSet<&str> =
            offers.iter().filter_map(|o| (o.len() == 1).then(|| o[0].1.as_str())).collect();
        for s in singles {
            *freq.entry(s.to_string()).or_insert(0) += 1;
        }
    }
    let anchor = freq.iter().max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))?.0.clone();

    let mut trades: IndexMap<String, Vec<Trade>> = IndexMap::new();
    for offers in parsed.iter().filter(|o| o.len() >= 2) {
        for (i, o) in offers.iter().enumerate() {
            if let [(qty, name)] = o.as_slice() {
                let others: Vec<Offer> =
                    offers.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, x)| x.clone()).collect();
                trades.entry(name.clone()).or_default().push((*qty, others));
            }
        }
    }
    let values = AnchorSolver::new(&anchor).solve_with_trimming(&trades, 2);
    let costs: Vec<f64> = parsed
        .iter()
        .filter_map(|offers| AnchorSolver::unit_cost(&(1.0, offers.clone()), &values))
        .collect();
    if costs.len() < 2 {
        return None;
    }
    Some(QuoteValue { anchor, stats: price_stats(&costs)? })
}

/// Runes in game order: (English, Korean).
pub const RUNE_NAMES: [(&str, &str); 33] = [
    ("El", "엘"), ("Eld", "엘드"), ("Tir", "티르"), ("Nef", "네프"), ("Eth", "에드"), ("Ith", "아이드"),
    ("Tal", "탈"), ("Ral", "랄"), ("Ort", "오르트"), ("Thul", "주울"), ("Amn", "앰"), ("Sol", "솔"),
    ("Shael", "샤엘"), ("Dol", "돌"), ("Hel", "헬"), ("Io", "이오"), ("Lum", "룸"), ("Ko", "코"),
    ("Fal", "팔"), ("Lem", "렘"), ("Pul", "풀"), ("Um", "우움"), ("Mal", "말"), ("Ist", "이스트"),
    ("Gul", "굴"), ("Vex", "벡스"), ("Ohm", "오움"), ("Lo", "로"), ("Sur", "수르"), ("Ber", "베르"),
    ("Jah", "자"), ("Cham", "참"), ("Zod", "조드"),
];

/// Korean label for a Traderie payment name ("Ber Rune" → "베르 룬"); other names unchanged.
pub fn payment_label(name: &str) -> String {
    let rune = name.strip_suffix(" Rune").unwrap_or(name);
    RUNE_NAMES
        .iter()
        .find(|(en, _)| en.eq_ignore_ascii_case(rune) && rune.len() < name.len())
        .map(|(_, ko)| format!("{ko} 룬"))
        .unwrap_or_else(|| name.to_string())
}

/// Rounding used for barter values: one decimal below 10, whole numbers above.
pub fn round_value(v: f64) -> f64 {
    if v < 10.0 { (v * 10.0).round() / 10.0 } else { v.round() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_interpolate_and_confidence_tracks_spread() {
        let s = price_stats(&[10.0, 20.0, 30.0, 40.0]).unwrap();
        assert_eq!((s.p25, s.median, s.p75), (17.5, 25.0, 32.5));
        assert_eq!(s.ceiling, 32.5 + 1.5 * 15.0);
        assert_eq!(s.confidence, "낮음");
        let tight: Vec<f64> = (0..20).map(|i| 100.0 + i as f64).collect();
        assert_eq!(price_stats(&tight).unwrap().confidence, "높음");
        let wide: Vec<f64> = (0..20).map(|i| if i % 2 == 0 { 1.0 } else { 50.0 }).collect();
        assert_eq!(price_stats(&wide).unwrap().confidence, "낮음");
        assert!(price_stats(&[]).is_none());
    }

    #[test]
    fn parses_app_price_text() {
        assert_eq!(
            parse_offers("2× Ber Rune + Lo Rune OR Jah Rune"),
            vec![
                vec![(2.0, "Ber Rune".to_string()), (1.0, "Lo Rune".to_string())],
                vec![(1.0, "Jah Rune".to_string())],
            ]
        );
        assert_eq!(parse_offers("0.5× Ist Rune"), vec![vec![(0.5, "Ist Rune".to_string())]]);
        assert!(parse_offers("").is_empty());
    }

    #[test]
    fn solver_propagates_layers_from_anchor() {
        // Anchor Ist. Ber sells for 4 Ist; Jah for Ber + 2 Ist; Lo for half a Jah.
        let one = |q: f64, n: &str| vec![(q, n.to_string())];
        let mut trades: IndexMap<String, Vec<Trade>> = IndexMap::new();
        trades.insert("Ist".into(), vec![(4.0, vec![one(1.0, "Ber")])]);
        trades.insert("Jah".into(), vec![(1.0, vec![vec![(1.0, "Ber".into()), (2.0, "Ist".into())]])]);
        trades.insert("Lo".into(), vec![(2.0, vec![one(1.0, "Jah")])]);
        let v = AnchorSolver::new("Ist").appraise(&trades);
        assert_eq!((v["Ist"], v["Ber"], v["Jah"], v["Lo"]), (1.0, 4.0, 6.0, 3.0));
    }

    #[test]
    fn solver_is_order_independent_for_later_cheaper_alternatives() {
        // Ber = 1; Zod sells for 100 Ber OR 1 Lo; Lo sells for 1 Ber. Zod must be 1 in both orders.
        let zod: (String, Vec<Trade>) =
            ("Zod".into(), vec![(1.0, vec![vec![(100.0, "Ber".into())], vec![(1.0, "Lo".into())]])]);
        let lo: (String, Vec<Trade>) = ("Lo".into(), vec![(1.0, vec![vec![(1.0, "Ber".into())]])]);
        for order in [[zod.clone(), lo.clone()], [lo, zod]] {
            let trades: IndexMap<String, Vec<Trade>> = order.into_iter().collect();
            let v = AnchorSolver::new("Ber").appraise(&trades);
            assert_eq!((v["Ber"], v["Lo"], v["Zod"]), (1.0, 1.0, 1.0), "{:?}", trades.keys());
            assert_eq!(AnchorSolver::new("Ber").solve_with_trimming(&trades, 2)["Zod"], 1.0);
        }
    }

    #[test]
    fn solver_does_not_diverge_on_positive_cycles() {
        // Ber = 1; Lo has trades (2 Ber) and (Jah + Ber); Jah has (Lo + Ber).
        // Must converge finitely to Lo=2, Jah=3 regardless of max_iters (no upward cycle drift).
        let mut trades: IndexMap<String, Vec<Trade>> = IndexMap::new();
        trades.insert(
            "Lo".into(),
            vec![
                (1.0, vec![vec![(2.0, "Ber".into())]]),
                (1.0, vec![vec![(1.0, "Jah".into()), (1.0, "Ber".into())]]),
            ],
        );
        trades.insert(
            "Jah".into(),
            vec![(1.0, vec![vec![(1.0, "Lo".into()), (1.0, "Ber".into())]])],
        );
        let mut s50 = AnchorSolver::new("Ber");
        s50.max_iters = 50;
        let mut s100 = AnchorSolver::new("Ber");
        s100.max_iters = 100;
        let v50 = s50.appraise(&trades);
        let v100 = s100.appraise(&trades);
        assert_eq!((v50["Lo"], v50["Jah"]), (2.0, 3.0));
        assert_eq!((v100["Lo"], v100["Jah"]), (2.0, 3.0));
    }

    #[test]
    fn trimming_drops_outlier_trades() {
        let mut trades: IndexMap<String, Vec<Trade>> = IndexMap::new();
        let mut ber: Vec<Trade> = (0..9).map(|_| (1.0, vec![vec![(4.0, "Ist".to_string())]])).collect();
        ber.push((1.0, vec![vec![(400.0, "Ist".to_string())]]));
        ber.push((1.0, vec![vec![(0.01, "Ist".to_string())]]));
        trades.insert("Ber".into(), ber);
        let v = AnchorSolver::new("Ist").solve_with_trimming(&trades, 2);
        assert_eq!(v["Ber"], 4.0);
    }

    #[test]
    fn quotes_are_valued_in_the_common_unit() {
        let quotes = ["Ber Rune", "2× Ber Rune", "Ber Rune OR 2× Lo Rune", "3× Lo Rune", "Ber Rune + Lo Rune"];
        let q = value_quotes(&quotes).unwrap();
        assert_eq!(q.anchor, "Ber Rune");
        // Lo = Ber / 2 from the OR quote, so 3 Lo = 1.5 Ber and Ber + Lo = 1.5 Ber.
        let mut got: Vec<f64> = vec![q.stats.min, q.stats.median, q.stats.max];
        got.iter_mut().for_each(|x| *x = round_value(*x));
        assert_eq!(got, vec![1.0, 1.5, 2.0]);
        assert_eq!(q.stats.count, 5);
        assert!(value_quotes(&["Ber Rune + Lo Rune"]).is_none());
    }
}
