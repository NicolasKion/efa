//! Abyssal modules for sale on contracts, from `MutaMarket`'s public API (mutamarket.com/api):
//! what each was made from, what it rolled and what the contract asks.

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde::Deserialize;

use crate::{
    data::{Catalog, TypeId},
    fit::{Module, Mutation},
    net::Http,
};

const BASE: &str = "https://mutamarket.com/api";

/// One abyssal module on a contract of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    /// The game's ID of the item.
    pub item_id: i64,
    /// The abyssal type it is.
    pub type_id: TypeId,
    pub base: TypeId,
    pub mutaplasmid: TypeId,
    /// Rolled values by attribute ID.
    pub attrs: Vec<(i32, f64)>,
    pub contract: i64,
    /// What the contract asks, in ISK.
    pub price: f64,
}

impl Listing {
    /// The module as it would be fitted. None when the catalog does not know the mutaplasmid
    /// or what it takes.
    pub fn module(&self, catalog: &Catalog) -> Option<Module> {
        let (abyssal, mutation) = Mutation::with_values(
            catalog,
            self.base,
            self.mutaplasmid,
            self.attrs.iter().copied(),
        )?;
        let mut module = Module::new(catalog, abyssal);
        module.mutation = Some(mutation);
        Some(module)
    }

    /// Where the module is on `MutaMarket`.
    pub fn url(&self) -> String {
        format!("https://mutamarket.com/modules/{}", self.item_id)
    }
}

#[derive(Deserialize)]
struct Page {
    data: Vec<RawModule>,
}

#[derive(Deserialize)]
struct Id {
    id: TypeId,
}

#[derive(Deserialize)]
struct RawModule {
    id: i64,
    #[serde(rename = "type")]
    kind: Id,
    source_type: Option<Id>,
    mutaplasmid: Option<Id>,
    #[serde(default)]
    mutated_attributes: Vec<RawAttr>,
    contract: Option<RawContract>,
}

#[derive(Deserialize)]
struct RawAttr {
    id: i32,
    value: f64,
    /// Worked out by `MutaMarket` from the rolled ones, like a heat sink's DPS increase.
    #[serde(default)]
    is_derived: bool,
}

#[derive(Deserialize)]
struct RawContract {
    id: i64,
    price: f64,
    #[serde(default)]
    asking_for_items: bool,
    #[serde(default)]
    plex_count: i64,
}

impl RawModule {
    /// None for what cannot be bought for plain ISK.
    fn listing(self) -> Option<Listing> {
        let contract = self.contract?;
        if contract.asking_for_items || contract.plex_count > 0 || contract.price <= 0.0 {
            return None;
        }
        Some(Listing {
            item_id: self.id,
            type_id: self.kind.id,
            base: self.source_type?.id,
            mutaplasmid: self.mutaplasmid?.id,
            attrs: self
                .mutated_attributes
                .into_iter()
                .filter(|a| !a.is_derived)
                .map(|a| (a.id, a.value))
                .collect(),
            contract: contract.id,
            price: contract.price,
        })
    }
}

/// The listings in one page of the API's answer.
fn parse(body: &[u8]) -> Result<Vec<Listing>, String> {
    let page: Page = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    Ok(page
        .data
        .into_iter()
        .filter_map(RawModule::listing)
        .collect())
}

/// Price caps a type is asked for at, in ISK, besides the caller's own: the most valuable
/// modules under each, so cheap ones come along and not only the officer rolls.
const BANDS: [u64; 4] = [100_000_000, 500_000_000, 2_000_000_000, 10_000_000_000];

/// The caps to ask at for a search that may spend `max_price` on a module: the bands under it,
/// then the limit itself, None for no limit.
fn caps(max_price: Option<u64>) -> Vec<Option<u64>> {
    BANDS
        .into_iter()
        .filter(|&band| max_price.is_none_or(|max| band < max))
        .map(Some)
        .chain([max_price])
        .collect()
}

/// How long an answer of the site is used again. A search is often run a few times over with
/// another budget or goal, and the contracts do not change that fast.
const FRESH: Duration = Duration::from_secs(60);

/// One answer of the site: the abyssal type and the price cap asked at, when, and the modules.
type Answers = HashMap<(TypeId, Option<u64>), (Instant, Vec<Listing>)>;

static ANSWERS: LazyLock<Mutex<Answers>> = LazyLock::new(Mutex::default);

