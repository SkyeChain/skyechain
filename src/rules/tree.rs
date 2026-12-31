//! The great tree: what grows from the four branches once their grand talents are learned. Rules 2 and later.
//! Twenty constellations of eleven talents, five to a branch, and four bridges between neighbouring branches.
use borsh::{BorshDeserialize, BorshSerialize};

use super::{Talent::*, *};
use crate::types::Account;

mod groups;
pub use groups::TREE_GROUPS;
use groups::{BRIDGES, NONE};

/// The first number of a talent in the tree; the ones before it are the trunk.
pub const TREE: usize = TALENTS;
pub const GROUPS: usize = 20;
/// Talents in one constellation: eight small ones, two notable ones and a keystone.
pub const GROUP: usize = 11;
pub const BRIDGE: usize = 4;
/// Every talent there is. An action names one with a single byte, so there is no room for more.
pub const ALL_TALENTS: usize = TREE + NODES;
const NODES: usize = GROUPS * GROUP + BRANCHES.len() * BRIDGE;
/// Points a constellation must hold before its keystone opens.
pub const KEYSTONE_AT: u64 = 30;
/// Square root of a guild's experience for each point it earns on top of the others.
pub const RENOWN: u64 = 100;
/// The rules that brought all this.
pub const TREE_RULES: u16 = 2;

/// What a talent in the tree adds to. Whatever makes the party win more counts in tenths of a percent: gear grows with
/// the stage it drops on, so a little more power goes a long way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boon {
    /// The same as a talent of the trunk.
    Like(Talent),
    /// Tenths. Power of the party.
    Might,
    /// Tenths. The chance to beat a boss.
    Slayer,
    /// Tenths. Power of heroes with this weapon.
    Weapon(u8),
    /// Tenths. Power of the strongest hero of the party.
    Champion,
    /// Tenths. Power for each kind of weapon in the party.
    Variety,
    /// Tenths. Power of a full party that shares one weapon.
    Kin,
    /// Tenths. On top of the bonus for wearing a set.
    Sets,
    Tonics,
    BossShards,
    Trophies,
    Materials,
    CraftCost,
    ForgeFee,
    AscendFee,
    SoulXp,
}
use Boon::*;

