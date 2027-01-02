//! Who signs: seats, votes, attendance and punishment.
use super::*;

impl<R: Read> Exec<'_, R> {
    /// Work that happens after all transactions.
    pub fn close(&mut self, proposer: Option<Addr>) {
        let fees = std::mem::take(&mut self.fees);
        let paid = proposer.and_then(|o| Some((self.acc(&o).ok()?, self.s.get::<Validator>(k_val(&o))?)));
        if let Some((mut a, mut v)) = paid {
            a.gold += fees;
            self.mint(&mut a, PROPOSER_REWARD);
            self.save(&a);
            v.blocks += 1;
            self.s.put(k_val(&v.owner), &v);
        } else {
            self.burn(fees);
        }
        let current: Option<Vec<Active>> = self.s.get(K_SET);
        if self.dirty {
            let mut able: Vec<Validator> = self.s.prefix(b"v/");
            let c = self.council();
            able.retain(|v| !v.banned && v.stake >= MIN_STAKE && (c.open || c.invited.contains(&v.owner)));
            // One signer fewer must not leave the rest waiting for someone who is already away.
            if current.iter().flatten().any(|c| able.iter().all(|v| v.owner != c.owner)) {
                for v in able.iter_mut().filter(|v| v.missed >= GONE_AFTER && !v.jailed) {
                    (v.jailed, v.jailed_at) = (true, self.meta.height);
                    self.s.put(k_val(&v.owner), v);
                }
            }
            let open = c.open;
            if !open {
                able = self.seat(c, able);
            }
            let mut set: Vec<Active> = able
                .into_iter()
                .filter(|v| !v.jailed)
                .map(|v| Active { owner: v.owner, keys: v.keys, power: if open { v.stake } else { 1 } })
                .collect();
            set.sort_by_key(|v| (std::cmp::Reverse(v.power), v.owner));
            set.truncate(MAX_VALIDATORS);
            // An empty set could never produce another block, so the last one standing stays.
            if !set.is_empty() {
                self.s.put(K_SET, &set);
            }
            self.dirty = false;
        }
        if let Some(c) = current {
            self.s.put(K_PREV_SET, &c);
        }
        self.s.put(K_META, &self.meta.clone());
    }

    pub(super) fn council(&self) -> Council {
        self.s.get(K_COUNCIL).expect("corrupt chain state")
    }

    /// Give invited players their seats, and return those of `able` who hold one.
    pub(super) fn seat(&mut self, mut c: Council, mut able: Vec<Validator>) -> Vec<Validator> {
        let here = |v: &&Validator| !v.jailed;
        // Newcomers must have their game running, or four seats with two empty would stop the realm.
        let now = self.meta.now();
        able.retain(|v| {
            c.seats.contains(&v.owner)
                || self.arrived.contains(&v.owner)
                || self.acc(&v.owner).is_ok_and(|a| now < a.hunt_from + HERE_SECONDS)
        });
        let enough = able.iter().filter(here).count() >= MIN_SEATS;
        // Anyone invited beats a caught cheat signing alone. They must be here now, or the chain would wait
        // for them forever. Unstaking is no reason to lose the realm.
        let lost = c.seats.iter().all(|a| self.s.get::<Validator>(k_val(a)).is_none_or(|v| v.jailed || v.banned));
        able.retain(|v| c.seats.contains(&v.owner) || (!v.jailed && (enough || (lost && self.arrived.contains(&v.owner)))));
        // As with the active set, the last ones standing stay.
        if able.iter().any(|v| !v.jailed) {
            c.seats = able.iter().map(|v| v.owner).collect();
            c.tidy();
            self.s.put(K_COUNCIL, &c);
        }
        able
    }

    pub(super) fn vote(&mut self, me: Addr, motion: Motion, yes: bool) -> Res {
        let mut c = self.council();
        if c.open {
            return Err("staking is open to everyone now");
        }
        let now = self.meta.height;
        let mut here = c.seats.clone();
        here.retain(|a| self.s.get::<Validator>(k_val(a)).is_some_and(|v| !v.jailed || now < v.jailed_at + SEAT_LAPSE));
        if !here.is_empty() && here != c.seats {
            c.seats = here;
            c.tidy();
            self.dirty = true;
        }
        if !c.seats.contains(&me) {
            return Err("only seated signers can vote");
        }
        let at = c.ballots.iter().position(|b| b.motion == motion);
        if !yes {
            let b = &mut c.ballots[at.ok_or("nobody proposed that")?];
            b.yes.retain(|a| *a != me);
            c.tidy();
            self.s.put(K_COUNCIL, &c);
            return Ok(());
        }
        match motion {
            Motion::Admit(who) => {
                self.acc(&who)?;
                if who == me {
                    return Err("you cannot invite yourself");
                }
                if c.invited.contains(&who) {
                    return Err("already invited");
                }
                if c.invited.len() >= MAX_VALIDATORS {
                    return Err("there is no room for another signer");
                }
            }
            Motion::Upgrade(rules) if self.meta.upgrade.is_some() || rules != self.meta.rules + 1 => {
                return Err("those are not the next rules");
            }
            Motion::Remove(who) if !c.invited.contains(&who) => return Err("not a signer"),
            _ => {}
        }
        let at = at.unwrap_or_else(|| {
            c.ballots.push(Ballot { motion, yes: vec![] });
            c.ballots.len() - 1
        });
        if !c.ballots[at].yes.contains(&me) {
            if c.ballots.iter().filter(|b| b.yes.contains(&me)).count() >= MAX_MOTIONS {
                return Err("take back one of your other votes first");
            }
            c.ballots[at].yes.push(me);
        }
        if 3 * c.ballots[at].yes.len() > 2 * c.seats.len() {
            let agreed = c.ballots.remove(at).yes;
            self.events.push(match motion {
                Motion::Admit(who) => {
                    c.invited.push(who);
                    Event::Admitted { who }
                }
                Motion::Remove(who) => {
                    c.expel(&who)?;
                    Event::Removed { who }
                }
                Motion::Upgrade(rules) => {
                    let from = now + self.s.get(K_NOTICE).unwrap_or(UPGRADE_NOTICE);
                    self.meta.upgrade = Some((rules, from));
                    Event::Upgrading { rules, from }
                }
                Motion::Open => {
                    // Whoever did not vote may be gone, and by stake they could outweigh everyone here and
                    // stop the chain. They come back by asking.
                    for mut v in self.s.prefix::<Validator>(b"v/") {
                        if !v.jailed && (v.missed >= GONE_AFTER || !agreed.contains(&v.owner)) {
                            (v.jailed, v.jailed_at) = (true, now);
                            self.s.put(k_val(&v.owner), &v);
                        }
                    }
                    c = Council { open: true, ..Default::default() };
                    Event::Opened
                }
            });
            self.dirty = true;
        }
        self.s.put(K_COUNCIL, &c);
        Ok(())
    }

    /// Record who signed the previous block; jail validators that have gone dark so the rest
    /// can keep reaching two thirds.
    pub fn attendance(&mut self, signers: &[Addr]) {
        for m in self.s.get::<Vec<Active>>(K_PREV_SET).unwrap_or_default() {
            let Some(mut v) = self.s.get::<Validator>(k_val(&m.owner)).filter(|v| v.keys == m.keys) else { continue };
            let signed = signers.contains(&address(&m.keys.consensus));
            let missed = if signed { 0 } else { v.missed + 1 };
            if missed == v.missed && !(signed && v.skipping) {
                continue;
            }
            (v.missed, v.skipping) = (missed, v.skipping && !signed);
            if missed >= JAIL_AFTER && !v.jailed {
                (v.jailed, v.jailed_at) = (true, self.meta.height);
                self.dirty = true;
                self.events.push(Event::Jailed { who: v.owner });
            }
            self.s.put(k_val(&m.owner), &v);
        }
    }

    /// This signer let a turn pass. Too many separate times, and only the others can bring them back.
    pub fn skipped(&mut self, who: &Addr) {
        let Some(mut v) = self.s.get::<Validator>(k_val(who)).filter(|v| !v.skipping) else { return };
        let now = self.meta.height;
        v.skipping = true;
        v.skips.retain(|h| now < h + SKIP_WINDOW);
        v.skips.push(now);
        let mut c = self.council();
        // Knocking honest signers off the network must not leave the vote to a few, so at most one seat goes
        // each day, and never one of the last four who are here.
        // shortcut: a realm of four signers, or with open staking, only records skips. Lift when luck is shared.
        let rest = self.s.get::<Vec<Active>>(K_SET).unwrap_or_default().into_iter().filter(|a| a.owner != *who);
        let rest = rest.filter(|a| self.s.get::<Validator>(k_val(&a.owner)).is_some_and(|v| !v.jailed && v.missed < GONE_AFTER)).count();
        let calm = c.turned_out.is_none_or(|h| now >= h + SKIP_WINDOW);
        if v.skips.len() > MAX_SKIPS && !c.open && calm && rest >= MIN_SEATS && c.expel(who).is_ok() {
            c.turned_out = Some(now);
            self.s.put(K_COUNCIL, &c);
            v.skips.clear();
            self.dirty = true;
            self.events.push(Event::Skipped { who: *who });
        }
        self.s.put(k_val(who), &v);
    }

    /// Punish proven double-signing: burn half of everything staked, including what is on its way out.
    pub fn slash(&mut self, consensus: &Addr) -> Res {
        let owner: Addr = self.s.get(k_cons(consensus)).ok_or("unknown validator")?;
        let mut v: Validator = self.s.get(k_val(&owner)).ok_or("unknown validator")?;
        if address(&v.keys.consensus) != *consensus {
            return Err("keys already replaced");
        }
        if v.banned {
            return Err("already punished");
        }
        let mut cut = v.stake * SLASH_PCT / 100;
        v.stake -= cut;
        v.banned = true;
        self.s.put(k_val(&owner), &v);
        for (k, raw) in self.s.range(b"q/", b"q0") {
            if let Expiry::Unbond { owner: o, gold } = borsh::from_slice(&raw).expect("corrupt chain state") {
                if o == owner {
                    let part = gold * SLASH_PCT / 100;
                    cut += part;
                    self.s.put(k, &Expiry::Unbond { owner, gold: gold - part });
                }
            }
        }
        self.burn(cut);
        // Coming back with fresh keys takes a new vote.
        let mut c = self.council();
        if !c.open {
            if c.expel(&owner).is_err() {
                c.invited.retain(|a| *a != owner);
            }
            self.s.put(K_COUNCIL, &c);
        }
        self.dirty = true;
        self.events.push(Event::Slashed { who: owner, gold: cut });
        Ok(())
    }

    pub(super) fn bond(&mut self, a: &mut Account, gold: u64, keys: &ValidatorKeys, proof: &[u8; 64]) -> Res {
        let c = self.council();
        if !c.open && !c.invited.contains(&a.addr) {
            return Err("signing is by invitation");
        }
        let old: Option<Validator> = self.s.get(k_val(&a.addr));
        pay(a, gold)?;
        let v = match old {
            Some(mut v) if v.keys == *keys && !v.banned => {
                v.stake += gold;
                v
            }
            Some(v) if v.stake > 0 => return Err("unstake your old keys first"),
            _ => {
                if gold < MIN_STAKE {
                    return Err("stake is below the minimum");
                }
                let ok = PublicKey::from_bytes(keys.consensus)
                    .is_ok_and(|k| k.verify(&bond_message(&self.meta.chain, &a.addr, keys), &Signature::from_bytes(*proof)).is_ok());
                if !ok || schnorrkel::PublicKey::from_bytes(&keys.vrf).is_err() {
                    return Err("bad validator keys");
                }
                let cons = k_cons(&address(&keys.consensus));
                if self.s.get_raw(&cons).is_some() {
                    return Err("those validator keys were already used");
                }
                // Slashing finds an owner through their current keys, so old keys must stay
                // on record for as long as their stake can still be punished.
                let leaving = self.s.prefix::<Expiry>(b"q/");
                if leaving.iter().any(|e| matches!(e, Expiry::Unbond { owner, .. } if *owner == a.addr)) {
                    return Err("wait until your old stake is paid out");
                }
                self.s.put(cons, &a.addr);
                Validator {
                    owner: a.addr,
                    keys: *keys,
                    stake: gold,
                    missed: 0,
                    jailed: false,
                    jailed_at: 0,
                    banned: false,
                    blocks: 0,
                    skips: vec![],
                    skipping: false,
                }
            }
        };
        if v.stake < MIN_STAKE {
            return Err("stake is below the minimum");
        }
        self.s.put(k_val(&a.addr), &v);
        self.dirty = true;
        self.arrived.push(a.addr);
        Ok(())
    }
}
