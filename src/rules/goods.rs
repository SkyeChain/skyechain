//! Things that stack: shards, materials and consumables. Each has a number that the chain stores, so only add at the end.
use super::*;

/// Common, rare, and from the boss.
pub const GRADES: usize = 3;
pub const MATERIAL: u8 = THEMES as u8;
pub const CONSUMABLE: u8 = MATERIAL + (REALMS.len() * GRADES) as u8;
pub const GOODS: usize = CONSUMABLE as usize + CONSUMABLES.len();

/// What the party finds in each place of `REALMS`.
const MATERIALS: [[&str; GRADES]; REALMS.len()] = [
    ["Heartroot", "Amber Resin", "Treant's Acorn"],
    ["Grave Dust", "Soul Wick", "Lich Phylactery"],
    ["Cinder Coal", "Dragon Scale", "Wyrm Heart"],
    ["Rime Crystal", "Frozen Tear", "Giant's Icicle"],
    ["Cloud Silk", "Bottled Storm", "Titan Spark"],
    ["Black Pearl", "Siren Shell", "Drowned Crown"],
    ["Brass Cog", "Mainspring", "Kiln Core"],
    ["Sunglass", "Scarab Wing", "Eclipse Disc"],
    ["Glow Spore", "Dream Cap", "Queen's Mycelium"],
    ["Bison Horn", "Thunder Feather", "Storm Hoof"],
    ["Golden Barley", "Giant Pumpkin Seed", "Barley Crown"],
    ["Quartz Sliver", "Prism Eye", "Triple Geode"],
    ["Cherry Petal", "Fox Mask", "Ninth Bell"],
    ["Bog Reed", "Leech Vial", "Sunken Candle"],
    ["Torn Page", "Living Ink", "Last Chapter"],
    ["Tarred Rope", "Gold Doubloon", "Captain's Cannonball"],
    ["Obsidian Flake", "Molten Ingot", "Fourfold Hammerhead"],
    ["Moon Dew", "Moth Silk", "Empress Lantern"],
    ["Bone Meal", "Titan Tooth", "Titan Knuckle"],
    ["Void Thread", "Dead Star", "Sleepless Eye"],
];

/// What a tonic makes better.
pub const TONICS: usize = 4;
pub const TONIC_NAMES: [&str; TONICS] = ["power", "gold", "experience", "drops"];
/// Seconds of hunting a player may have in store of one tonic.
pub const MAX_TONIC: u64 = 24 * 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Percent more of `TONIC_NAMES[kind]` for this many seconds of hunting.
    Tonic { kind: usize, pct: u64, secs: u64 },
    /// Experience for one hero.
    Tome(u64),
    /// Points of win chance for the next boss.
    Draught(u64),
    /// One free upgrade for an item up to this rarity.
    Whetstone(u8),
    /// Moves an item to another set.
    Rune(u8),
    /// The party can challenge a boss again at once.
    Salts,
    /// Summons a hero of at least this rank.
    Scroll(u8),
}

