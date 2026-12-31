//! What a guild learns for good. Heroes come and go, talents stay. Points for them come from the guild's level and
//! from its codex: everything it has met, summoned, found or made itself.
use borsh::{BorshDeserialize, BorshSerialize};

use super::*;
use crate::types::Account;

pub const BRANCHES: [&str; 4] = ["War", "Fortune", "Lore", "Craft"];
/// Talents in each branch; the last one is the grand one.
pub const BRANCH: usize = 5;
pub const TALENTS: usize = BRANCHES.len() * BRANCH;
/// Points that must be spent in a branch before each of its talents opens.
pub const OPENS_AT: [u64; BRANCH] = [0, 3, 3, 10, 20];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Talent {
    Drill,
    Giantslayer,
    SecondWind,
    NightWatch,
    Warlord,
    CoinSense,
    KeenEyes,
    SilverTongue,
    DeepPockets,
    TreasureHunters,
    OldStories,
    LongTables,
    OpenGates,
    FieldNotes,
    Legends,
    CarefulHands,
    HotCoals,
    NothingWasted,
    StrongBrew,
    Masterwork,
}

pub struct TalentInfo {
    pub name: &'static str,
    /// What it does, with `#` for the number.
    pub what: &'static str,
    /// How much each rank adds.
    pub step: u64,
    pub ranks: u8,
    /// Points for each rank.
    pub price: u64,
}
const fn talent(name: &'static str, step: u64, ranks: u8, what: &'static str) -> TalentInfo {
    TalentInfo { name, what, step, ranks, price: if ranks == 1 { 10 } else { 1 } }
}
pub const TALENT_INFO: [TalentInfo; TALENTS] = [
    talent("Drill", 2, 10, "+#% party power"),
    talent("Giantslayer", 1, 10, "+#% to win against bosses"),
    talent("Second Wind", 5, 6, "# seconds less rest between bosses"),
    talent("Night Watch", 30, 8, "Hunting piles up # minutes longer"),
    talent("Warlord", 15, 1, "+#% party power"),
    talent("Coin Sense", 3, 10, "+#% gold from hunting"),
    talent("Keen Eyes", 3, 10, "+#% drops from hunting"),
    talent("Silver Tongue", 10, 5, "+#% gold for items you sell off"),
    talent("Deep Pockets", 10, 6, "# more places in your bag"),
    talent("Treasure Hunters", 1, 1, "Bosses drop # more item"),
    talent("Old Stories", 3, 10, "+#% experience"),
    talent("Long Tables", 5, 6, "Room for # more heroes"),
    talent("Open Gates", 2, 10, "Summoning costs #% less gold"),
    talent("Field Notes", 10, 5, "Kills count #% more in the codex"),
    talent("Legends", 2, 1, "Every hero you summon is of rank D or better"),
    talent("Careful Hands", 4, 10, "+#% shards from hunting"),
    talent("Hot Coals", 3, 10, "Upgrades cost #% less"),
    talent("Nothing Wasted", 10, 5, "+#% shards from breaking items"),
    talent("Strong Brew", 10, 5, "Tonics last #% longer"),
    talent("Masterwork", 1, 1, "Whatever you craft or forge comes out at +#"),
];
/// Gold burned for each point given back when a guild forgets its talents.
pub const FORGET_FEE: u64 = 50;

