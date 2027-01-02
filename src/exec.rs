//! The state transition function. Every node runs exactly this on every block, which is why
//! editing a game client changes nothing: the network computes your progress, you only ask.
use malachite_ed25519::{PublicKey, Signature};

use crate::rules::*;
use crate::state::*;
use crate::types::*;

mod apply;
mod council;
mod goods;
mod runs;
mod settle;
type Res<T = ()> = Result<T, &'static str>;

pub fn k_acc(a: &Addr) -> Vec<u8> {
    [b"a/", &a[..]].concat()
}
pub fn k_codex(a: &Addr) -> Vec<u8> {
    [b"x/", &a[..]].concat()
}
pub fn k_run(a: &Addr) -> Vec<u8> {
    [b"r/", &a[..]].concat()
}
pub fn k_id(prefix: &str, id: u64) -> Vec<u8> {
    [prefix.as_bytes(), &id.to_be_bytes()].concat()
}
fn k_name(name: &str) -> Vec<u8> {
    [b"n/", name.to_ascii_lowercase().as_bytes()].concat()
}
pub fn k_val(a: &Addr) -> Vec<u8> {
    [b"v/", &a[..]].concat()
}
/// Consensus address to owner. Never deleted, so a key can never be bonded twice.
pub fn k_cons(a: &Addr) -> Vec<u8> {
    [b"c/", &a[..]].concat()
}
fn k_queue(time: u64, tag: u8, id: u64) -> Vec<u8> {
    [&b"q/"[..], &time.to_be_bytes(), &[tag], &id.to_be_bytes()].concat()
}
fn k_pending(height: u64, id: u64) -> Vec<u8> {
    [&b"p/"[..], &height.to_be_bytes(), &id.to_be_bytes()].concat()
}
/// A player's undecided rolls, with the height that will decide each.
pub fn rolls(s: &impl Read, who: &Addr) -> Vec<(u64, Roll)> {
    let all = s.range(b"p/", b"p0").into_iter().map(|(k, v)| {
        let p: Pending = borsh::from_slice(&v).expect("corrupt chain state");
        (u64::from_be_bytes(k[2..10].try_into().unwrap()) + SETTLE_DELAY, p)
    });
    all.filter(|(_, p)| p.addr == *who).map(|(h, p)| (h, p.kind)).collect()
}
pub const K_META: &[u8] = b"meta";
pub const K_COUNCIL: &[u8] = b"council";
/// Blocks before new rules start. Only test realms have it; the others wait `UPGRADE_NOTICE`.
pub const K_NOTICE: &[u8] = b"notice";
/// Active validators for the next block.
pub const K_SET: &[u8] = b"set";
/// Active validators that signed the last block.
pub const K_PREV_SET: &[u8] = b"set-prev";

/// What a hero is worth in a fight, with everything worn.
pub fn hero_power(s: &impl Read, h: &Hero) -> u64 {
    armed(s, h, 0)
}
/// `sets` is added to the bonus for wearing one, in tenths of a percent.
fn armed(s: &impl Read, h: &Hero, sets: i64) -> u64 {
    let gear: Vec<Item> = h.gear.iter().flatten().filter_map(|id| s.get(k_id("i/", *id))).collect();
    let set = match set_bonus(&gear) {
        0 => 0,
        set => 10 * set as i64 + sets,
    };
    finely(h.power() + gear.iter().map(Item::power).sum::<u64>(), set)
}

pub fn team(s: &impl Read, a: &Account) -> Team {
    let (mut t, mut best, mut arms) = (Team::default(), 0, vec![]);
    let sets = a.boon(Boon::Sets);
    for h in a.party.iter().flatten().filter_map(|id| s.get::<Hero>(k_id("h/", *id))) {
        let weapon = h.info().weapon;
        let power = finely(armed(s, &h, sets), a.boon(Boon::Weapon(weapon)));
        t.power += power;
        best = best.max(power);
        arms.push(weapon);
        let (perk, pct) = h.perk();
        t.perks[perk as usize] += pct;
    }
    t.power = t.power + finely(best, a.boon(Boon::Champion)) - best;
    let full = arms.len() == PARTY;
    arms.sort();
    arms.dedup();
    let mut add = |perk: Perk, n: i64| {
        let p = &mut t.perks[perk as usize];
        *p = p.saturating_add_signed(n);
    };
    let kin = if full && arms.len() == 1 { a.boon(Boon::Kin) } else { 0 };
    add(Perk::Fortune, a.talent(Talent::CoinSense));
    add(Perk::Wisdom, a.talent(Talent::OldStories));
    add(Perk::Luck, a.talent(Talent::KeenEyes));
    // Heroes give half of this perk against bosses, a talent all of it.
    add(Perk::Slayer, 2 * a.talent(Talent::Giantslayer) + a.boon(Boon::Slayer) / 5);
    // This one can drop below zero.
    let whole = t.perks[Perk::Might as usize] as i64 + a.talent(Talent::Drill) + a.talent(Talent::Warlord);
    let might = 10 * whole + a.boon(Boon::Might) + arms.len() as i64 * a.boon(Boon::Variety) + kin;
    t.power = finely(t.power, might);
    t.perks[Perk::Might as usize] = might.max(0) as u64 / 10;
    t
}