/// Name, what it adds to, and how much with each rank.
type Small = (&'static str, Boon, i64);
/// Name, what it gives, and what else it does. A keystone's price is often the second one.
type Large = (&'static str, (Boon, i64), (Boon, i64));
pub struct Group {
    pub name: &'static str,
    /// Which of `SHAPES` it has.
    pub shape: usize,
    small: [Small; 8],
    /// Two notable ones and the keystone.
    large: [Large; 3],
}
const fn group(name: &'static str, shape: usize, small: [Small; 8], large: [Large; 3]) -> Group {
    Group { name, shape, small, large }
}

/// Which talents of a constellation lead to each one; any of them will do. The first is the way in.
pub const SHAPES: [[&[u8]; GROUP]; 5] = [
    // A kite.
    [&[], &[0], &[0], &[0], &[1], &[2], &[3], &[5], &[4, 7], &[6, 7], &[8, 9]],
    // A ring.
    [&[], &[0, 3], &[0, 4], &[1, 5], &[2, 6], &[3, 7], &[4, 7], &[5, 6], &[3], &[4], &[7]],
    // A river with two arms.
    [&[], &[0], &[1], &[2], &[2], &[3], &[4], &[1], &[5], &[6, 7], &[8, 9]],
    // A ladder.
    [&[], &[0], &[0], &[1, 4], &[2, 3], &[3, 6], &[4, 5], &[5, 6], &[7, 5], &[7, 6], &[7]],
    // A crown.
    [&[], &[0], &[0], &[1], &[2], &[0], &[5], &[6], &[3, 7], &[4, 7], &[7]],
];

/// Where a talent of the tree sits: its constellation and place in it, or its bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Group(usize, usize),
    Bridge(usize, usize),
}
pub fn place(t: usize) -> Option<Place> {
    let n = t.checked_sub(TREE)?;
    match n.checked_sub(GROUPS * GROUP) {
        None => Some(Place::Group(n / GROUP, n % GROUP)),
        Some(n) if n < BRANCHES.len() * BRIDGE => Some(Place::Bridge(n / BRIDGE, n % BRIDGE)),
        _ => None,
    }
}
const fn in_group(group: usize, n: usize) -> usize {
    TREE + group * GROUP + n
}
const fn on_bridge(bridge: usize, n: usize) -> usize {
    TREE + GROUPS * GROUP + bridge * BRIDGE + n
}

pub struct Node {
    pub name: &'static str,
    /// What each rank adds, and what else it does if anything.
    pub boons: [(Boon, i64); 2],
    pub ranks: u8,
    /// Points for each rank.
    pub price: u64,
}
/// A talent of the tree.
pub fn node(t: usize) -> Option<Node> {
    let small = |(name, boon, step): Small| Node { name, boons: [(boon, step), NONE], ranks: 5, price: 1 };
    let large = |(name, a, b): Large, price| Node { name, boons: [a, b], ranks: 1, price };
    Some(match place(t)? {
        Place::Group(g, n) if n < 8 => small(TREE_GROUPS[g].small[n]),
        Place::Group(g, n) => large(TREE_GROUPS[g].large[n - 8], if n == GROUP - 1 { 15 } else { 5 }),
        Place::Bridge(b, n) if n < 3 => small(BRIDGES[b].0[n]),
        Place::Bridge(b, _) => large(BRIDGES[b].1, 10),
    })
}

/// Name and ranks of any talent, tree or not.
pub fn title(t: usize) -> Option<(&'static str, u8)> {
    TALENT_INFO.get(t).map(|i| (i.name, i.ranks)).or_else(|| node(t).map(|n| (n.name, n.ranks)))
}

/// The talents that lead to one of the tree. Knowing any of them is enough.
pub fn leads_to(t: usize) -> Vec<usize> {
    match place(t) {
        // The ways into a constellation: from the trunk, from others of its branch, or over a bridge.
        Some(Place::Group(g, 0)) => {
            let (b, first) = (g / 5, g - g % 5);
            match g % 5 {
                0 => vec![b * BRANCH + BRANCH - 1],
                1 => vec![in_group(first, 8), on_bridge((b + 3) % 4, 1)],
                2 => vec![in_group(first, 9), on_bridge(b, 0)],
                n => vec![in_group(first, 10), in_group(first + n - 2, 10)],
            }
        }
        Some(Place::Group(g, n)) => SHAPES[TREE_GROUPS[g].shape][n].iter().map(|k| in_group(g, *k as usize)).collect(),
        // Between the third constellation of its branch and the second of the next one.
        Some(Place::Bridge(b, 0)) => vec![in_group(b * 5 + 2, 0), on_bridge(b, 1)],
        Some(Place::Bridge(b, 1)) => vec![in_group((b + 1) % 4 * 5 + 1, 0), on_bridge(b, 0)],
        Some(Place::Bridge(b, 2)) => vec![on_bridge(b, 0), on_bridge(b, 1)],
        Some(Place::Bridge(b, _)) => vec![on_bridge(b, 2)],
        None => vec![],
    }
}

/// Ranks learned of every talent. The tree is only written once something in it is known, so an account from before
/// it reads and writes the same bytes as ever. That needs the talents to be the last thing in a stored account.
#[derive(Clone, Debug, PartialEq)]
pub struct Talents([u8; ALL_TALENTS]);

impl Default for Talents {
    fn default() -> Self {
        Talents([0; ALL_TALENTS])
    }
}
impl std::ops::Index<usize> for Talents {
    type Output = u8;
    fn index(&self, t: usize) -> &u8 {
        &self.0[t]
    }
}
impl std::ops::IndexMut<usize> for Talents {
    fn index_mut(&mut self, t: usize) -> &mut u8 {
        &mut self.0[t]
    }
}
impl Talents {
    pub fn trunk(&self) -> &[u8] {
        &self.0[..TREE]
    }
    pub fn tree(&self) -> &[u8] {
        &self.0[TREE..]
    }
    /// Whether no talent has more ranks than there are.
    pub fn sound(&self) -> bool {
        let trunk = self.trunk().iter().zip(&TALENT_INFO).all(|(n, t)| *n <= t.ranks);
        trunk && (TREE..ALL_TALENTS).all(|t| self[t] <= node(t).map_or(0, |i| i.ranks))
    }
}
impl BorshSerialize for Talents {
    fn serialize<W: std::io::Write>(&self, w: &mut W) -> std::io::Result<()> {
        let end = self.0.iter().rposition(|n| *n > 0).map_or(0, |n| n + 1);
        w.write_all(&self.0[..end.max(TREE)])
    }
}
impl BorshDeserialize for Talents {
    fn deserialize_reader<R: std::io::Read>(r: &mut R) -> std::io::Result<Self> {
        let mut t = Self::default();
        r.read_exact(&mut t.0[..TREE])?;
        let mut end = TREE;
        while end < ALL_TALENTS {
            match r.read(&mut t.0[end..])? {
                0 => break,
                n => end += n,
            }
        }
        // One way to write each: what was left out must not be there as zeroes either.
        if end > TREE && t.0[end - 1] == 0 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(t)
    }
}

impl Account {
    /// All the tree adds to one thing.
    pub fn boon(&self, what: Boon) -> i64 {
        let known = self.talents.tree().iter().enumerate().filter(|(_, ranks)| **ranks > 0);
        let of = |(n, ranks): (usize, &u8)| {
            let boons = node(TREE + n).map_or([NONE; 2], |t| t.boons);
            boons.iter().filter(|(b, _)| *b == what).map(|(_, step)| step * *ranks as i64).sum::<i64>()
        };
        known.map(of).sum()
    }
    /// Points spent in one constellation.
    pub fn spent_in_group(&self, g: usize) -> u64 {
        (0..GROUP).map(|n| in_group(g, n)).map(|t| self.talents[t] as u64 * node(t).map_or(0, |i| i.price)).sum()
    }
    pub(super) fn spent_in_tree(&self) -> u64 {
        self.talents.tree().iter().enumerate().map(|(n, r)| *r as u64 * node(TREE + n).map_or(0, |i| i.price)).sum()
    }
    /// The next rank of a talent of the tree, or why it is not open. Leaves out whether there are points for it.
    pub fn may_grow(&self, t: usize) -> Result<Node, &'static str> {
        let info = node(t).ok_or("no such talent")?;
        if self.talents[t] >= info.ranks {
            return Err("that talent is complete");
        }
        if !leads_to(t).iter().any(|from| self.talents[*from] > 0) {
            return Err("learn a talent next to it first");
        }
        if matches!(place(t), Some(Place::Group(g, n)) if n == GROUP - 1 && self.spent_in_group(g) < KEYSTONE_AT) {
            return Err("learn more of that constellation first");
        }
        Ok(info)
    }
}

