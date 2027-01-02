//! Game and economy rules. Every number here is consensus: changing one is a hard fork.
//! Integers only, because floats are not guaranteed identical across CPUs.
use argon2::{Algorithm, Argon2, Block as MemBlock, Params, Version};
use borsh::{BorshDeserialize, BorshSerialize};
use sha2::{Digest, Sha256};

mod goods;
mod heroes;
mod realms;
mod runs;
mod talents;
mod tree;
pub use goods::*;
pub use heroes::*;
pub use realms::*;
pub use runs::*;
pub use talents::*;
pub use tree::*;

/// Heroes wear one weapon, helm, armor, boots and charm.
pub const SLOTS: usize = 5;
pub const PARTY: usize = 4;
/// Item types. The first seven are weapons; each hero can only wield one kind.
pub const TYPES: usize = 12;
pub const WEAPONS: usize = 7;
pub const THEMES: usize = 5;
pub const RARITIES: usize = 6;
pub const RANKS: usize = 9;
pub const TYPE_NAMES: [&str; TYPES] =
    ["Sword", "Axe", "Spear", "Dagger", "Bow", "Staff", "Hammer", "Helm", "Armor", "Boots", "Ring", "Amulet"];
pub const SLOT_NAMES: [&str; SLOTS] = ["Weapon", "Helm", "Armor", "Boots", "Charm"];
pub const THEME_NAMES: [&str; THEMES] = ["Verdant", "Hollow", "Ember", "Frost", "Skye"];
pub const RARITY_NAMES: [&str; RARITIES] = ["Common", "Uncommon", "Rare", "Epic", "Legendary", "Mythic"];
pub const RANK_NAMES: [&str; RANKS] = ["F", "E", "D", "C", "B", "A", "S", "SS", "SSS"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Perk {
    /// Party power.
    Might,
    /// Gold from hunting.
    Fortune,
    /// Experience.
    Wisdom,
    /// Item drops.
    Luck,
    /// Boss win chance.
    Slayer,
}
pub const PERKS: usize = 5;

/// Heroes every new player begins with.
pub const STARTERS: [u16; 3] = [0, 1, 2];

pub fn gear_slot(kind: u8) -> usize {
    match kind as usize {
        0..WEAPONS => 0,
        7 => 1,
        8 => 2,
        9 => 3,
        _ => 4,
    }
}

pub const MAX_STAGE: u32 = 10_000;
pub const BAG_SIZE: usize = 120;
pub const ROSTER_SIZE: usize = 60;
/// Items or heroes one action may consume.
pub const MAX_BATCH: usize = 100;
/// Seconds of hunting that can pile up unclaimed.
pub const MAX_HUNT: u64 = 2 * 3600;
pub const MIN_HUNT: u64 = 30;
pub const BOSS_REST: u64 = 60;
pub const START_GOLD: u64 = 25;
pub const TX_FEE: u64 = 1;
/// Burned on every auction sale; the economy's main gold sink.
pub const SALE_TAX_PCT: u64 = 5;
pub const MAX_GOLD: u64 = 1_000_000_000_000;
/// Blocks between committing to a roll and the beacon that decides it. Whoever proposes every block
/// in between knows the result early, so this is long: with 30% of the stake that is 6 in a million,
/// or up to 1 in 8,000 when they skip turns to steer who is next.
pub const SETTLE_DELAY: u64 = 10;

pub const MIN_AUCTION: u64 = 5 * 60;
pub const MAX_AUCTION: u64 = 48 * 3600;
pub const ANTI_SNIPE: u64 = 60;
pub const OFFER_TTL: u64 = 24 * 3600;
pub const MAX_OFFER_ITEMS: usize = 8;
const KILL_SECONDS: u64 = 5;
pub const KILLS_PER_DROP: u64 = 30;
const MAX_DROPS: u64 = 24;

/// The newest rules this program can follow. A realm changes to the next ones when its signers vote for it, so
/// anything that would change what an old block did must look at `Meta::rules` first.
/// shortcut: with open staking nobody votes, so rules can only change before that. Add a vote by stake to lift it.
pub const RULES: u16 = 3;
/// What every ledger starts with, so that replaying a realm from its first block gives what it gave then.
/// shortcut: a new realm needs a vote and two days for the newest. Put the rules in the genesis to lift it.
pub const FIRST_RULES: u16 = 1;
/// Blocks between that vote and the change: two days, to get the new program.
pub const UPGRADE_NOTICE: u64 = 2 * 86_400 / BLOCK_SECONDS;
/// The same in a realm founded under `TEST_REALM`: one minute. The name is part of the chain id, so no other realm can turn into one.
pub const TEST_NOTICE: u64 = 15;
pub const TEST_REALM: &str = "Skyechain Test";

pub const BLOCK_SECONDS: u64 = 4;
pub const MIN_STAKE: u64 = 1000;
pub const MAX_VALIDATORS: usize = 50;
/// Invited signers wait until this many can sit down together: with fewer, one outage stops the realm.
pub const MIN_SEATS: usize = 4;
/// A player whose hunt was settled this recently has their game running. Games claim about once a minute.
pub const HERE_SECONDS: u64 = 180;
/// Blocks an offline signer keeps a seat: 7 days. Without an end, lost keys would block every vote for good.
/// Counted in blocks, because a block's clock can be set ahead.
pub const SEAT_LAPSE: u64 = 7 * 86_400 / BLOCK_SECONDS;
/// Motions one signer may support at a time.
pub const MAX_MOTIONS: usize = 10;
/// Longer than the evidence window, so a cheat cannot withdraw before being caught.
pub const UNBOND_SECONDS: u64 = 48 * 3600;
pub const EVIDENCE_SECONDS: u64 = 24 * 3600;
pub const JAIL_AFTER: u32 = 30;
/// Blocks missed before a signer sits out early because the set is changing. Lower strands the others for
/// less time; but whoever proposes this many blocks running can bench honest signers by leaving them out.
/// Skipping turns to steer who is next lets 3 bad signers of 10 do that once in 27 days at 15, 350 years at 25.
pub const GONE_AFTER: u32 = 25;
/// Spells of skipped turns a signer may have within `SKIP_WINDOW` blocks (a day); one more costs the seat.
/// Whoever makes a block sees its luck first, so skipping a turn is a way to dodge a bad roll.
pub const MAX_SKIPS: usize = 3;
pub const SKIP_WINDOW: u64 = 86_400 / BLOCK_SECONDS;
pub const SLASH_PCT: u64 = 50;
pub const PROPOSER_REWARD: u64 = 2;

/// Hash attempts per hunted second. Measured at 236us each on an Apple M6: 0.75% of one core.
const WORK_PER_SECOND: u64 = 32;
pub const REGISTER_WORK: u64 = 16_000;

/// Out of 100000.
const DROP_ODDS: [u64; RARITIES] = [60000, 26000, 10500, 2900, 550, 50];
const BOSS_ODDS: [u64; RARITIES] = [0, 55000, 32000, 10500, 2200, 300];
pub const HERO_ODDS: [u64; RANKS] = [36000, 28000, 19000, 11000, 4500, 1250, 215, 30, 5];
pub const CRAFT_ODDS: [[u64; RARITIES]; 3] =
    [[45000, 35000, 15000, 4500, 480, 20], [0, 45000, 38000, 14500, 2400, 100], [0, 0, 50000, 38000, 11000, 1000]];
/// Shards and gold per craft tier.
pub const CRAFT_COST: [(u64, u64); 3] = [(30, 20), (120, 120), (500, 600)];
pub const SALVAGE: [u64; RARITIES] = [2, 5, 14, 40, 120, 400];
const KILLS_PER_SHARD: u64 = 10;
pub const BOSS_SHARDS: u64 = 20;
pub const SUMMON_COST: u64 = 800;
pub const MAX_SUMMON: u8 = 10;
pub const MAX_PLUS: u8 = 10;
const RANK_BASE: [u64; RANKS] = [5, 7, 10, 15, 22, 33, 50, 75, 115];
/// Perk strength in percent.
const RANK_PERK: [u64; RANKS] = [2, 3, 4, 6, 8, 11, 15, 20, 30];
const RARITY_PCT: [u64; RARITIES] = [100, 135, 180, 240, 320, 430];

/// Gear grows with the stage it drops on, so the curve must not outrun it. In the `progression` test, hunting day
/// and night while crafting, brewing and trying every boss reached 1151 to 1546 in 7 days and 5234 to 6694 in
/// 60 (3 seeds), and 1504 to 1906 in 60 days of 4 hours. Never crafting and waiting for even odds: 509 and 1113 in 60.
/// With the great tree (rules 2), same test: 1415 to 1702 in 7 days, 7381 to 8585 in 30 and the last stage before 60;
/// 2078 to 2510 in 60 days of 4 hours. Points for the tree by then: 1411 to 1520, and 220 to 250, of 1566.
pub fn stage_req(stage: u32) -> u64 {
    if stage > 100 {
        let s = stage as u64;
        return s * (8100 + 25 * ((s - 100) * 100).isqrt()) / 100;
    }
    // Closed form of 14 + sum over s=2..=stage of (5 + 3s/2).
    let s = stage as u64;
    14 + (s - 1) * 5 + (s * (s + 1) / 2 - 1) * 3 / 2
}
pub fn level(xp: u64) -> u64 {
    (xp / 160).isqrt() + 1
}
pub fn level_xp(level: u64) -> u64 {
    (level - 1) * (level - 1) * 160
}
pub fn kills(secs: u64, power: u64, stage: u32) -> u64 {
    secs * (power * 100 / stage_req(stage)).clamp(10, 250) / (KILL_SECONDS * 100)
}
pub fn gold_per_kill(stage: u32) -> u64 {
    // Slower later on, because a summon always costs the same.
    1 + stage.min(200) as u64 / 4 + (stage.saturating_sub(200) as u64).isqrt()
}
pub fn xp_per_kill(stage: u32) -> u64 {
    2 + stage as u64
}
/// Win chance in percent: 0 far below the requirement, 60 at par, capped at 95.
pub fn boss_chance(power: u64, stage: u32) -> u64 {
    (power * 100 / (stage_req(stage) * 11 / 10)).saturating_sub(40).min(95)
}
pub fn forge_fee(rarity: u8) -> u64 {
    10 * (rarity as u64 + 1).pow(2)
}
/// Shards and gold to raise an item by one.
pub fn upgrade_cost(rarity: u8, plus: u8) -> (u64, u64) {
    let shards = 4 * (rarity as u64 + 1) * (plus as u64 + 1);
    (shards, shards * 5)
}
pub fn ascend_fee(rank: u8) -> u64 {
    60 * 5u64.pow(rank as u32)
}
/// From A upwards one of the two others must also wield the same weapon.
pub fn ascend_needs_kin(rank: u8) -> bool {
    rank >= 5
}
pub fn soul_xp(rank: u8) -> u64 {
    150 * 3u64.pow(rank as u32)
}
pub fn shards(kills: u64) -> u64 {
    kills / KILLS_PER_SHARD
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Item {
    pub id: u64,
    /// `None` while held in escrow by an auction or offer.
    pub owner: Option<[u8; 20]>,
    pub kind: u8,
    pub theme: u8,
    pub rarity: u8,
    pub level: u32,
    pub plus: u8,
    /// Power as found; see `power()`.
    pub base: u64,
}

impl Item {
    pub fn power(&self) -> u64 {
        self.base * (100 + 8 * self.plus as u64) / 100
    }
    pub fn vendor_price(&self) -> u64 {
        1 + self.base / 6
    }
    /// Every one of the 1,440 designs has its own.
    pub fn name(&self) -> String {
        const FORM: [[&str; RARITIES]; TYPES] = [
            ["Shortsword", "Saber", "Longsword", "Falchion", "Greatsword", "Godblade"],
            ["Hatchet", "Broadaxe", "Bearded Axe", "Cleaver", "Executioner", "Worldsplitter"],
            ["Spear", "Pike", "Trident", "Glaive", "Halberd", "Skypiercer"],
            ["Knife", "Dirk", "Stiletto", "Kukri", "Twinfang", "Heartseeker"],
            ["Shortbow", "Longbow", "Recurve", "Crossbow", "Warbow", "Starstring"],
            ["Rod", "Crook", "Wand", "Lantern Staff", "Scepter", "Codex"],
            ["Mallet", "Mace", "Flail", "Warhammer", "Maul", "Titanfist"],
            ["Cap", "Hood", "Helm", "Visor", "Crown", "Halo"],
            ["Vest", "Mail", "Cuirass", "Plate", "Regalia", "Aegis"],
            ["Sandals", "Boots", "Treads", "Greaves", "Sabatons", "Windwalkers"],
            ["Band", "Loop", "Signet", "Coil", "Seal", "Orbit"],
            ["Charm", "Pendant", "Talisman", "Medallion", "Reliquary", "Heart"],
        ];
        let r = self.rarity as usize;
        format!("{} {}", REALMS[self.realm()].gear[r], FORM[self.kind as usize][r])
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Hero {
    pub id: u64,
    /// `None` while held in escrow by an auction or offer.
    pub owner: Option<[u8; 20]>,
    pub kind: u16,
    pub rank: u8,
    pub xp: u64,
    pub gear: [Option<u64>; SLOTS],
    /// Starters cannot be traded or consumed, or new accounts would be a source of free heroes.
    pub bound: bool,
}

impl Hero {
    pub fn new(kind: u16, rank: u8) -> Self {
        Hero { id: 0, owner: None, kind, rank, xp: 0, gear: [None; SLOTS], bound: false }
    }
    pub fn info(&self) -> &'static HeroKind {
        &HEROES[self.kind as usize]
    }
    pub fn max_level(&self) -> u64 {
        20 + 10 * self.rank as u64
    }
    pub fn level(&self) -> u64 {
        level(self.xp).min(self.max_level())
    }
    /// Without gear.
    pub fn power(&self) -> u64 {
        RANK_BASE[self.rank as usize] * (9 + self.level()) / 10
    }
    pub fn perk(&self) -> (Perk, u64) {
        let p = self.info().perk;
        (p, RANK_PERK[self.rank as usize] * if p == Perk::Might { 1 } else { 2 })
    }
    pub fn worn(&self) -> bool {
        self.gear.iter().any(Option::is_some)
    }
}

/// Goods packed together, so that they can be sold like an item.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Crate {
    pub id: u64,
    /// `None` while held in escrow by an auction or offer.
    pub owner: Option<[u8; 20]>,
    pub good: u8,
    pub count: u64,
}

/// Percent bonus for wearing pieces of one set together.
pub fn set_bonus(items: &[Item]) -> u64 {
    let most = (0..THEMES as u8).map(|t| items.iter().filter(|i| i.theme == t).count()).max().unwrap_or(0);
    [0, 0, 0, 10, 15, 25][most]
}

/// Expands one beacon-derived seed into a stream of rolls.
pub struct Rng {
    seed: [u8; 32],
    n: u64,
}

impl Rng {
    pub fn new(beacon: &[u8; 32], id: u64) -> Self {
        let mut h = Sha256::new();
        h.update(b"skyechain/roll");
        h.update(beacon);
        h.update(id.to_be_bytes());
        Rng { seed: h.finalize().into(), n: 0 }
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.n += 1;
        let mut h = Sha256::new();
        h.update(self.seed);
        h.update(self.n.to_be_bytes());
        u64::from_be_bytes(h.finalize()[..8].try_into().unwrap()) % n
    }
    fn pick(&mut self, odds: &[u64]) -> u8 {
        let mut x = self.below(100_000);
        for (i, o) in odds.iter().enumerate() {
            if x < *o {
                return i as u8;
            }
            x -= o;
        }
        0
    }
    pub fn item(&mut self, kind: u8, theme: u8, rarity: u8, level: u32) -> Item {
        let base = 4 + level as u64 * 2 / 3;
        let base = base * RARITY_PCT[rarity as usize] * (85 + self.below(31)) / 10_000;
        Item { id: 0, owner: None, kind, theme, rarity, level, plus: 0, base }
    }
    fn find(&mut self, odds: &[u64; RARITIES], theme: u8, level: u32) -> Item {
        // Weapons share one of five equal chances, so every gear slot is found equally often.
        let kind = match self.below(5) {
            0 => self.below(WEAPONS as u64) as u8,
            1 => 7,
            2 => 8,
            3 => 9,
            _ => 10 + self.below(2) as u8,
        };
        let rarity = self.pick(odds);
        self.item(kind, theme, rarity, level)
    }
    pub fn drops(&mut self, kills: u64, stage: u32) -> Vec<Item> {
        let n = self.share(kills, KILLS_PER_DROP);
        (0..n.min(MAX_DROPS)).map(|_| self.find(&DROP_ODDS, theme_of(stage) as u8, stage)).collect()
    }
    pub fn boss_drop(&mut self, stage: u32) -> Item {
        self.find(&BOSS_ODDS, theme_of(stage) as u8, stage)
    }
    pub fn craft(&mut self, kind: u8, theme: u8, tier: u8, level: u32) -> Item {
        let rarity = self.pick(&CRAFT_ODDS[tier as usize]);
        self.item(kind, theme, rarity, level)
    }
    /// Of rank `floor` or better.
    pub fn hero(&mut self, floor: u8) -> Hero {
        let kind = self.below(HEROES.len() as u64) as u16;
        Hero::new(kind, self.pick(&HERO_ODDS).max(floor))
    }
}

/// Proof of work. It never decides blocks; it prices each account's hunting time in CPU, so
/// farming with a thousand accounts costs a thousand players' worth of work.
pub struct Work {
    salt: [u8; 32],
    target: u64,
    mem: Vec<MemBlock>,
}

const WORK_KIB: u32 = 1024;

impl Work {
    pub fn hunt(chain: &[u8; 32], addr: &[u8; 20], claim: u64, secs: u64) -> Self {
        Self::new(&[b"hunt", &chain[..]].concat(), addr, claim, secs, secs.max(1) * WORK_PER_SECOND)
    }
    pub fn register(chain: &[u8; 32], addr: &[u8; 20]) -> Self {
        Self::new(chain, addr, 0, 0, REGISTER_WORK)
    }
    fn new(purpose: &[u8], addr: &[u8; 20], a: u64, b: u64, attempts: u64) -> Self {
        let mut h = Sha256::new();
        h.update(b"skyechain/work");
        h.update((purpose.len() as u64).to_be_bytes());
        h.update(purpose);
        h.update(addr);
        h.update(a.to_be_bytes());
        h.update(b.to_be_bytes());
        Work { salt: h.finalize().into(), target: u64::MAX / attempts, mem: vec![MemBlock::default(); WORK_KIB as usize] }
    }
    pub fn check(&mut self, nonce: u64) -> bool {
        let params = Params::new(WORK_KIB, 1, 1, Some(8)).unwrap();
        let mut out = [0u8; 8];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into_with_memory(&nonce.to_be_bytes(), &self.salt, &mut out, &mut self.mem[..])
            .unwrap();
        u64::from_be_bytes(out) <= self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odds_sum_to_100_percent() {
        assert_eq!(DROP_ODDS.iter().sum::<u64>(), 100_000);
        assert_eq!(BOSS_ODDS.iter().sum::<u64>(), 100_000);
        assert_eq!(HERO_ODDS.iter().sum::<u64>(), 100_000);
        assert!(CRAFT_ODDS.iter().all(|t| t.iter().sum::<u64>() == 100_000));
    }

    #[test]
    fn every_item_design_has_its_own_name() {
        let mut names = std::collections::HashSet::new();
        for stage in (1..=REALMS.len() as u32 * STAGES_PER_REALM).step_by(STAGES_PER_REALM as usize) {
            for (kind, rarity) in (0..TYPES as u8).flat_map(|k| (0..RARITIES as u8).map(move |r| (k, r))) {
                let i = Rng::new(&[0; 32], 0).item(kind, theme_of(stage) as u8, rarity, stage);
                assert_eq!(i.realm(), realm_of(stage));
                names.insert(i.name());
            }
        }
        assert_eq!(names.len(), 1440);
    }

    #[test]
    fn an_item_is_named_after_the_last_realm_of_its_theme() {
        let realm = |theme, level| Rng::new(&[0; 32], 0).item(0, theme, 0, level).realm();
        assert_eq!((realm(0, 1), realm(0, 100), realm(0, 101)), (0, 0, 10));
        // Second time round.
        assert_eq!((realm(3, 230), realm(3, 231), realm(4, 10_000)), (18, 3, 19));
        // Never been there.
        assert_eq!((realm(4, 1), realm(4, 0)), (4, 4));
    }

    #[test]
    fn stage_curve_is_strictly_increasing() {
        assert!((1..MAX_STAGE).all(|s| stage_req(s + 1) > stage_req(s)));
    }

    #[test]
    fn work_scales_with_hunted_time() {
        let tries = |secs| {
            let mut total = 0;
            for claim in 0..40 {
                let mut w = Work::hunt(&[0; 32], &[7; 20], claim, secs);
                total += (0..).find(|n| w.check(*n)).unwrap() + 1;
            }
            total / 40
        };
        let (one, four) = (tries(1), tries(4));
        assert!(four > one * 2, "{one} vs {four}");
    }

    /// `cargo test --release -p skyechain work_speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn work_speed() {
        let mut w = Work::hunt(&[0; 32], &[7; 20], 0, 1 << 40);
        let t = std::time::Instant::now();
        (0..2000).for_each(|n| {
            w.check(n);
        });
        println!("{:?} per hash", t.elapsed() / 2000);
    }
}