/// How to make a consumable: gold, and how many of which (realm, grade).
type Recipe = (u64, &'static [(usize, usize, u64)]);
struct Consumable {
    name: &'static str,
    effect: Effect,
    recipe: Recipe,
}
const fn made(name: &'static str, effect: Effect, gold: u64, from: &'static [(usize, usize, u64)]) -> Consumable {
    Consumable { name, effect, recipe: (gold, from) }
}
const fn tonic(kind: usize, pct: u64, minutes: u64) -> Effect {
    Effect::Tonic { kind, pct, secs: minutes * 60 }
}
use Effect::*;
const CONSUMABLES: &[Consumable] = &[
    made("Lesser Might Tonic", tonic(0, 10, 30), 50, &[(0, 0, 10), (2, 0, 10)]),
    made("Might Tonic", tonic(0, 20, 60), 500, &[(9, 0, 20), (2, 1, 4), (9, 1, 4)]),
    made("Grand Might Tonic", tonic(0, 30, 120), 5000, &[(18, 1, 8), (2, 2, 2), (18, 2, 2)]),
    made("Lesser Fortune Tonic", tonic(1, 20, 30), 50, &[(1, 0, 10), (5, 0, 10)]),
    made("Fortune Tonic", tonic(1, 40, 60), 500, &[(15, 0, 20), (5, 1, 4), (15, 1, 4)]),
    made("Grand Fortune Tonic", tonic(1, 80, 120), 5000, &[(10, 1, 8), (15, 2, 2), (5, 2, 2)]),
    made("Lesser Wisdom Tonic", tonic(2, 20, 30), 50, &[(3, 0, 10), (4, 0, 10)]),
    made("Wisdom Tonic", tonic(2, 40, 60), 500, &[(14, 0, 20), (3, 1, 4), (8, 1, 4)]),
    made("Grand Wisdom Tonic", tonic(2, 80, 120), 5000, &[(14, 1, 8), (8, 2, 2), (3, 2, 2)]),
    made("Lesser Luck Tonic", tonic(3, 20, 30), 50, &[(0, 0, 10), (12, 0, 10)]),
    made("Luck Tonic", tonic(3, 40, 60), 500, &[(17, 0, 20), (12, 1, 4), (7, 1, 4)]),
    made("Grand Luck Tonic", tonic(3, 80, 120), 5000, &[(17, 1, 8), (12, 2, 2), (17, 2, 2)]),
    made("Novice Tome", Tome(2_000), 50, &[(0, 0, 10), (1, 0, 10)]),
    made("Veteran Tome", Tome(20_000), 500, &[(8, 0, 20), (1, 1, 4), (14, 1, 4)]),
    made("Master Tome", Tome(200_000), 5000, &[(19, 1, 8), (14, 2, 2), (1, 2, 2)]),
    made("Brave Draught", Draught(10), 50, &[(2, 0, 10), (10, 0, 10)]),
    made("Hero Draught", Draught(20), 500, &[(13, 0, 20), (0, 1, 4), (13, 1, 4)]),
    made("Titan Draught", Draught(35), 5000, &[(16, 1, 8), (13, 2, 2), (10, 2, 2)]),
    made("Rough Whetstone", Whetstone(1), 50, &[(6, 0, 10), (3, 0, 10)]),
    made("Fine Whetstone", Whetstone(3), 500, &[(16, 0, 20), (6, 1, 4), (11, 1, 4)]),
    made("Perfect Whetstone", Whetstone(5), 5000, &[(16, 1, 8), (6, 2, 2), (11, 2, 2)]),
    made("Verdant Rune", Rune(0), 1000, &[(0, 1, 4), (0, 2, 1)]),
    made("Hollow Rune", Rune(1), 1000, &[(13, 1, 4), (1, 2, 1)]),
    made("Ember Rune", Rune(2), 1000, &[(7, 1, 4), (7, 2, 1)]),
    made("Frost Rune", Rune(3), 1000, &[(11, 1, 4), (11, 2, 1)]),
    made("Skye Rune", Rune(4), 1000, &[(4, 1, 4), (4, 2, 1)]),
    made("Smelling Salts", Salts, 50, &[(4, 0, 10), (7, 0, 10)]),
    made("Summon Ticket", Scroll(0), 400, &[(11, 0, 20), (18, 0, 20)]),
    made("Silver Scroll", Scroll(3), 2000, &[(19, 0, 20), (17, 1, 4), (10, 1, 4)]),
    made("Golden Scroll", Scroll(5), 10_000, &[(19, 1, 8), (19, 2, 2), (9, 2, 2), (16, 2, 2)]),
];
/// Bosses drop these, and `Action::Summon` takes them before gold.
pub const TICKET: u8 = CONSUMABLE + 27;

pub fn material(realm: usize, grade: usize) -> u8 {
    MATERIAL + (realm * GRADES + grade) as u8
}
/// The realm and grade of a material.
pub fn origin(good: u8) -> Option<(usize, usize)> {
    (MATERIAL..CONSUMABLE).contains(&good).then(|| ((good - MATERIAL) as usize / GRADES, (good - MATERIAL) as usize % GRADES))
}
fn consumable(good: u8) -> Option<&'static Consumable> {
    CONSUMABLES.get(good.checked_sub(CONSUMABLE)? as usize)
}
pub fn effect(good: u8) -> Option<Effect> {
    consumable(good).map(|c| c.effect)
}
/// Gold, and how much of what, for one.
pub fn recipe(good: u8) -> Option<(u64, Vec<(u8, u64)>)> {
    let (gold, from) = consumable(good)?.recipe;
    Some((gold, from.iter().map(|(r, g, n)| (material(*r, *g), *n)).collect()))
}
pub fn good_name(good: u8) -> String {
    match (origin(good), consumable(good)) {
        (Some((r, g)), _) => MATERIALS[r][g].into(),
        (_, Some(c)) => c.name.into(),
        _ => THEME_NAMES.get(good as usize).map_or("Nothing".into(), |t| format!("{t} Shard")),
    }
}
/// How rare it is, as the rarity of an item. What it costs to make says it for a consumable.
pub fn good_rarity(good: u8) -> u8 {
    match (origin(good), recipe(good)) {
        (Some((_, g)), _) => [0, 2, 4][g],
        (_, Some((gold, _))) => [50, 400, 500, 2000, 5000].iter().filter(|c| gold > **c).count() as u8,
        _ => 0,
    }
}
pub fn good_help(good: u8) -> String {
    match (origin(good), effect(good)) {
        (Some((r, 2)), _) => format!("From the {} and, rarely, hunting in {}", REALMS[r].boss, REALMS[r].name),
        (Some((r, _)), _) => format!("From hunting in {}", REALMS[r].name),
        (_, Some(Tonic { kind, pct, secs })) => format!("+{pct}% {} for {} minutes of hunting", TONIC_NAMES[kind], secs / 60),
        (_, Some(Tome(xp))) => format!("{},000 experience for one hero", xp / 1000),
        (_, Some(Draught(n))) => format!("+{n}% win chance against the next boss"),
        (_, Some(Whetstone(r))) => format!("One free upgrade for gear up to {}", RARITY_NAMES[r as usize]),
        (_, Some(Rune(t))) => format!("Moves a piece of gear to the {} set", THEME_NAMES[t as usize]),
        (_, Some(Salts)) => "Challenge a boss again at once".into(),
        (_, Some(Scroll(0))) => "Summons a hero".into(),
        (_, Some(Scroll(r))) => format!("Summons a hero of rank {} or better", RANK_NAMES[r as usize]),
        _ => "For crafting and upgrades".into(),
    }
}