/// What `n` of something does, in words.
pub fn words(boon: Boon, n: i64) -> String {
    let (sign, n) = (if n < 0 { "-" } else { "+" }, n.abs());
    let tenths = if n % 10 == 0 { (n / 10).to_string() } else { format!("{}.{}", n / 10, n % 10) };
    let less = if sign == "+" { "less" } else { "more" };
    match boon {
        Like(SecondWind) => format!("{n} seconds {less} rest between bosses"),
        Like(NightWatch) if sign == "-" => format!("Hunting piles up {n} minutes shorter"),
        Like(DeepPockets) => format!("{sign}{n} places in your bag"),
        Like(LongTables) => format!("Room for {n} {} heroes", if sign == "+" { "more" } else { "fewer" }),
        Like(OpenGates) => format!("Summoning costs {n}% {less} gold"),
        Like(HotCoals) => format!("Upgrades cost {n}% {less}"),
        Like(Legends) => "The lowest rank you can summon is one higher".into(),
        Like(t) => TALENT_INFO[t as usize].what.replace("+#", &format!("{sign}{n}")).replace('#', &n.to_string()),
        Might => format!("{sign}{tenths}% party power"),
        Slayer => format!("{sign}{tenths}% to win against bosses"),
        Weapon(w) => format!("{sign}{tenths}% power of {} heroes", TYPE_NAMES[w as usize].to_lowercase()),
        Champion => format!("{sign}{tenths}% power of your strongest hero"),
        Variety => format!("{sign}{tenths}% party power for each kind of weapon in it"),
        Kin => format!("{sign}{tenths}% party power while all four share a weapon"),
        Sets => format!("{sign}{tenths}% power of heroes who wear a set"),
        Tonics => format!("Tonics are {n}% stronger"),
        BossShards => format!("{sign}{n}% shards from bosses"),
        Trophies => format!("Bosses leave {n} more trophy"),
        Materials => format!("{sign}{n}% materials from hunting"),
        CraftCost => format!("Crafting costs {n}% {less}"),
        ForgeFee => format!("Forging costs {n}% {less}"),
        AscendFee => format!("Raising a hero's rank costs {n}% {less}"),
        SoulXp => format!("{sign}{n}% experience from sacrificed heroes"),
    }
}