pub fn hex(b: &[u8]) -> String {
    hex::encode(b)
}

pub fn asset(s: &impl Read, id: u64) -> Option<Asset> {
    let hero = || s.get(k_id("h/", id)).map(Asset::Hero);
    s.get(k_id("i/", id)).map(Asset::Item).or_else(hero).or_else(|| s.get(k_id("b/", id)).map(Asset::Crate))
}

pub fn team_boss_chance(t: &Team, stage: u32) -> u64 {
    match boss_chance(t.power, stage) {
        0 => 0,
        c => (c + t.perks[Perk::Slayer as usize] / 2).min(95),
    }
}

/// One block (or mempool) being executed on top of committed state.
pub struct Exec<'a, R: Read> {
    pub s: Overlay<'a, R>,
    pub meta: Meta,
    pub fees: u64,
    pub events: Vec<Event>,
    /// How many more proofs of work may be checked.
    pub work_left: u32,
    /// The validator set must be recomputed.
    dirty: bool,
    /// Validators who asked to sign in this very block, so they are there.
    arrived: Vec<Addr>,
}

impl<'a, R: Read> Exec<'a, R> {
    pub fn new(base: &'a R, meta: Meta) -> Self {
        Exec { s: Overlay::new(base), meta, fees: 0, events: vec![], work_left: u32::MAX, dirty: false, arrived: vec![] }
    }

    /// Continue from writes made earlier on the same base (the mempool's running state).
    pub fn resume(base: &'a R, meta: Meta, writes: Writes) -> Self {
        let mut e = Self::new(base, meta);
        e.s.writes = writes;
        e
    }

    fn id(&mut self) -> u64 {
        self.meta.next_id += 1;
        self.meta.next_id
    }
    fn acc(&self, a: &Addr) -> Res<Account> {
        self.s.get(k_acc(a)).ok_or("no such player")
    }
    fn save(&mut self, a: &Account) {
        self.s.put(k_acc(&a.addr), a);
    }
    fn item(&self, id: u64) -> Res<Item> {
        self.s.get(k_id("i/", id)).ok_or("no such item")
    }
    /// A hero this player owns.
    fn hero(&self, a: &Account, id: u64) -> Res<Hero> {
        self.s.get(k_id("h/", id)).filter(|h: &Hero| h.owner == Some(a.addr)).ok_or("that hero is not in your guild")
    }
    fn save_hero(&mut self, h: &Hero) {
        self.s.put(k_id("h/", h.id), h);
    }
    /// Take a hero off the roster, to be traded or consumed.
    fn dismiss(&mut self, a: &mut Account, id: u64) -> Res<Hero> {
        let h = self.hero(a, id)?;
        if h.bound {
            return Err("your first heroes never leave you");
        }
        if a.party.contains(&Some(id)) {
            return Err("that hero is in your party");
        }
        if h.worn() {
            return Err("take that hero's gear off first");
        }
        a.heroes.retain(|x| *x != id);
        Ok(h)
    }
    fn codex(&self, a: &Addr) -> Codex {
        self.s.get(k_codex(a)).unwrap_or_default()
    }
    /// Write down something this guild has seen for itself.
    fn note(&mut self, a: &Addr, write: impl FnOnce(&mut Codex)) {
        let mut c = self.codex(a);
        write(&mut c);
        self.s.put(k_codex(a), &c);
    }
    fn recruit(&mut self, a: &mut Account, mut h: Hero) -> Hero {
        self.note(&a.addr, |c| c.met(&h));
        (h.id, h.owner) = (self.id(), Some(a.addr));
        a.heroes.push(h.id);
        self.save_hero(&h);
        h
    }
    fn mint(&mut self, a: &mut Account, gold: u64) {
        let gold = gold.min(MAX_GOLD.saturating_sub(self.meta.supply));
        a.gold += gold;
        self.meta.supply += gold;
    }
    fn burn(&mut self, gold: u64) {
        self.meta.supply -= gold;
    }
    fn credit(&mut self, addr: &Addr, gold: u64) {
        let mut a = self.acc(addr).expect("credit to missing account");
        a.gold += gold;
        self.save(&a);
    }
    fn give(&mut self, addr: &Addr, id: u64) {
        let mut a = self.acc(addr).expect("item to missing account");
        match asset(&self.s, id).expect("missing item") {
            Asset::Item(mut i) => {
                i.owner = Some(*addr);
                a.bag.push(id);
                self.s.put(k_id("i/", id), &i);
            }
            Asset::Hero(mut h) => {
                h.owner = Some(*addr);
                a.heroes.push(id);
                self.save_hero(&h);
            }
            Asset::Crate(mut c) => {
                c.owner = Some(*addr);
                a.bag.push(id);
                self.s.put(k_id("b/", id), &c);
            }
        }
        self.save(&a);
    }
    /// Move items and heroes into escrow. Fails unless every one is there and free to go.
    fn escrow(&mut self, a: &mut Account, ids: &[u64]) -> Res {
        for id in ids {
            if a.heroes.contains(id) {
                let mut h = self.dismiss(a, *id)?;
                h.owner = None;
                self.save_hero(&h);
            } else {
                take(&mut a.bag, *id)?;
                match asset(&self.s, *id).ok_or("no such item")? {
                    Asset::Crate(c) => self.s.put(k_id("b/", *id), &Crate { owner: None, ..c }),
                    Asset::Item(i) => self.s.put(k_id("i/", *id), &Item { owner: None, ..i }),
                    Asset::Hero(_) => return Err("no such item"),
                }
            }
        }
        Ok(())
    }
    fn expire_at(&mut self, time: u64, what: Expiry) {
        let (tag, id) = match &what {
            Expiry::Auction(id) => (0, *id),
            Expiry::Offer(id) => (1, *id),
            Expiry::Unbond { .. } => (2, self.id()),
        };
        self.s.put(k_queue(time, tag, id), &what);
    }
    fn pending(&mut self, addr: Addr, kind: Roll) {
        let id = self.id();
        self.s.put(k_pending(self.meta.height, id), &Pending { id, addr, kind });
    }

