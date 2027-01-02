//! What each address answers with, read from one moment of the ledger.
use eyre::{eyre, Result};
use serde_json::{json, Value};

use super::{View, HISTORY_BLOCKS, HISTORY_BYTES, MAX_PAGE};
use crate::chain::{now_ms, Tip};
use crate::exec::*;
use crate::rules::*;
use crate::state::*;
use crate::types::*;

impl View {
    pub(super) fn status(&self) -> Result<Value> {
        let m = &self.meta;
        Ok(json!({
            "realm": self.realm, "network": hex(&m.chain), "version": env!("CARGO_PKG_VERSION"),
            "height": m.height, "time": m.time_ms, "root": hex(&self.root),
            // As in `Node::synced`.
            "synced": !self.fault && now_ms().saturating_sub(m.time_ms) < 30_000,
            "fault": self.fault, "peers": self.peers, "waiting": self.waiting,
            "rules": m.rules, "players": m.players, "supply": m.supply,
            "first_block": self.blocks.first()?, "archive": self.archive,
        }))
    }

    pub(super) fn tip(&self, height: u64) -> Result<Option<Tip>> {
        Ok(self.blocks.raw(height)?.map(|b| borsh::from_slice(&b)).transpose()?)
    }

    pub(super) fn latest(&self, before: Option<u64>, n: usize) -> Result<Value> {
        let top = before.map_or(self.meta.height, |b| b.saturating_sub(1).min(self.meta.height));
        let first = self.blocks.first()?.unwrap_or(1).max(1);
        let mut blocks = vec![];
        for h in (first..=top).rev().take(n) {
            if let Some(t) = self.tip(h)? {
                blocks.push(self.summary(&t));
            }
        }
        let next = top.checked_sub(n as u64).filter(|h| *h >= first).map(|h| h + 1);
        Ok(json!({ "blocks": blocks, "before": next, "first_block": first }))
    }

    pub(super) fn summary(&self, t: &Tip) -> Value {
        let b = &t.block.block;
        let proposer: Option<Addr> = self.state.get(k_cons(&b.proposer.0));
        json!({
            "height": b.height, "time": b.time_ms, "id": hex(&b.id().0), "round": b.round,
            "proposer": proposer.map(|a| self.who(&a)), "actions": b.txs.len(), "signatures": t.commit.sigs.len(),
        })
    }

    pub(super) fn block(&self, height: u64, from: u64) -> Result<Value> {
        let Some(t) = self.tip(height)? else { return Ok(Value::Null) };
        let b = &t.block.block;
        let mut v = self.summary(&t);
        let from = from.min(b.txs.len() as u64) as usize;
        let until = (from + MAX_PAGE as usize).min(b.txs.len());
        v["previous"] = json!(hex(&b.prev));
        v["root"] = json!(hex(&b.root));
        v["evidence"] = json!(b.evidence.len());
        v["list"] = b.txs[from..until].iter().map(|t| self.tx(t)).collect();
        v["next"] = json!((until < b.txs.len()).then_some(until));
        Ok(v)
    }

    pub(super) fn player(&self, a: &Account) -> Value {
        let team = team(&self.state, a);
        let codex: Codex = self.state.get(k_codex(&a.addr)).unwrap_or_default();
        let run: Run = self.state.get(k_run(&a.addr)).unwrap_or_default();
        json!({
            "address": hex(&a.addr), "name": a.name, "gold": a.gold, "xp": a.xp, "level": guild_level(a.xp),
            "stage": a.stage, "best": a.best, "kills": a.kills, "claims": a.claims, "actions": a.nonce,
            "talents": (0..ALL_TALENTS).filter(|t| a.talents[*t] > 0)
                .filter_map(|t| title(t).map(|(name, of)| json!({ "talent": name, "rank": a.talents[t], "of": of }))).collect::<Value>(),
            "points": codex.points(a, self.meta.rules), "monsters": codex.all_stars(a.best),
            "met": codex.heroes_met(), "designs": codex.designs_found(),
            "tickets": a.has(TICKET), "keys": run.keys(), "run": run.won.len(),
            "shards": THEME_NAMES.iter().zip(0..).map(|(n, g)| json!({ "realm": n, "count": a.has(g) })).collect::<Value>(),
            "goods": a.goods.iter().filter(|(g, _)| **g >= MATERIAL).map(|(g, n)| json!({ "good": good_name(*g), "count": n })).collect::<Value>(),
            "power": team.power, "party": a.party.iter().flatten().map(|id| self.asset(*id)).collect::<Value>(),
            "heroes": a.heroes.len(), "items": a.bag.len(),
            "stake": self.state.get::<Validator>(k_val(&a.addr)).map(|v| v.stake),
        })
    }