/// `n` with this many percent more or, below zero, less.
pub fn more(n: u64, pct: i64) -> u64 {
    n * (100 + pct).max(0) as u64 / 100
}
/// The same in tenths of a percent.
pub fn finely(n: u64, tenths: i64) -> u64 {
    n * (1000 + tenths).max(0) as u64 / 1000
}
/// A price with this many percent off, rounded up.
pub fn less(n: u64, pct: i64) -> u64 {
    (n * (100 - pct).max(0) as u64).div_ceil(100)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn everything_in_the_tree_can_be_reached_and_says_what_it_does() {
        assert_eq!(ALL_TALENTS, 256, "one for each value of a byte");
        let mut known: HashSet<usize> = (0..TREE).collect();
        while let Some(t) = (TREE..ALL_TALENTS).find(|t| !known.contains(t) && leads_to(t.to_owned()).iter().any(|f| known.contains(f))) {
            known.insert(t);
        }
        assert_eq!(known.len(), ALL_TALENTS);
        // Learning one thing after another, as a player does, fills all of it.
        let mut a = Account::default();
        (0..TREE).for_each(|t| a.talents[t] = TALENT_INFO[t].ranks);
        while let Some(t) = (TREE..ALL_TALENTS).find(|t| a.may_grow(*t).is_ok()) {
            a.talents[t] += 1;
        }
        assert!(a.talents.sound() && (TREE..ALL_TALENTS).all(|t| a.talents[t] == node(t).unwrap().ranks));
        assert_eq!(a.spent(), 166 + 20 * 65 + 4 * 25);
        let trunk = TALENT_INFO.iter().map(|t| t.name);
        let names: HashSet<&str> = trunk.chain((TREE..ALL_TALENTS).map(|t| node(t).unwrap().name)).collect();
        assert_eq!(names.len(), ALL_TALENTS);
        for (boon, n) in (TREE..ALL_TALENTS).flat_map(|t| node(t).unwrap().boons).filter(|(_, n)| *n != 0) {
            let says = words(boon, n);
            assert!(says.contains(|c: char| c.is_ascii_digit()) || boon == Like(Legends), "{says}");
            assert!(!says.contains('#') && (n > 0 || !says.contains('+')), "{says}");
        }
    }

    #[test]
    fn an_account_without_the_tree_is_stored_as_before() {
        let mut a = Account::default();
        a.talents[3] = 7;
        let old = borsh::to_vec(&a).unwrap();
        assert_eq!(old[old.len() - TREE..], *a.talents.trunk());
        assert_eq!(borsh::from_slice::<Account>(&old).unwrap(), a);
        for t in [TREE, 90, ALL_TALENTS - 1] {
            a.talents[t] = 1;
            let new = borsh::to_vec(&a).unwrap();
            assert_eq!(new.len(), old.len() + t + 1 - TREE);
            assert_eq!(borsh::from_slice::<Account>(&new).unwrap(), a);
        }
        // Neither padding nor anything past the last talent is let in.
        assert!(borsh::from_slice::<Account>(&[&old[..], &[0]].concat()).is_err());
        assert!(borsh::from_slice::<Account>(&[&old[..], &[1; ALL_TALENTS]].concat()).is_err());
        assert!(borsh::from_slice::<Account>(&old[..old.len() - 1]).is_err());
    }
}