/// What a craft of this tier takes besides shards and gold: from the realm its gear will be named after.
pub fn craft_extra(tier: u8, theme: u8, level: u32) -> Option<(u8, u64)> {
    let realm = made_in(theme, level);
    [None, Some((material(realm, 1), 4)), Some((material(realm, 2), 2))][tier as usize]
}
/// Materials from breaking an item apart.
pub fn scraps(i: &Item) -> (u8, u64) {
    let good = material(i.realm(), (i.rarity >= 3) as usize);
    (good, if i.rarity >= 3 { i.rarity as u64 - 2 } else { i.rarity as u64 + 1 })
}

/// Kills for one, on average, of each grade.
pub const KILLS_PER_MATERIAL: [u64; GRADES] = [6, 60, 1200];
pub const KILLS_PER_CONSUMABLE: u64 = 300;

impl Rng {
    /// `n / per`, with the rest as a chance of one more.
    pub(super) fn share(&mut self, n: u64, per: u64) -> u64 {
        n / per + (self.below(per) < n % per) as u64
    }
    pub fn goods(&mut self, kills: u64, stage: u32) -> Vec<(u8, u64)> {
        let mut all: Vec<_> = (0..GRADES).map(|g| (material(realm_of(stage), g), self.share(kills, KILLS_PER_MATERIAL[g]))).collect();
        for _ in 0..self.share(kills, KILLS_PER_CONSUMABLE).min(MAX_DROPS) {
            let good = CONSUMABLE + self.below(CONSUMABLES.len() as u64) as u8;
            // Nine in ten of the better ones turn out to be the plain thing.
            let plain = good_rarity(good) >= 2 && self.below(10) > 0;
            all.push((if plain { material(realm_of(stage), 1) } else { good }, 1));
        }
        all.retain(|(_, n)| *n > 0);
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goods_have_names_and_every_material_has_a_use() {
        let names: std::collections::HashSet<String> = (0..GOODS as u8).map(good_name).collect();
        assert_eq!((names.len(), GOODS), (95, 95));
        assert!(!names.contains("Nothing"));
        assert_eq!((good_name(TICKET), good_name(GOODS as u8)), ("Summon Ticket".into(), "Nothing".into()));
        let used: std::collections::HashSet<u8> = (CONSUMABLE..GOODS as u8).flat_map(|g| recipe(g).unwrap().1).map(|(m, _)| m).collect();
        let idle: Vec<String> = (MATERIAL..CONSUMABLE).filter(|m| !used.contains(m)).map(good_name).collect();
        assert!(idle.is_empty(), "nothing needs {idle:?}");
        assert!((0..=u8::MAX).all(|g| good_rarity(g) < RARITIES as u8 && !good_help(g).is_empty()));
    }

    #[test]
    fn hunting_finds_what_the_rates_say() {
        let mut found = std::collections::BTreeMap::new();
        for id in 0..4000 {
            Rng::new(&[7; 32], id).goods(30, 15).into_iter().for_each(|(g, n)| *found.entry(g).or_insert(0) += n);
        }
        // 120,000 kills in the second realm.
        let near = |good, want: u64| assert!(found[&good].abs_diff(want) * 5 < want, "{}: {}", good_name(good), found[&good]);
        near(material(1, 0), 20_000);
        near(material(1, 1), 2_000 + 230);
        near(material(1, 2), 100);
        assert!(found.keys().all(|g| origin(*g).is_none_or(|(r, _)| r == 1)));
    }
}