/// The hundred most valuable modules of one abyssal type under one price cap, from the site
/// or from its answer of less than a minute ago.
fn page(http: &dyn Http, abyssal: TypeId, cap: Option<u64>) -> Result<Vec<Listing>, String> {
    let key = (abyssal, cap);
    if let Ok(answers) = ANSWERS.lock()
        && let Some((at, listings)) = answers.get(&key)
        && at.elapsed() < FRESH
    {
        return Ok(listings.clone());
    }
    let price = cap.map_or_else(String::new, |max| format!("/contract-price/{max}"));
    let url = format!(
        "{BASE}/modules/type/{abyssal}/contracts-only/item-exchange/no-multi-item-contracts\
         {price}/sort/value/desc"
    );
    let reply = http.get(&url, &[])?;
    // The site answers 404 for a type it has no modules of.
    let listings = if reply.status == 404 {
        Vec::new()
    } else {
        parse(&reply.ok(&url)?.body).map_err(|e| format!("{url}: {e}"))?
    };
    if let Ok(mut answers) = ANSWERS.lock() {
        answers.retain(|_, (at, _)| at.elapsed() < FRESH);
        answers.insert(key, (Instant::now(), listings.clone()));
    }
    Ok(listings)
}

/// Modules of one abyssal type on item exchange contracts that hold nothing else, costing
/// `max_price` at most when that is given: the hundred most valuable at each of a few price
/// caps, asked for side by side. Answers are kept for a minute, so searching again soon asks
/// the site nothing.
pub fn fetch(
    http: &dyn Http,
    abyssal: TypeId,
    max_price: Option<u64>,
) -> Result<Vec<Listing>, String> {
    let caps = caps(max_price);
    let pages: Vec<Result<Vec<Listing>, String>> = std::thread::scope(|scope| {
        let asked: Vec<_> = caps
            .iter()
            .map(|&cap| scope.spawn(move || page(http, abyssal, cap)))
            .collect();
        asked
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("the request failed".to_owned()))
            })
            .collect()
    });
    let mut found: Vec<Listing> = Vec::new();
    let mut seen = HashSet::new();
    for page in pages {
        found.extend(page?.into_iter().filter(|l| seen.insert(l.item_id)));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"{"data":[
      {"id":1056671494228,"type":{"id":49726,"name":"Abyssal Heat Sink"},
       "source_type":{"id":15810,"name":"Imperial Navy Heat Sink"},
       "mutaplasmid":{"id":49729,"name":"Unstable Heat Sink Mutaplasmid"},
       "mutated_attributes":[
         {"id":50,"value":23.64,"is_derived":false},
         {"id":64,"value":1.1462,"is_derived":false},
         {"id":5000005,"value":1.3266,"is_derived":true}],
       "contract":{"id":238555428,"type":"item_exchange","price":15000000000.0,
                   "asking_for_items":false,"plex_count":0}},
      {"id":2,"type":{"id":49726},"source_type":{"id":15810},"mutaplasmid":{"id":49729},
       "mutated_attributes":[],"contract":null},
      {"id":3,"type":{"id":49726},"source_type":{"id":15810},"mutaplasmid":{"id":49729},
       "mutated_attributes":[],
       "contract":{"id":9,"price":1.0,"asking_for_items":true,"plex_count":0}}],
     "meta":{"next_cursor":"abc"}}"#;

    #[test]
    fn a_page_gives_the_modules_isk_buys() {
        let listings = parse(PAGE.as_bytes()).unwrap();
        assert_eq!(listings.len(), 1);
        let l = &listings[0];
        assert_eq!(
            (l.item_id, l.type_id, l.base, l.mutaplasmid),
            (1_056_671_494_228, 49726, 15810, 49729)
        );
        assert_eq!(l.attrs, vec![(50, 23.64), (64, 1.1462)]);
        assert_eq!((l.contract, l.price), (238_555_428, 15e9));
    }

    #[test]
    fn a_type_is_asked_for_at_the_caps_under_the_budget() {
        assert_eq!(
            caps(Some(300_000_000)),
            [Some(100_000_000), Some(300_000_000)]
        );
        assert_eq!(caps(Some(50_000_000)), [Some(50_000_000)]);
        assert_eq!(caps(None).len(), BANDS.len() + 1);
        assert_eq!(caps(None).last(), Some(&None));
    }
}