impl Account {
    /// What a talent adds at the rank this guild has.
    /// Some talents of the tree take away from it, so it can be below zero.
    pub fn talent(&self, t: Talent) -> i64 {
        self.talents[t as usize] as i64 * TALENT_INFO[t as usize].step as i64 + self.boon(Boon::Like(t))
    }
    /// Points spent in one branch, without the tree.
    pub fn spent_in(&self, branch: usize) -> u64 {
        let of = branch * BRANCH..(branch + 1) * BRANCH;
        of.map(|t| self.talents[t] as u64 * TALENT_INFO[t].price).sum()
    }
    pub fn spent(&self) -> u64 {
        (0..BRANCHES.len()).map(|b| self.spent_in(b)).sum::<u64>() + self.spent_in_tree()
    }
    /// Why the next rank of a talent cannot be learned, if so.
    pub fn may_learn(&self, t: u8, codex: &Codex, rules: u16) -> Result<(), &'static str> {
        let afford = |price| if self.spent() + price > codex.points(self, rules) { Err("not enough talent points") } else { Ok(()) };
        let Some(info) = TALENT_INFO.get(t as usize) else {
            // What programs from before the tree say to any of these.
            return if rules < TREE_RULES { Err("no such talent") } else { afford(self.may_grow(t as usize)?.price) };
        };
        let (branch, place) = (t as usize / BRANCH, t as usize % BRANCH);
        if self.talents[t as usize] >= info.ranks {
            return Err("that talent is complete");
        }
        if self.spent_in(branch) < OPENS_AT[place] {
            return Err("learn more of that branch first");
        }
        afford(info.price)
    }

    pub fn bag_size(&self) -> usize {
        BAG_SIZE.saturating_add_signed(self.talent(Talent::DeepPockets) as isize)
    }
    pub fn roster_size(&self) -> usize {
        ROSTER_SIZE.saturating_add_signed(self.talent(Talent::LongTables) as isize)
    }
    /// Seconds of hunting that can pile up unclaimed.
    pub fn max_hunt(&self) -> u64 {
        MAX_HUNT.saturating_add_signed(self.talent(Talent::NightWatch) * 60)
    }
    pub fn boss_rest(&self) -> u64 {
        BOSS_REST.saturating_add_signed(-self.talent(Talent::SecondWind))
    }
    pub fn summon_cost(&self) -> u64 {
        SUMMON_COST * (100 - self.talent(Talent::OpenGates)) as u64 / 100
    }
    /// Shards and gold to raise this item by one.
    pub fn upgrade_cost(&self, i: &Item) -> (u64, u64) {
        let (off, (shards, gold)) = (self.talent(Talent::HotCoals), upgrade_cost(i.rarity, i.plus));
        (less(shards, off), less(gold, off))
    }
    /// Shards and gold to craft something, or nothing if there is no such tier.
    pub fn craft_cost(&self, tier: u8) -> Option<(u64, u64)> {
        let off = self.boon(Boon::CraftCost);
        CRAFT_COST.get(tier as usize).map(|(shards, gold)| (less(*shards, off), less(*gold, off)))
    }
    pub fn forge_fee(&self, rarity: u8) -> u64 {
        less(forge_fee(rarity), self.boon(Boon::ForgeFee))
    }
    pub fn ascend_fee(&self, rank: u8) -> u64 {
        less(ascend_fee(rank), self.boon(Boon::AscendFee))
    }
    /// Experience from giving this hero up.
    pub fn soul_xp(&self, h: &Hero) -> u64 {
        more(soul_xp(h.rank), self.boon(Boon::SoulXp)) + h.xp * 8 / 10
    }
    /// Shards from breaking this item.
    pub fn salvage(&self, i: &Item) -> u64 {
        more(SALVAGE[i.rarity as usize], self.talent(Talent::NothingWasted))
    }
    pub fn vendor_price(&self, i: &Item) -> u64 {
        more(i.vendor_price(), self.talent(Talent::SilverTongue))
    }
    /// The lowest rank it can summon.
    pub fn summon_floor(&self) -> u8 {
        self.talent(Talent::Legends) as u8
    }
}

/// Every one opens a talent point.
pub fn guild_level(xp: u64) -> u64 {
    1 + (xp / 81).isqrt().isqrt()
}

/// Points for a long road, on top of those for levels. They keep coming when levels take days.
pub fn renown(xp: u64) -> u64 {
    xp.isqrt() / RENOWN
}

/// Kinds of monsters in each realm, besides its boss.
pub const MONSTERS: usize = 11;
/// How often each is met, out of 1000 kills. The rare ones come last.
pub const MONSTER_SHARE: [u64; MONSTERS] = [240, 200, 160, 120, 90, 70, 50, 35, 20, 10, 5];
/// How many must fall for each star.
pub const MONSTER_STARS: [u64; 4] = [1, 50, 500, 5000];
pub const BOSS_STARS: [u64; 4] = [1, 10, 50, 250];
pub const STARS_PER_POINT: u64 = 25;
pub const HEROES_PER_POINT: u64 = 20;
pub const GEAR_PER_POINT: u64 = 40;
pub const DESIGNS: usize = TYPES * RARITIES * REALMS.len();

/// What a guild has seen with its own eyes. Things it was given or bought do not count, or one hero passed
/// around would fill every codex in the realm.
#[derive(Clone, Debug, Default, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Codex {
    /// Kills in each realm. Lists end at the last thing found, so there can be more to find one day.
    pub kills: Vec<u64>,
    /// One bit for each kind of hero.
    pub heroes: Vec<u8>,
    /// One bit for each design.
    pub gear: Vec<u8>,
}

