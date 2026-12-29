//! The places a party travels through. Ten stages in each, over and over, each time harder.
use super::{Item, RARITIES};

pub struct Realm {
    pub name: &'static str,
    pub boss: &'static str,
    /// Which of the item themes drops here.
    pub theme: u8,
    /// First half of the name of the gear made here, by rarity.
    pub gear: [&'static str; RARITIES],
}
const fn realm(name: &'static str, boss: &'static str, theme: u8, gear: [&'static str; RARITIES]) -> Realm {
    Realm { name, boss, theme, gear }
}
pub const REALMS: &[Realm] = &[
    realm("Verdant Vale", "Elder Treant", 0, ["Mossy", "Thornwood", "Amberleaf", "Wildheart", "Elderbloom", "Worldroot"]),
    realm("Hollow Crypt", "Lich King", 1, ["Rusted", "Gravebound", "Soulfire", "Nightveil", "Lichlord's", "Deathless"]),
    realm("Ember Wastes", "Cinder Dragon", 2, ["Sooty", "Cinderforged", "Magmaheart", "Hellbrand", "Phoenix", "Sunfall"]),
    realm("Frostspire", "Glacier Giant", 3, ["Frosted", "Icebound", "Glacial", "Aurora", "Wintercrown", "Everfrost"]),
    realm("Skye Citadel", "Storm Titan", 4, ["Zephyr", "Stormlit", "Starsilver", "Seraphic", "Skyebound", "Infinity"]),
    realm("Sunken Reef", "Crown Below", 3, ["Saltworn", "Coralbound", "Pearlescent", "Tidecaller", "Leviathan", "Abyssal"]),
    realm("Clockwork Foundry", "Walking Kiln", 2, ["Brass", "Riveted", "Gearwound", "Steamforged", "Overclocked", "Perpetual"]),
    realm("Sunscorched Dunes", "Sun-Eater", 2, ["Sandworn", "Duneglass", "Scarab", "Mirage", "Sunking's", "Solar"]),
    realm("Fungal Deep", "Spore Queen", 1, ["Moldering", "Sporewoven", "Glowcap", "Dreamspore", "Sporequeen's", "Overgrown"]),
    realm("Thunder Steppe", "Storm Bison", 4, ["Windswept", "Galehide", "Stormhoof", "Thundering", "Skybreaker", "Tempest"]),
    realm("Harvest Fields", "Barley King", 0, ["Strawbound", "Barleycorn", "Applewood", "Scarecrow's", "Harvestmoon", "Bountiful"]),
    realm("Crystal Hollows", "Threefold Geode", 3, ["Quartz", "Geode", "Amethyst", "Prismatic", "Diamondheart", "Kaleidoscope"]),
    realm("Blossom Shrine", "Lady of the Nine Bells", 0, ["Petalwood", "Lanternlit", "Cherrywood", "Foxfire", "Ninebell", "Everspring"]),
    realm("Plague Marsh", "Sinking Parish", 1, ["Mired", "Leechbone", "Miasmic", "Plaguebearer", "Blightlord's", "Pestilent"]),
    realm("Forgotten Library", "Last Archivist", 1, ["Dogeared", "Inkstained", "Runebound", "Illuminated", "Archivist's", "Unwritten"]),
    realm("Pirate Skyport", "Cannon Captain", 4, ["Barnacled", "Buccaneer", "Cannonproof", "Cutthroat", "Admiral's", "Treasured"]),
    realm("Obsidian Forge", "Fourfold Hammer", 2, ["Ashen", "Basalt", "Obsidian", "Riftforged", "Fourhammer", "Volcanic"]),
    realm("Moonlit Garden", "Moon Moth Empress", 0, ["Dewlit", "Mothwing", "Silverleaf", "Moonpetal", "Nightbloom", "Fullmoon"]),
    realm("Titan's Graveyard", "Reassembled Titan", 3, ["Bleached", "Marrowcarved", "Ribbound", "Gravetusk", "Titanbone", "Colossal"]),
    realm("Starless Rift", "Sleepless Sovereign", 4, ["Dimmed", "Voidtouched", "Eyeless", "Eldritch", "Nebula", "Starless"]),
];
pub const STAGES_PER_REALM: u32 = 10;

/// The place of this stage in `REALMS`.
pub fn realm_of(stage: u32) -> usize {
    ((stage.max(1) - 1) / STAGES_PER_REALM) as usize % REALMS.len()
}
/// The theme of what drops on this stage.
pub fn theme_of(stage: u32) -> usize {
    REALMS[realm_of(stage)].theme as usize
}

/// The latest realm of this theme on the way to this stage.
pub fn made_in(theme: u8, stage: u32) -> usize {
    let last = (stage.max(1) as usize - 1) / STAGES_PER_REALM as usize;
    let mut way = (0..=last).rev().take(REALMS.len()).map(|r| r % REALMS.len());
    // Crafted from shards that were traded in from further on.
    way.find(|r| REALMS[*r].theme == theme).unwrap_or(theme as usize)
}

impl Item {
    /// The place in `REALMS` this was made. Its name, picture and scraps come from there; sets go by the theme.
    pub fn realm(&self) -> usize {
        made_in(self.theme, self.level)
    }
}