    pub fn genesis(&mut self, g: &Genesis) -> Res {
        for f in &g.founders {
            let mut a = self.fresh(f.addr, &f.name)?;
            self.mint(&mut a, f.gold + f.stake);
            a.gold = f.gold;
            self.save(&a);
            self.s.put(
                k_val(&f.addr),
                &Validator {
                    owner: f.addr,
                    keys: f.keys,
                    stake: f.stake,
                    missed: 0,
                    jailed: false,
                    jailed_at: 0,
                    banned: false,
                    blocks: 0,
                    skips: vec![],
                    skipping: false,
                },
            );
            self.s.put(k_cons(&address(&f.keys.consensus)), &f.addr);
        }
        if g.name == TEST_REALM {
            self.s.put(K_NOTICE, &TEST_NOTICE);
        }
        let all: Vec<Addr> = g.founders.iter().map(|f| f.addr).collect();
        self.s.put(K_COUNCIL, &Council { open: g.open, invited: all.clone(), seats: all, ..Default::default() });
        self.dirty = true;
        self.close(None);
        Ok(())
    }

    /// Work that happens before any transaction. `beacon` must already be this block's.
    pub fn open(&mut self) {
        self.meta.rules = self.meta.rules_at(self.meta.height);
        self.meta.upgrade = self.meta.upgrade.filter(|(rules, _)| *rules > self.meta.rules);
        self.settle_rolls();
        self.settle_expired();
    }

    fn fresh(&mut self, addr: Addr, name: &str) -> Res<Account> {
        if !(3..=16).contains(&name.len()) || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return Err("names are 3-16 letters, digits or _");
        }
        if self.s.get_raw(&k_name(name)).is_some() {
            return Err("that name is taken");
        }
        if self.s.get_raw(&k_acc(&addr)).is_some() {
            return Err("already registered");
        }
        self.s.put(k_name(name), &addr);
        self.meta.players += 1;
        self.events.push(Event::Joined { who: addr });
        let mut a = Account { addr, name: name.into(), stage: 1, best: 1, hunt_from: self.meta.now(), ..Default::default() };
        for (i, kind) in STARTERS.into_iter().enumerate() {
            let h = self.recruit(&mut a, Hero { bound: true, ..Hero::new(kind, 0) });
            a.party[i] = Some(h.id);
        }
        a.hunt = team(&self.s, &a);
        (a.next, a.next_from) = (a.hunt, self.meta.now());
        Ok(a)
    }

    /// Apply a transaction atomically: on error nothing changes. `check_work` is false only when
    /// re-checking a transaction whose proof of work this node has already verified.
    pub fn tx(&mut self, tx: &Tx, check_work: bool) -> Res {
        self.s.undo.clear();
        let before = (self.meta.clone(), self.fees, self.dirty, self.events.len());
        let r = self.apply(tx, check_work);
        if r.is_err() {
            self.s.rollback();
            (self.meta, self.fees, self.dirty) = (before.0, before.1, before.2);
            self.events.truncate(before.3);
        }
        r
    }

    /// Always the last check, so nobody can make a node do this work for an otherwise bad transaction.
    fn check_work(&mut self, mut w: Work, nonce: u64) -> Res {
        self.work_left = self.work_left.checked_sub(1).ok_or("the network is busy, try again")?;
        if w.check(nonce) {
            Ok(())
        } else {
            Err("bad proof of work")
        }
    }
}

fn pay(a: &mut Account, gold: u64) -> Res {
    a.gold = a.gold.checked_sub(gold).ok_or("not enough gold")?;
    Ok(())
}

fn take(bag: &mut Vec<u64>, id: u64) -> Res {
    let i = bag.iter().position(|x| *x == id).ok_or("that item is not in your bag")?;
    bag.remove(i);
    Ok(())
}
