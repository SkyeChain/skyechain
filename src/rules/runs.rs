//! Boss runs: bosses already beaten come back one after another, each with odds and a prize shown before the fight.
//! Every win adds to the loot of the run, a loss empties it, and the guild may stop and take it at any time.
use super::*;

/// The rules that brought boss runs.
pub const RUN_RULES: u16 = 3;
/// Seconds of claimed hunting for a key, which pays for one run. Hunting costs proof of work, so a farm of accounts
/// gains nothing here. In the `progression` test, one key an hour moved the median best stage of 8 players with
/// 4 hours a day by 27% at day 30 and 12% at day 60; of 3 who play day and night by 10% at day 7 and 6% at day 30.
pub const KEY_HUNT: u64 = 3600;
pub const MAX_KEYS: u64 = 8;
/// Most bosses in one run.
pub const MAX_RUN: usize = 10;
/// Win chances and prizes, each as likely as the others. With these, stopping after any fixed number of wins earns
/// at most 85% of what weighing each offer does.
pub const RUN_ODDS: [u8; 4] = [60, 70, 80, 90];
pub const RUN_PRIZES: [u8; 4] = [1, 2, 4, 8];
/// Points of win chance lost for each boss beaten on the run.
pub const RUN_TIRES: u8 = 3;
/// How many stages back a boss can come from: once through every realm.
const RUN_REACH: u64 = STAGES_PER_REALM as u64 * REALMS.len() as u64;

/// A boss that waits on a run.
#[derive(Clone, Copy, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Foe {
    pub stage: u32,
    /// Win chance in percent.
    pub odds: u8,
    /// How many times over it leaves the goods of a boss.
    pub prize: u8,
}

/// Where a guild stands with its runs.
#[derive(Clone, Debug, Default, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Run {
    /// Seconds hunted towards keys, those at hand included.
    pub hunted: u64,
    /// Bosses beaten on this run, whose loot is still at stake.
    pub won: Vec<Foe>,
    /// The next one.
    pub foe: Option<Foe>,
    /// A roll is under way: for the first boss, or for the fight with `foe`.
    pub busy: bool,
}

impl Run {
    pub fn keys(&self) -> u64 {
        self.hunted / KEY_HUNT
    }
    /// Whether a run has been started and not ended.
    pub fn on(&self) -> bool {
        self.busy || self.foe.is_some() || !self.won.is_empty()
    }
    pub fn loot(&self) -> u64 {
        self.won.iter().map(|f| f.prize as u64).sum()
    }
    /// Whether a guild that has reached stage `best` can have this.
    pub fn sound(&self, best: u32) -> bool {
        let fits = |f: &Foe| (1..best).contains(&f.stage) && RUN_PRIZES.contains(&f.prize) && f.odds <= RUN_ODDS[3];
        self.hunted <= MAX_KEYS * KEY_HUNT
            && self.won.len() + self.foe.iter().len() <= MAX_RUN
            && self.won.iter().chain(&self.foe).all(fits)
    }
}

impl Rng {
    /// The next boss for a guild that has reached stage `best`, which must be 2 or more.
    pub fn foe(&mut self, best: u32, wins: usize) -> Foe {
        let beaten = best as u64 - 1;
        Foe {
            stage: (beaten - self.below(beaten.min(RUN_REACH))) as u32,
            odds: RUN_ODDS[self.below(4) as usize] - RUN_TIRES * wins as u8,
            prize: RUN_PRIZES[self.below(4) as usize],
        }
    }
}
