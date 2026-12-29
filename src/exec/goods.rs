//! Making, using and packing things that stack.
use super::*;

impl<R: Read> Exec<'_, R> {
    pub(super) fn brew(&mut self, a: &mut Account, good: u8, count: u64) -> Res {
        let (gold, from) = recipe(good).ok_or("no such recipe")?;
        if count == 0 || count > MAX_BATCH as u64 {
            return Err("make one to a hundred");
        }
        for (m, n) in from {
            a.spend(m, n * count)?;
        }
        pay(a, gold * count)?;
        self.burn(gold * count);
        a.gain(good, count);
        Ok(())
    }

    pub(super) fn consume(&mut self, a: &mut Account, good: u8, on: u64) -> Res {
        let effect = effect(good).ok_or("that cannot be used")?;
        a.spend(good, 1).map_err(|_| "you have none of those")?;
        match effect {
            Effect::Tonic { kind, pct, secs } => {
                let secs = secs * (100 + a.talent(Talent::StrongBrew)) / 100;
                let (now, left) = a.tonics[kind];
                if left > 0 && now != pct {
                    return Err("finish the other tonic first");
                }
                if left + secs > MAX_TONIC {
                    return Err("the party has drunk enough of that");
                }
                a.tonics[kind] = (pct, left + secs);
            }
            Effect::Tome(xp) => {
                let mut h = self.hero(a, on)?;
                h.xp += xp;
                self.save_hero(&h);
            }
            Effect::Draught(points) => {
                if a.draught > 0 {
                    return Err("the party has already drunk one");
                }
                a.draught = points;
            }
            Effect::Whetstone(rarity) => {
                let mut i = self.mine(a, on)?;
                if i.rarity > rarity {
                    return Err("that item needs a better whetstone");
                }
                if i.plus >= MAX_PLUS {
                    return Err("that item cannot be improved further");
                }
                i.plus += 1;
                self.s.put(k_id("i/", i.id), &i);
            }
            Effect::Rune(theme) => {
                let mut i = self.mine(a, on)?;
                if i.theme == theme {
                    return Err("it already belongs to that set");
                }
                i.theme = theme;
                self.s.put(k_id("i/", i.id), &i);
            }
            Effect::Salts => {
                if self.meta.now() >= a.boss_at + a.boss_rest() {
                    return Err("the party is not tired");
                }
                a.boss_at = 0;
            }
            Effect::Scroll(floor) => {
                self.room(a, 1)?;
                self.pending(a.addr, Roll::Summon { n: 1, floor: floor.max(a.talent(Talent::Legends) as u8) });
            }
        }
        Ok(())
    }

    /// An item in this player's bag or on one of their heroes.
    pub(super) fn mine(&self, a: &Account, id: u64) -> Res<Item> {
        self.item(id).ok().filter(|i| i.owner == Some(a.addr)).ok_or("that item is not yours")
    }

    pub(super) fn room(&self, a: &Account, n: usize) -> Res {
        if a.heroes.len() + n > a.roster_size() {
            return Err("your guild hall is full");
        }
        Ok(())
    }

    pub(super) fn pack(&mut self, a: &mut Account, good: u8, count: u64) -> Res {
        if count == 0 {
            return Err("nothing to pack");
        }
        if a.bag.len() >= a.bag_size() {
            return Err("your bag is full");
        }
        a.spend(good, count)?;
        let id = self.id();
        self.s.put(k_id("b/", id), &Crate { id, owner: Some(a.addr), good, count });
        a.bag.push(id);
        Ok(())
    }

    pub(super) fn unpack(&mut self, a: &mut Account, id: u64) -> Res {
        take(&mut a.bag, id)?;
        let c: Crate = self.s.get(k_id("b/", id)).ok_or("that is not a crate")?;
        a.gain(c.good, c.count);
        self.s.del(k_id("b/", id));
        Ok(())
    }
}
