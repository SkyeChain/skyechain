//! What each kind of transaction does.
use super::*;

impl<R: Read> Exec<'_, R> {
    pub(super) fn apply(&mut self, tx: &Tx, check_work: bool) -> Res {
        let me = tx.from();
        let now = self.meta.now();
        if let Action::Register { name, work } = &tx.action {
            if tx.nonce != 0 {
                return Err("bad nonce");
            }
            let mut a = self.fresh(me, name)?;
            if check_work {
                self.check_work(Work::register(&self.meta.chain, &me), *work)?;
            }
            a.nonce = 1;
            self.mint(&mut a, START_GOLD);
            self.save(&a);
            return Ok(());
        }

        let mut a = self.acc(&me)?;
        if tx.nonce != a.nonce {
            return Err("bad nonce");
        }
        a.nonce += 1;
        if !matches!(tx.action, Action::Claim { .. }) {
            pay(&mut a, TX_FEE)?;
            self.fees += TX_FEE;
        }

        match &tx.action {
            Action::Register { .. } => unreachable!(),
            Action::Claim { secs, work } => {
                // Someone waiting for a seat has shown they are here.
                let c = self.council();
                self.dirty |= !c.open && c.invited.contains(&me) && !c.seats.contains(&me);
                a.hunt_from = a.hunt_from.max(now.saturating_sub(a.max_hunt()));
                if !(MIN_HUNT..=a.max_hunt()).contains(secs) || a.hunt_from + secs > now {
                    return Err("too early to claim");
                }
                if check_work {
                    self.check_work(Work::hunt(&self.meta.chain, &me, a.claims, *secs), *work)?;
                }
                let least = team(&self.s, &a).weakest(&a.hunt);
                let perk = |p: Perk| 100 + least.perks[p as usize];
                let stronger = a.boon(Boon::Tonics);
                let tonics = a.sip(*secs).map(|pct| more(pct, stronger));
                let n = kills(*secs, least.power * (100 + tonics[0]) / 100, a.stage);
                let gold = n * gold_per_kill(a.stage) * (perk(Perk::Fortune) + tonics[1]) / 100;
                let xp = n * xp_per_kill(a.stage) * (perk(Perk::Wisdom) + tonics[2]) / 100;
                let (lucky, theme) = (n * (perk(Perk::Luck) + tonics[3]) / 100, theme_of(a.stage));
                let shards = more(shards(n), a.talent(Talent::CarefulHands));
                let noted = more(n, a.talent(Talent::FieldNotes));
                self.note(&me, |c| c.hunted(realm_of(a.stage), noted));
                self.find_keys(&me, *secs);
                a.hunt_from += secs;
                a.claims += 1;
                a.kills += n;
                a.xp += xp;
                a.gain(theme as u8, shards);
                for id in a.party.iter().flatten() {
                    let mut h = self.hero(&a, *id)?;
                    h.xp += xp;
                    self.save_hero(&h);
                }
                // Only time after `next_from` was hunted by the party `next` saw; until claims get
                // that far, the old weakness still counts.
                if a.hunt_from >= a.next_from {
                    a.hunt = a.next;
                    (a.next, a.next_from) = (team(&self.s, &a), self.meta.now());
                }
                self.mint(&mut a, gold);
                self.pending(me, Roll::Loot { kills: lucky, stage: a.stage });
                self.events.push(Event::Hunt { who: me, kills: n, gold, xp, shards, theme: theme as u8 });
            }
            Action::Stage(s) => {
                if *s < 1 || *s > a.best {
                    return Err("stage is locked");
                }
                a.stage = *s;
            }
            Action::Boss => {
                if a.best >= MAX_STAGE {
                    return Err("every boss is defeated");
                }
                if now < a.boss_at + a.boss_rest() {
                    return Err("the party is still resting");
                }
                a.boss_at = now;
                let chance = match team_boss_chance(&team(&self.s, &a), a.best) {
                    0 => 0,
                    c => (c + std::mem::take(&mut a.draught)).min(95),
                };
                self.pending(me, Roll::Boss { stage: a.best, chance });
            }
            Action::Party(party) => {
                let ids: Vec<u64> = party.iter().flatten().copied().collect();
                if ids.is_empty() || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id) || !a.heroes.contains(id)) {
                    return Err("choose one to four of your heroes");
                }
                a.party = *party;
            }
            Action::Equip { hero, item } => {
                let mut h = self.hero(&a, *hero)?;
                take(&mut a.bag, *item)?;
                let kind = self.item(*item)?.kind;
                let slot = gear_slot(kind);
                if slot == 0 && kind != h.info().weapon {
                    return Err("that hero cannot wield this weapon");
                }
                if let Some(old) = h.gear[slot].replace(*item) {
                    a.bag.push(old);
                }
                self.save_hero(&h);
            }
            Action::Unequip { hero, slot } => {
                let mut h = self.hero(&a, *hero)?;
                let id = h.gear.get_mut(*slot as usize).and_then(Option::take).ok_or("nothing equipped there")?;
                a.bag.push(id);
                self.save_hero(&h);
            }
            Action::Summon(n) => {
                if *n == 0 || *n > MAX_SUMMON {
                    return Err("summon one to ten heroes");
                }
                self.room(&a, *n as usize)?;
                let free = a.has(TICKET).min(*n as u64);
                let gold = (*n as u64 - free) * a.summon_cost();
                a.spend(TICKET, free)?;
                pay(&mut a, gold)?;
                self.burn(gold);
                self.pending(me, Roll::Summon { n: *n, floor: a.summon_floor() });
            }
            Action::Ascend { hero, food } => {
                let mut h = self.hero(&a, *hero)?;
                if h.rank as usize + 1 >= RANKS {
                    return Err("that hero has reached the highest rank");
                }
                let mut kin = false;
                for id in food {
                    let f = if id == hero { return Err("a hero cannot consume itself") } else { self.dismiss(&mut a, *id)? };
                    if f.rank != h.rank {
                        return Err("all three heroes must share a rank");
                    }
                    kin |= f.info().weapon == h.info().weapon;
                    h.xp += f.xp;
                    self.s.del(k_id("h/", *id));
                }
                if ascend_needs_kin(h.rank) && !kin {
                    return Err("from rank A, one of them must wield the same weapon");
                }
                let fee = a.ascend_fee(h.rank);
                pay(&mut a, fee)?;
                self.burn(fee);
                h.rank += 1;
                self.save_hero(&h);
                self.events.push(Event::Ascended { who: me, hero: h });
            }
            Action::Sacrifice { hero, food } => {
                let mut h = self.hero(&a, *hero)?;
                if food.is_empty() || food.len() > a.roster_size() || food.contains(hero) {
                    return Err("choose other heroes to sacrifice");
                }
                for id in food {
                    let f = self.dismiss(&mut a, *id)?;
                    h.xp += a.soul_xp(&f);
                    self.s.del(k_id("h/", *id));
                }
                self.save_hero(&h);
            }
            Action::Forge(ids) => {
                let mut parts = [(0, 0); 3];
                let (mut levels, mut rarity) = (0, None);
                for (i, id) in ids.iter().enumerate() {
                    take(&mut a.bag, *id)?;
                    let it = self.item(*id)?;
                    if *rarity.get_or_insert(it.rarity) != it.rarity {
                        return Err("all three must share a rarity");
                    }
                    parts[i] = (it.kind, it.theme);
                    levels += it.level;
                    self.s.del(k_id("i/", *id));
                }
                let rarity = rarity.unwrap();
                if rarity as usize + 1 >= RARITIES {
                    return Err("mythic items cannot be forged further");
                }
                let fee = a.forge_fee(rarity);
                pay(&mut a, fee)?;
                self.burn(fee);
                self.pending(me, Roll::Forge { rarity: rarity + 1, parts, level: levels.div_ceil(3) });
            }
            Action::Craft { kind, theme, tier } => {
                let (Some((shards, gold)), true) = (a.craft_cost(*tier), (*kind as usize) < TYPES && (*theme as usize) < THEMES) else {
                    return Err("no such recipe");
                };
                a.spend(*theme, shards)?;
                if let Some((good, n)) = craft_extra(*tier, *theme, a.best) {
                    a.spend(good, n)?;
                }
                pay(&mut a, gold)?;
                self.burn(gold);
                self.pending(me, Roll::Craft { kind: *kind, theme: *theme, tier: *tier, level: a.best });
            }
            Action::Upgrade(id) => {
                let mut i = self.mine(&a, *id)?;
                if i.plus >= MAX_PLUS {
                    return Err("that item cannot be improved further");
                }
                let (shards, gold) = a.upgrade_cost(&i);
                a.spend(i.theme, shards)?;
                pay(&mut a, gold)?;
                self.burn(gold);
                i.plus += 1;
                self.s.put(k_id("i/", i.id), &i);
            }
            Action::Salvage(ids) => {
                if ids.is_empty() || ids.len() > MAX_BATCH {
                    return Err("nothing to salvage");
                }
                for id in ids {
                    take(&mut a.bag, *id)?;
                    let i = self.item(*id)?;
                    a.gain(i.theme, a.salvage(&i));
                    let (good, n) = scraps(&i);
                    a.gain(good, n);
                    self.s.del(k_id("i/", *id));
                }
            }
            Action::Sell(ids) => {
                if ids.is_empty() || ids.len() > MAX_BATCH {
                    return Err("nothing to sell");
                }
                for id in ids {
                    take(&mut a.bag, *id)?;
                    let gold = a.vendor_price(&self.item(*id)?);
                    self.mint(&mut a, gold);
                    self.s.del(k_id("i/", *id));
                }
            }
            Action::Send { to, gold } => {
                if *to == me || *gold == 0 {
                    return Err("nothing to send");
                }
                self.acc(to)?;
                pay(&mut a, *gold)?;
                self.credit(to, *gold);
                self.events.push(Event::Paid { from: me, to: *to, gold: *gold });
            }
            Action::Offer { to, give, give_gold, want, want_gold } => {
                if give.len() > MAX_OFFER_ITEMS || want.len() > MAX_OFFER_ITEMS || *want_gold > MAX_GOLD {
                    return Err("offer is too large");
                }
                if (give.is_empty() && *give_gold == 0) || *to == Some(me) {
                    return Err("offer something to someone else");
                }
                if let Some(to) = to {
                    self.acc(to)?;
                }
                if want.iter().any(|id| asset(&self.s, *id).is_none()) {
                    return Err("you asked for something that does not exist");
                }
                pay(&mut a, *give_gold)?;
                self.escrow(&mut a, give)?;
                let id = self.id();
                let end = now + OFFER_TTL;
                let o = Offer {
                    id,
                    from: me,
                    to: *to,
                    give: give.clone(),
                    give_gold: *give_gold,
                    want: want.clone(),
                    want_gold: *want_gold,
                    end,
                };
                self.s.put(k_id("o/", id), &o);
                self.expire_at(end, Expiry::Offer(id));
            }
            Action::Accept(id) => {
                let o: Offer = self.s.get(k_id("o/", *id)).ok_or("that offer is gone")?;
                if o.from == me || o.to.is_some_and(|to| to != me) {
                    return Err("that offer is not for you");
                }
                pay(&mut a, o.want_gold)?;
                self.escrow(&mut a, &o.want)?;
                a.gold += o.give_gold;
                self.save(&a);
                self.s.del(k_id("o/", *id));
                self.credit(&o.from, o.want_gold);
                o.give.iter().for_each(|i| self.give(&me, *i));
                o.want.iter().for_each(|i| self.give(&o.from, *i));
                self.events.push(Event::Traded { from: o.from, to: me });
                return Ok(());
            }
            Action::Withdraw(id) => {
                let o: Offer = self.s.get(k_id("o/", *id)).ok_or("that offer is gone")?;
                if o.from != me {
                    return Err("that offer is not yours");
                }
                self.save(&a);
                self.refund_offer(&o);
                return Ok(());
            }
            Action::Auction { asset, min, buyout, secs } => {
                if *min == 0 || *min > MAX_GOLD || *buyout > MAX_GOLD || (*buyout != 0 && buyout < min) {
                    return Err("bad price");
                }
                if !(MIN_AUCTION..=MAX_AUCTION).contains(secs) {
                    return Err("bad duration");
                }
                self.escrow(&mut a, &[*asset])?;
                let id = self.id();
                let end = now + secs;
                let u = Auction { id, asset: *asset, seller: me, min: *min, buyout: *buyout, bid: 0, bidder: None, end };
                self.s.put(k_id("u/", id), &u);
                self.expire_at(end, Expiry::Auction(id));
            }
            Action::Bid { auction, gold } => {
                let mut u: Auction = self.s.get(k_id("u/", *auction)).ok_or("that auction is over")?;
                if u.seller == me {
                    return Err("that auction is yours");
                }
                if *gold > MAX_GOLD {
                    return Err("bad price");
                }
                let buyout = u.buyout != 0 && *gold >= u.buyout;
                let gold = if buyout { u.buyout } else { *gold };
                if gold < u.min || (gold <= u.bid + u.bid / 20 && !buyout) || gold <= u.bid {
                    return Err("bid at least 5% more");
                }
                pay(&mut a, gold)?;
                self.save(&a);
                if let Some(old) = u.bidder {
                    self.credit(&old, u.bid);
                    if old != me {
                        self.events.push(Event::Outbid { who: old, asset: u.asset, gold });
                    }
                }
                (u.bid, u.bidder) = (gold, Some(me));
                if buyout {
                    self.close_auction(u);
                } else {
                    if u.end < now + ANTI_SNIPE {
                        u.end = now + ANTI_SNIPE;
                        self.expire_at(u.end, Expiry::Auction(u.id));
                    }
                    self.s.put(k_id("u/", u.id), &u);
                }
                return Ok(());
            }
            Action::Unlist(id) => {
                let u: Auction = self.s.get(k_id("u/", *id)).ok_or("that auction is over")?;
                if u.seller != me || u.bidder.is_some() {
                    return Err("cannot cancel once someone has bid");
                }
                self.save(&a);
                self.close_auction(u);
                return Ok(());
            }
            Action::Bond { gold, keys, proof } => self.bond(&mut a, *gold, keys, proof)?,
            Action::Unbond(gold) => {
                let mut v: Validator = self.s.get(k_val(&me)).ok_or("you are not a validator")?;
                if *gold == 0 || *gold > v.stake {
                    return Err("you have not staked that much");
                }
                v.stake -= gold;
                self.s.put(k_val(&me), &v);
                self.dirty = true;
                self.expire_at(now + UNBOND_SECONDS, Expiry::Unbond { owner: me, gold: *gold });
            }
            Action::Unjail => {
                let mut v: Validator = self.s.get(k_val(&me)).filter(|v: &Validator| v.jailed).ok_or("you are not jailed")?;
                (v.jailed, v.missed) = (false, 0);
                self.s.put(k_val(&me), &v);
                self.dirty = true;
                self.arrived.push(me);
            }
            Action::Vote { motion, yes } => self.vote(me, *motion, *yes)?,
            Action::Brew { good, count } => self.brew(&mut a, *good, *count)?,
            Action::Use { good, on } => self.consume(&mut a, *good, *on)?,
            Action::Pack { good, count } => self.pack(&mut a, *good, *count)?,
            Action::Unpack(id) => self.unpack(&mut a, *id)?,
            Action::Learn(t) => {
                a.may_learn(*t, &self.codex(&me), self.meta.rules)?;
                a.talents[*t as usize] += 1;
            }
            Action::Forget => {
                let fee = a.spent() * FORGET_FEE;
                if fee == 0 {
                    return Err("your guild has no talents yet");
                }
                pay(&mut a, fee)?;
                self.burn(fee);
                a.talents = Default::default();
            }
            Action::Run(step) => self.run_step(&a, *step)?,
        }
        // Hunting counts the weakest the party was all along, so one team cannot serve many accounts.
        let now = team(&self.s, &a);
        (a.hunt, a.next) = (a.hunt.weakest(&now), a.next.weakest(&now));
        self.save(&a);
        Ok(())
    }
}
