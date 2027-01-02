//! Players, items, listings and actions as JSON.
use serde_json::{json, Value};

use super::View;
use crate::exec::*;
use crate::rules::*;
use crate::state::*;
use crate::types::*;

impl View {
    pub(super) fn who(&self, a: &Addr) -> Value {
        json!({ "address": hex(a), "name": self.state.get::<Account>(k_acc(a)).map(|a| a.name) })
    }

    pub(super) fn find(&self, who: &str) -> Option<Account> {
        let named = || self.state.get::<Addr>([b"n/", who.to_ascii_lowercase().as_bytes()].concat());
        let addr = hex::decode(who).ok().and_then(|b| b.try_into().ok()).or_else(named)?;
        self.state.get(k_acc(&addr))
    }

    pub(super) fn motion(&self, m: &Motion) -> Value {
        match m {
            Motion::Admit(a) => json!({ "motion": "Invite", "player": self.who(a) }),
            Motion::Remove(a) => json!({ "motion": "Remove", "player": self.who(a) }),
            Motion::Upgrade(rules) => json!({ "motion": format!("Move to rules {rules}") }),
            Motion::Open => json!({ "motion": "Open staking to everyone" }),
        }
    }

    pub(super) fn auction(&self, a: &Auction) -> Value {
        json!({
            "id": a.id, "asset": self.asset(a.asset), "seller": self.who(&a.seller), "start": a.min,
            "buyout": (a.buyout > 0).then_some(a.buyout), "bid": a.bidder.map(|_| a.bid),
            "bidder": a.bidder.map(|b| self.who(&b)), "ends": a.end * 1000,
        })
    }

    pub(super) fn offer(&self, o: &Offer) -> Value {
        let all = |ids: &[u64]| ids.iter().map(|id| self.asset(*id)).collect::<Value>();
        json!({
            "id": o.id, "from": self.who(&o.from), "to": o.to.map(|a| self.who(&a)), "give": all(&o.give),
            "give_gold": o.give_gold, "want": all(&o.want), "want_gold": o.want_gold, "ends": o.end * 1000,
        })
    }

    /// An item or a hero. One that was sold, melted or consumed since has only its number left.
    pub(super) fn asset(&self, id: u64) -> Value {
        match asset(&self.state, id) {
            None => json!({ "id": id, "gone": true }),
            Some(Asset::Item(i)) => json!({
                "id": id, "item": i.name(), "type": TYPE_NAMES[i.kind as usize], "rarity": i.rarity, "realm": i.realm(),
                "level": i.level, "plus": i.plus, "power": i.power(),
            }),
            Some(Asset::Crate(c)) => {
                json!({ "id": id, "good": good_name(c.good), "number": c.good, "rarity": good_rarity(c.good), "count": c.count })
            }
            Some(Asset::Hero(h)) => {
                let gear = h.gear.iter().flatten().map(|id| self.asset(*id)).collect::<Value>();
                json!({
                    "id": id, "hero": h.info().name, "rank": RANK_NAMES[h.rank as usize], "level": h.level(),
                    "power": hero_power(&self.state, &h), "bound": h.bound, "gear": gear,
                })
            }
        }
    }

    /// Signatures, public keys and proofs are left out: a reader cannot check them without the whole block anyway.
    pub(super) fn tx(&self, t: &Tx) -> Value {
        let all = |ids: &[u64]| ids.iter().map(|id| self.asset(*id)).collect::<Value>();
        let (kind, details) = match &t.action {
            Action::Register { name, .. } => ("Join the realm", json!({ "name": name })),
            Action::Claim { secs, .. } => ("Claim hunting", json!({ "seconds": secs })),
            Action::Stage(s) => ("Change stage", json!({ "stage": s })),
            Action::Boss => ("Challenge a boss", json!({})),
            Action::Party(p) => ("Choose the party", json!({ "heroes": all(&p.iter().flatten().copied().collect::<Vec<_>>()) })),
            Action::Equip { hero, item } => ("Equip", json!({ "hero": self.asset(*hero), "item": self.asset(*item) })),
            Action::Unequip { hero, slot } => ("Unequip", json!({ "hero": self.asset(*hero), "slot": SLOT_NAMES.get(*slot as usize) })),
            Action::Summon(n) => ("Summon", json!({ "count": n })),
            Action::Ascend { hero, food } => ("Ascend a hero", json!({ "hero": self.asset(*hero), "consumed": all(food) })),
            Action::Sacrifice { hero, food } => ("Sacrifice heroes", json!({ "hero": self.asset(*hero), "count": food.len() })),
            Action::Forge(ids) => ("Forge", json!({ "melted": all(ids) })),
            Action::Craft { kind, theme, tier } => (
                "Craft",
                json!({
                    "type": TYPE_NAMES.get(*kind as usize), "realm": THEME_NAMES.get(*theme as usize), "tier": *tier as u64 + 1,
                }),
            ),
            Action::Upgrade(id) => ("Upgrade", json!({ "item": self.asset(*id) })),
            Action::Salvage(ids) => ("Salvage", json!({ "count": ids.len() })),
            Action::Sell(ids) => ("Sell to the vendor", json!({ "count": ids.len() })),
            Action::Send { to, gold } => ("Send gold", json!({ "to": self.who(to), "gold": gold })),
            Action::Offer { to, give, give_gold, want, want_gold } => (
                "Offer a trade",
                json!({
                    "to": to.map(|a| self.who(&a)), "gives": all(give), "gives_gold": give_gold, "wants": all(want), "wants_gold": want_gold,
                }),
            ),
            Action::Accept(id) => ("Accept a trade", json!({ "offer": id })),
            Action::Withdraw(id) => ("Withdraw a trade", json!({ "offer": id })),
            Action::Auction { asset, min, buyout, secs } => {
                ("Start an auction", json!({ "asset": self.asset(*asset), "start": min, "buyout": buyout, "seconds": secs }))
            }
            Action::Bid { auction, gold } => ("Bid", json!({ "auction": auction, "gold": gold })),
            Action::Unlist(id) => ("Cancel an auction", json!({ "auction": id })),
            Action::Bond { gold, .. } => ("Stake", json!({ "gold": gold })),
            Action::Unbond(gold) => ("Unstake", json!({ "gold": gold })),
            Action::Unjail => ("Return to signing", json!({})),
            Action::Brew { good, count } => ("Brew", json!({ "good": good_name(*good), "count": count })),
            Action::Use { good, on } => ("Use", json!({ "good": good_name(*good), "on": (*on > 0).then(|| self.asset(*on)) })),
            Action::Pack { good, count } => ("Pack a crate", json!({ "good": good_name(*good), "count": count })),
            Action::Unpack(id) => ("Open a crate", json!({ "crate": id })),
            Action::Learn(t) => ("Learn a talent", json!({ "talent": title(*t as usize).map(|t| t.0) })),
            Action::Forget => ("Forget all talents", json!({})),
            Action::Run(RunStep::Start) => ("Start a boss run", json!({})),
            Action::Run(RunStep::Fight) => ("Fight on a boss run", json!({})),
            Action::Run(RunStep::Take) => ("Take the loot of a boss run", json!({})),
            Action::Vote { motion, yes } => (if *yes { "Agree to a motion" } else { "Take back a vote" }, self.motion(motion)),
        };
        json!({ "id": hex(&t.id()), "from": self.who(&t.from()), "action": kind, "details": details })
    }
}