fn mark(bits: &mut Vec<u8>, n: usize) {
    if bits.len() <= n / 8 {
        bits.resize(n / 8 + 1, 0);
    }
    bits[n / 8] |= 1 << (n % 8);
}
fn marked(bits: &[u8], n: usize) -> bool {
    bits.get(n / 8).is_some_and(|b| b & (1 << (n % 8)) != 0)
}
fn count(bits: &[u8]) -> u64 {
    bits.iter().map(|b| b.count_ones() as u64).sum()
}
fn stars(n: u64, at: &[u64; 4]) -> u64 {
    at.iter().filter(|x| n >= **x).count() as u64
}

impl Codex {
    pub fn hunted(&mut self, realm: usize, kills: u64) {
        if self.kills.len() <= realm {
            self.kills.resize(realm + 1, 0);
        }
        self.kills[realm] += kills;
    }
    pub fn met(&mut self, h: &Hero) {
        mark(&mut self.heroes, h.kind as usize);
    }
    pub fn found(&mut self, i: &Item) {
        mark(&mut self.gear, design(i.realm(), i.kind, i.rarity));
    }
    pub fn knows_hero(&self, kind: u16) -> bool {
        marked(&self.heroes, kind as usize)
    }
    pub fn knows_design(&self, realm: usize, kind: u8, rarity: u8) -> bool {
        marked(&self.gear, design(realm, kind, rarity))
    }
    /// How many of one monster have fallen. Worked out from the realm's kills, so luck plays no part.
    pub fn fallen(&self, realm: usize, monster: usize) -> u64 {
        self.kills.get(realm).copied().unwrap_or(0) * MONSTER_SHARE[monster] / 1000
    }
    pub fn stars(&self, realm: usize, monster: usize) -> u64 {
        stars(self.fallen(realm, monster), &MONSTER_STARS)
    }
    pub fn all_stars(&self, best: u32) -> u64 {
        let realm = |r| (0..MONSTERS).map(|m| self.stars(r, m)).sum::<u64>() + boss_stars(best, r);
        (0..REALMS.len()).map(realm).sum()
    }
    pub fn heroes_met(&self) -> u64 {
        count(&self.heroes)
    }
    pub fn designs_found(&self) -> u64 {
        count(&self.gear)
    }
    /// All talent points this guild has earned.
    pub fn points(&self, a: &Account, rules: u16) -> u64 {
        guild_level(a.xp) - 1
            + if rules >= TREE_RULES { renown(a.xp) } else { 0 }
            + self.all_stars(a.best) / STARS_PER_POINT
            + self.heroes_met() / HEROES_PER_POINT
            + self.designs_found() / GEAR_PER_POINT
    }
    /// Whether it only holds things that exist.
    pub fn sound(&self) -> bool {
        let fits = |bits: &[u8], n: usize| bits.len() <= n.div_ceil(8) && (n..bits.len() * 8).all(|i| !marked(bits, i));
        self.kills.len() <= REALMS.len() && fits(&self.heroes, HEROES.len()) && fits(&self.gear, DESIGNS)
    }
}

fn design(realm: usize, kind: u8, rarity: u8) -> usize {
    (realm * TYPES + kind as usize) * RARITIES + rarity as usize
}
/// How often a guild that has reached stage `best` has beaten the boss of a realm.
pub fn bosses_beaten(best: u32, realm: usize) -> u64 {
    let (done, each) = (best.saturating_sub(1), STAGES_PER_REALM);
    let round = each * REALMS.len() as u32;
    (done / round * each + (done % round).saturating_sub(realm as u32 * each).min(each)) as u64
}
pub fn boss_stars(best: u32, realm: usize) -> u64 {
    stars(bosses_beaten(best, realm), &BOSS_STARS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codex_counts_what_happened() {
        assert_eq!(MONSTER_SHARE.iter().sum::<u64>(), 1000);
        for best in [1, 2, 11, 200, 201, 4574, MAX_STAGE] {
            for r in 0..REALMS.len() {
                assert_eq!(bosses_beaten(best, r), (1..best).filter(|s| realm_of(*s) == r).count() as u64, "stage {best} realm {r}");
            }
        }
        let mut c = Codex::default();
        c.hunted(19, 200);
        assert_eq!((c.fallen(19, 10), c.stars(19, 10), c.stars(19, 0), c.fallen(3, 0)), (1, 1, 1, 0));
        c.met(&Hero::new(HEROES.len() as u16 - 1, 0));
        c.met(&Hero::new(HEROES.len() as u16 - 1, 5));
        assert!(c.heroes_met() == 1 && c.sound());
        mark(&mut c.gear, DESIGNS - 1);
        assert!(c.knows_design(REALMS.len() - 1, TYPES as u8 - 1, RARITIES as u8 - 1) && c.sound());
        mark(&mut c.gear, DESIGNS);
        assert!(!c.sound());
    }
}
