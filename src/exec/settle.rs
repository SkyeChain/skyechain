//! Rolls, auctions and offers that come due.
use super::*;

impl<R: Read> Exec<'_, R> {
    pub(super) fn settle_rolls(&mut self) {
        let Some(ripe) = self.meta.height.checked_sub(SETTLE_DELAY) else { return };
        for (k, v) in self.s.range(b"p/", &k_pending(ripe + 1, 0)) {
            self.s.del(&k);
            let p: Pending = borsh::from_slice(&v).expect("corrupt chain state");
            let mut rng = Rng::new(&self.meta.beacon, p.id);
            match p.kind {
                Roll::Loot { kills, stage } => {
                    for item in rng.drops(kills, stage) {
                        self.loot(p.addr, item, false);
                    }
                    let found = more(kills, self.acc(&p.addr).unwrap().boon(Boon::Materials));
                    self.found(p.addr, rng.goods(found, stage));
                }
                Roll::Boss { stage, chance } => {
                    // After a slow spell a second challenge can be waiting; a boss only falls once.
                    let won = rng.below(100) < chance && self.acc(&p.addr).unwrap().best == stage;
                    self.events.push(Event::Boss { who: p.addr, stage, won });
                    if won {
                        let mut a = self.acc(&p.addr).unwrap();
                        if a.stage == a.best {
                            a.stage += 1;
                        }
                        a.best = stage + 1;
                        self.save(&a);
                        self.spoils(&mut rng, p.addr, stage, 1);
                    }
                }
                Roll::Foe | Roll::Fight => self.run_on(p.addr, &mut rng),
                Roll::Spoils(won) => self.run_over(p.addr, &won, &mut rng),
                Roll::Forge { rarity, parts, level } => {
                    let (kind, theme) = (parts[rng.below(3) as usize].0, parts[rng.below(3) as usize].1);
                    let item = rng.item(kind, theme, rarity, level);
                    self.loot(p.addr, item, true);
                }
                Roll::Craft { kind, theme, tier, level } => {
                    let item = rng.craft(kind, theme, tier, level);
                    self.loot(p.addr, item, true);
                }
                Roll::Summon { n, floor } => {
                    let mut a = self.acc(&p.addr).unwrap();
                    for _ in 0..n {
                        let hero = self.recruit(&mut a, rng.hero(floor));
                        self.events.push(Event::Summoned { who: p.addr, hero });
                    }
                    self.save(&a);
                }
            }
        }
    }

    /// What a beaten boss leaves: the goods so many times over, and its gear once.
    pub(super) fn spoils(&mut self, rng: &mut Rng, who: Addr, stage: u32, times: u64) {
        let a = self.acc(&who).unwrap();
        let (rare, trophy) = (material(realm_of(stage), 1), material(realm_of(stage), 2));
        let shards = more(BOSS_SHARDS, a.boon(Boon::BossShards));
        let goods = [(theme_of(stage) as u8, shards), (TICKET, 1), (rare, 2), (trophy, 1 + a.boon(Boon::Trophies) as u64)];
        self.found(who, goods.map(|(good, n)| (good, n * times)).to_vec());
        for _ in 0..=a.talent(Talent::TreasureHunters) {
            self.loot(who, rng.boss_drop(stage), false);
        }
    }

    fn found(&mut self, who: Addr, goods: Vec<(u8, u64)>) {
        if goods.is_empty() {
            return;
        }
        let mut a = self.acc(&who).unwrap();
        goods.iter().for_each(|(good, n)| a.gain(*good, *n));
        self.save(&a);
        self.events.push(Event::Found { who, goods });
    }

    pub(super) fn loot(&mut self, who: Addr, mut item: Item, forged: bool) {
        let mut a = self.acc(&who).unwrap();
        self.note(&who, |c| c.found(&item));
        if forged {
            item.plus = a.talent(Talent::Masterwork) as u8;
        }
        // Finds from hunting sell themselves when the bag is full; forged items always fit.
        if a.bag.len() >= a.bag_size() && !forged {
            let gold = a.vendor_price(&item);
            self.mint(&mut a, gold);
            self.save(&a);
            self.events.push(Event::Loot { who, item, sold: Some(gold) });
            return;
        }
        item.id = self.id();
        self.s.put(k_id("i/", item.id), &item);
        self.give(&who, item.id);
        self.events.push(if forged { Event::Forged { who, item } } else { Event::Loot { who, item, sold: None } });
    }

    pub(super) fn settle_expired(&mut self) {
        for (k, v) in self.s.range(b"q/", &k_queue(self.meta.now() + 1, 0, 0)) {
            self.s.del(&k);
            match borsh::from_slice(&v).expect("corrupt chain state") {
                Expiry::Auction(id) => {
                    // A late bid moves `end`; the newer queue entry will close it.
                    if let Some(a) = self.s.get::<Auction>(k_id("u/", id)).filter(|a| a.end <= self.meta.now()) {
                        self.close_auction(a);
                    }
                }
                Expiry::Offer(id) => {
                    if let Some(o) = self.s.get::<Offer>(k_id("o/", id)) {
                        self.refund_offer(&o);
                    }
                }
                Expiry::Unbond { owner, gold } => self.credit(&owner, gold),
            }
        }
    }

    pub(super) fn close_auction(&mut self, a: Auction) {
        self.s.del(k_id("u/", a.id));
        match a.bidder {
            Some(buyer) => {
                let tax = a.bid * SALE_TAX_PCT / 100;
                self.burn(tax);
                self.credit(&a.seller, a.bid - tax);
                self.give(&buyer, a.asset);
                let asset = asset(&self.s, a.asset).unwrap();
                self.events.push(Event::Sold { seller: a.seller, buyer, asset, gold: a.bid });
            }
            None => {
                self.give(&a.seller, a.asset);
                self.events.push(Event::Unsold { seller: a.seller, asset: a.asset });
            }
        }
    }

    pub(super) fn refund_offer(&mut self, o: &Offer) {
        self.s.del(k_id("o/", o.id));
        self.credit(&o.from, o.give_gold);
        o.give.iter().for_each(|i| self.give(&o.from, *i));
    }
}