    pub(super) fn owned(&self, ids: &[u64], from: u64) -> Value {
        let from = from.min(ids.len() as u64) as usize;
        let until = (from + MAX_PAGE as usize).min(ids.len());
        let list: Value = ids[from..until].iter().map(|id| self.asset(*id)).collect();
        json!({ "list": list, "total": ids.len(), "next": (until < ids.len()).then_some(until) })
    }

    /// What a player signed, was sent or was offered, newest first. The ledger has no index for this, so each
    /// request looks through a limited stretch of blocks and says where to go on.
    pub(super) fn history(&self, who: &Addr, before: Option<u64>) -> Result<Value> {
        let first = self.blocks.first()?.unwrap_or(1).max(1);
        let mut at = before.unwrap_or(u64::MAX).min(self.meta.height + 1);
        let (mut list, mut bytes, floor) = (vec![], 0, at.saturating_sub(HISTORY_BLOCKS).max(first));
        while at > floor && bytes < HISTORY_BYTES && list.len() < MAX_PAGE as usize {
            at -= 1;
            let Some(raw) = self.blocks.raw(at)? else { continue };
            bytes += raw.len();
            let t: Tip = borsh::from_slice(&raw)?;
            let mine = |t: &&Tx| {
                let to = match &t.action {
                    Action::Send { to, .. } => Some(to),
                    Action::Offer { to, .. } => to.as_ref(),
                    _ => None,
                };
                t.from() == *who || to == Some(who)
            };
            for tx in t.block.block.txs.iter().filter(mine).rev() {
                let mut v = self.tx(tx);
                v["height"] = json!(at);
                v["time"] = json!(t.block.block.time_ms);
                list.push(v);
            }
        }
        Ok(json!({ "list": list, "searched_to": at, "before": (at > first).then_some(at), "first_block": first }))
    }

    pub(super) fn signers(&self) -> Value {
        let c: Council = self.state.get(K_COUNCIL).unwrap_or_default();
        let set: Vec<Active> = self.state.get(K_SET).unwrap_or_default();
        let total: u64 = set.iter().map(|v| v.power).sum();
        let mut all: Vec<Addr> = set.iter().map(|v| v.owner).collect();
        for a in c.seats.iter().chain(&c.invited) {
            if !all.contains(a) {
                all.push(*a);
            }
        }
        let signers = all.iter().map(|a| {
            let v: Option<Validator> = self.state.get(k_val(a));
            json!({
                "player": self.who(a), "votes": set.iter().find(|s| s.owner == *a).map(|s| s.power),
                "seated": c.seats.contains(a), "stake": v.as_ref().map(|v| v.stake), "missed": v.as_ref().map(|v| v.missed),
                "resting": v.as_ref().is_some_and(|v| v.jailed), "banned": v.as_ref().is_some_and(|v| v.banned),
                "blocks": v.as_ref().map(|v| v.blocks),
            })
        });
        let motions = c.ballots.iter().map(|b| {
            let mut v = self.motion(&b.motion);
            v["agreed"] = b.yes.iter().map(|a| self.who(a)).collect();
            v
        });
        json!({
            "open": c.open, "seats": c.seats.len(), "total_votes": total,
            "signers": signers.collect::<Value>(), "motions": motions.collect::<Value>(),
        })
    }

    pub(super) fn list<T: borsh::BorshDeserialize>(
        &self,
        prefix: &str,
        after: Option<u64>,
        n: usize,
        id: impl Fn(&T) -> u64,
        show: impl Fn(&T) -> Value,
    ) -> Result<Value> {
        let start = after.map_or(prefix.as_bytes().to_vec(), |id| k_id(prefix, id));
        let mut found = self.state.page(Some(&start), n + 1)?;
        found.retain(|(k, _)| k.starts_with(prefix.as_bytes()));
        let more = found.len() > n;
        found.truncate(n);
        let all: Vec<T> = found.iter().map(|(_, v)| borsh::from_slice(v)).collect::<Result<_, _>>().map_err(|e| eyre!(e))?;
        Ok(json!({ "list": all.iter().map(show).collect::<Value>(), "after": all.last().filter(|_| more).map(id) }))
    }
}
