//! Checks that a whole ledger adds up.
use super::*;

/// An empty state.
pub struct Nothing;

impl Read for Nothing {
    fn get_raw(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    fn range(&self, _: &[u8], _: &[u8]) -> Vec<Kv> {
        vec![]
    }
}

/// Economy invariants: gold is only created or destroyed where the rules say so, and every item
/// is in exactly one place.
pub fn audit(s: &impl Read) -> Result<()> {
    let meta: Meta = s.get(K_META).unwrap();
    let (accounts, auctions, offers) = (s.prefix::<Account>(b"a/"), s.prefix::<Auction>(b"u/"), s.prefix::<Offer>(b"o/"));
    let unbonding: u64 = s.prefix::<Expiry>(b"q/").iter().map(|e| if let Expiry::Unbond { gold, .. } = e { *gold } else { 0 }).sum();
    let gold = accounts.iter().map(|a| a.gold).sum::<u64>()
        + auctions.iter().map(|a| a.bid).sum::<u64>()
        + offers.iter().map(|o| o.give_gold).sum::<u64>()
        + s.prefix::<Validator>(b"v/").iter().map(|v| v.stake).sum::<u64>()
        + unbonding;
    if gold != meta.supply {
        bail!("gold supply is {} but {gold} exists", meta.supply);
    }
    // Decoding is the check: a snapshot could hold garbage here.
    s.prefix::<Pending>(b"p/");
    let council: Council = s.get(K_COUNCIL).unwrap();
    if !council.open && (council.seats.is_empty() || s.get::<Vec<Active>>(K_SET).unwrap().iter().any(|v| v.power != 1)) {
        bail!("the signers do not have one vote each");
    }
    let mut places: BTreeMap<u64, Option<Addr>> = BTreeMap::new();
    let mut put = |id: u64, who: Option<Addr>| match places.insert(id, who) {
        Some(_) => Err(eyre!("item {id} is in two places")),
        None => Ok(()),
    };
    for a in &accounts {
        for id in a.bag.iter().chain(&a.heroes) {
            put(*id, Some(a.addr))?;
        }
        if a.goods.iter().any(|(good, n)| *good as usize >= GOODS || *n == 0) {
            bail!("{} has goods that do not exist", a.name);
        }
        if !a.party.iter().flatten().all(|h| a.heroes.contains(h)) {
            bail!("{} has a stranger in the party", a.name);
        }
        let codex: Codex = s.get(k_codex(&a.addr)).unwrap_or_default();
        if !codex.sound() || a.spent() > codex.points(a, meta.rules) || !a.talents.sound() {
            bail!("{} knows more than there is", a.name);
        }
        let run: Option<Run> = s.get(k_run(&a.addr));
        if run.is_some_and(|r| !r.sound(a.best)) {
            bail!("{} is on a boss run that cannot be", a.name);
        }
    }
    auctions.iter().try_for_each(|a| put(a.asset, None))?;
    offers.iter().flat_map(|o| &o.give).try_for_each(|i| put(*i, None))?;
    let (items, heroes) = (s.prefix::<Item>(b"i/"), s.prefix::<Hero>(b"h/"));
    for h in &heroes {
        for id in h.gear.iter().flatten() {
            if places.insert(*id, h.owner).is_some() {
                bail!("item {id} is in two places");
            }
        }
    }
    let crates = s.prefix::<Crate>(b"b/");
    if crates.iter().any(|c| c.good as usize >= GOODS || c.count == 0) {
        bail!("a crate holds goods that do not exist");
    }
    let owned = items.iter().map(|i| (i.id, i.owner)).chain(heroes.iter().map(|h| (h.id, h.owner)));
    let owned = owned.chain(crates.iter().map(|c| (c.id, c.owner)));
    if items.len() + heroes.len() + crates.len() != places.len() || owned.into_iter().any(|(id, owner)| places.get(&id) != Some(&owner)) {
        bail!("items and owners disagree");
    }
    Ok(())
}
