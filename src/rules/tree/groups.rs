//! Every constellation and bridge of the tree. A new number here is a hard fork.
use super::*;

const SWORD: Boon = Weapon(0);
const AXE: Boon = Weapon(1);
const SPEAR: Boon = Weapon(2);
const DAGGER: Boon = Weapon(3);
const BOW: Boon = Weapon(4);
const STAFF: Boon = Weapon(5);
const HAMMER: Boon = Weapon(6);
/// Nothing more.
pub(super) const NONE: (Boon, i64) = (Might, 0);

/// Five for each branch, in the order they open.
pub static TREE_GROUPS: [Group; GROUPS] = [
    // War
    group(
        "The Vanguard",
        0,
        [
            ("First In", Might, 2),
            ("Marching Songs", Champion, 5),
            ("Shield Wall", Might, 2),
            ("Scars", Slayer, 2),
            ("Standard Bearer", Champion, 5),
            ("Drumbeat", Might, 2),
            ("Weak Spots", Slayer, 2),
            ("Wedge", Might, 2),
        ],
        [
            ("Captain's Oath", (Champion, 40), NONE),
            ("Siege Ladders", (Slayer, 10), (BossShards, 25)),
            ("Lead From the Front", (Champion, 100), (Might, -20)),
        ],
    ),
    group(
        "Blades",
        1,
        [
            ("Whetted Edge", SWORD, 5),
            ("Quick Hands", DAGGER, 5),
            ("Heavy Swing", AXE, 5),
            ("Feint", DAGGER, 5),
            ("Cleave", AXE, 5),
            ("Riposte", SWORD, 5),
            ("Footwork", Might, 2),
            ("Bladesong", SWORD, 5),
        ],
        [
            ("Assassin's Debt", (DAGGER, 30), (Like(KeenEyes), 3)),
            ("Lumberjack's Reach", (AXE, 30), (Like(CarefulHands), 5)),
            ("One Thousand Cuts", (SWORD, 60), (Kin, 30)),
        ],
    ),
    group(
        "The Long Reach",
        2,
        [
            ("Steady Aim", BOW, 5),
            ("Braced", SPEAR, 5),
            ("Fletching", BOW, 5),
            ("Long Haft", SPEAR, 5),
            ("High Ground", Might, 2),
            ("Phalanx", SPEAR, 5),
            ("Volley", BOW, 5),
            ("Patience", Like(NightWatch), 6),
        ],
        [
            ("Dragoon's Leap", (SPEAR, 30), (Slayer, 10)),
            ("Split Arrow", (BOW, 30), (Like(NightWatch), 30)),
            ("Never Touched", (Variety, 15), (Like(LongTables), -5)),
        ],
    ),
    group(
        "Giant's Grave",
        3,
        [
            ("Bone Map", Slayer, 2),
            ("Grave Goods", BossShards, 8),
            ("Tall Tales", Slayer, 2),
            ("Climbing Hooks", Like(SecondWind), 1),
            ("Trophy Wall", BossShards, 8),
            ("Rope and Tar", Might, 2),
            ("Short Breath", Like(SecondWind), 1),
            ("Marrow", Champion, 5),
        ],
        [
            ("Second Helping", (Trophies, 1), NONE),
            ("No Rest", (Like(SecondWind), 5), NONE),
            ("Kingsbane", (Slayer, 30), (Like(NightWatch), -30)),
        ],
    ),
    group(
        "The Last Stand",
        4,
        [
            ("Matching Colours", Sets, 3),
            ("Brothers in Arms", Kin, 3),
            ("Family Armour", Sets, 3),
            ("Old Soldiers", Might, 2),
            ("One Banner", Kin, 3),
            ("Many Tongues", Variety, 1),
            ("Mixed Company", Variety, 1),
            ("Stubborn", Might, 2),
        ],
        [("Heirlooms", (Sets, 15), NONE), ("Odd Company", (Variety, 5), NONE), ("Hold the Gate", (Might, 50), (Like(SecondWind), -20))],
    ),
    // Fortune
    group(
        "The Counting House",
        0,
        [
            ("Loose Change", Like(CoinSense), 1),
            ("Ledger", Like(CoinSense), 1),
            ("Haggling", Like(SilverTongue), 4),
            ("Small Print", Like(CoinSense), 1),
            ("Interest", Like(CoinSense), 1),
            ("Pawnbroker", Like(SilverTongue), 4),
            ("Coin Purse", Like(DeepPockets), 2),
            ("Audit", Like(CoinSense), 1),
        ],
        [
            ("Golden Rule", (Like(CoinSense), 8), NONE),
            ("Fence", (Like(SilverTongue), 20), (Like(DeepPockets), 5)),
            ("Midas", (Like(CoinSense), 25), (Might, -50)),
        ],
    ),
    group(
        "The Lucky Few",
        3,
        [
            ("Four Leaves", Like(KeenEyes), 1),
            ("Rabbit's Foot", Like(KeenEyes), 1),
            ("Loaded Dice", Materials, 4),
            ("Magpie", Like(KeenEyes), 1),
            ("Beachcomber", Materials, 4),
            ("Sixth Sense", Like(KeenEyes), 1),
            ("Side Pouch", Like(DeepPockets), 2),
            ("Wishing Well", Like(KeenEyes), 1),
        ],
        [
            ("Finders Keepers", (Like(KeenEyes), 8), NONE),
            ("Gatherers", (Materials, 25), NONE),
            ("Fortune's Fool", (Like(KeenEyes), 20), (Like(DeepPockets), -30)),
        ],
    ),
    group(
        "The Road East",
        2,
        [
            ("Pack Mules", Like(DeepPockets), 3),
            ("Waystones", Like(NightWatch), 6),
            ("Saddlebags", Like(DeepPockets), 3),
            ("Spice Route", Like(SilverTongue), 4),
            ("Campfire", Like(NightWatch), 6),
            ("Bazaar", Like(CoinSense), 1),
            ("Night Caravan", Like(NightWatch), 6),
            ("Tolls", Like(CoinSense), 1),
        ],
        [
            ("Caravanserai", (Like(NightWatch), 60), NONE),
            ("Bottomless Bag", (Like(DeepPockets), 25), NONE),
            ("The Long Haul", (Like(NightWatch), 180), (Like(SecondWind), -10)),
        ],
    ),
    group(
        "Dragon's Hoard",
        4,
        [
            ("Sleeping Dragon", BossShards, 8),
            ("Tiptoe", Like(KeenEyes), 1),
            ("Hoard Sense", Like(CoinSense), 1),
            ("Gem Cutter", Materials, 4),
            ("Scale Collector", BossShards, 8),
            ("Bright Things", Like(CoinSense), 1),
            ("Deep Caves", Materials, 4),
            ("Egg Thief", Slayer, 2),
        ],
        [
            ("Dragon's Share", (Trophies, 1), (BossShards, 20)),
            ("Hidden Door", (Like(KeenEyes), 5), (Materials, 10)),
            ("Steal the Hoard", (Like(TreasureHunters), 1), (Like(SecondWind), -15)),
        ],
    ),
    group(
        "The Gilded Court",
        1,
        [
            ("Fine Manners", Like(OpenGates), 1),
            ("Patrons", Like(CoinSense), 1),
            ("Guest List", Like(LongTables), 1),
            ("Silk Gloves", Like(SilverTongue), 4),
            ("Banquet", Like(LongTables), 1),
            ("Favours", AscendFee, 2),
            ("Royal Seal", Like(CoinSense), 1),
            ("Masquerade", AscendFee, 2),
        ],
        [
            ("Knighthood", (AscendFee, 15), NONE),
            ("Open Purse", (Like(OpenGates), 8), NONE),
            ("Coronation", (Champion, 60), (Like(OpenGates), -15)),
        ],
    ),
    // Lore
    group(
        "The Old Library",
        0,
        [
            ("Bookworm", Like(OldStories), 1),
            ("Margin Notes", Like(OldStories), 1),
            ("Cartographer", Like(FieldNotes), 4),
            ("Candlelight", Like(OldStories), 1),
            ("Lost Pages", Like(OldStories), 1),
            ("Bestiary", Like(FieldNotes), 4),
            ("Ink and Quill", Like(FieldNotes), 4),
            ("Recital", Like(OldStories), 1),
        ],
        [
            ("Living Memory", (Like(OldStories), 8), NONE),
            ("Naturalist", (Like(FieldNotes), 20), NONE),
            ("Forbidden Shelf", (Like(OldStories), 25), (Might, -50)),
        ],
    ),
    group(
        "The Circle",
        1,
        [
            ("Kindling", STAFF, 5),
            ("Runes", STAFF, 5),
            ("Chant", STAFF, 5),
            ("Focus", Might, 2),
            ("Ley Line", STAFF, 5),
            ("Familiar", Like(OldStories), 1),
            ("Warding", STAFF, 5),
            ("Moonwater", Tonics, 3),
        ],
        [("Archmage", (STAFF, 30), NONE), ("Alembic", (Tonics, 15), NONE), ("Become the Storm", (STAFF, 60), (Like(LongTables), -10))],
    ),
    group(
        "The Summoner's Gate",
        3,
        [
            ("Chalk Lines", Like(OpenGates), 1),
            ("Spare Beds", Like(LongTables), 1),
            ("Invitation", Like(OpenGates), 1),
            ("Bunk Room", Like(LongTables), 1),
            ("Echoes", SoulXp, 6),
            ("Second Table", Like(LongTables), 1),
            ("Distant Voices", SoulXp, 6),
            ("Wide Doors", Like(OpenGates), 1),
        ],
        [
            ("Great Hall", (Like(LongTables), 15), NONE),
            ("Soul Lantern", (SoulXp, 30), NONE),
            ("Heroes' Call", (Like(Legends), 1), (Like(OpenGates), -20)),
        ],
    ),
    group(
        "Star Road",
        2,
        [
            ("Stargazer", Like(OldStories), 1),
            ("Compass", Like(NightWatch), 6),
            ("Comet Tail", Like(OldStories), 1),
            ("North Star", Might, 2),
            ("Constellations", Variety, 1),
            ("Eclipse", Slayer, 2),
            ("Zodiac", Variety, 1),
            ("Night Sky", Like(NightWatch), 6),
        ],
        [
            ("Written in Stars", (Like(OldStories), 10), NONE),
            ("Conjunction", (Variety, 5), NONE),
            ("Touch the Sky", (Might, 40), (Like(OldStories), 8)),
        ],
    ),
    group(
        "The Ancestors",
        4,
        [
            ("Family Tree", SoulXp, 6),
            ("Remembrance", Like(OldStories), 1),
            ("Honours", AscendFee, 2),
            ("Ancient Names", SoulXp, 6),
            ("Rites", AscendFee, 2),
            ("Relic", Champion, 5),
            ("Vigil", Like(NightWatch), 6),
            ("Bloodline", Champion, 5),
        ],
        [
            ("Rite of Passage", (AscendFee, 15), (SoulXp, 10)),
            ("Lineage", (Kin, 20), NONE),
            ("Return of the King", (Champion, 120), (Variety, -10)),
        ],
    ),
    // Craft
    group(
        "The Workshop",
        0,
        [
            ("Sharp Tools", Like(CarefulHands), 3),
            ("Tidy Bench", Like(CarefulHands), 3),
            ("Scrap Bin", Like(NothingWasted), 3),
            ("Measure Twice", CraftCost, 1),
            ("Cut Once", CraftCost, 1),
            ("Offcuts", Like(NothingWasted), 3),
            ("Apprentice", Like(CarefulHands), 3),
            ("Journeyman", Like(CarefulHands), 3),
        ],
        [
            ("Thrift", (CraftCost, 5), NONE),
            ("Magnetism", (Like(CarefulHands), 20), NONE),
            ("Take It All Apart", (Like(NothingWasted), 20), (Like(SilverTongue), 30)),
        ],
    ),
    group(
        "The Great Forge",
        1,
        [
            ("Bellows", HAMMER, 5),
            ("Anvil Song", HAMMER, 5),
            ("Quench", Like(HotCoals), 1),
            ("Tongs", ForgeFee, 6),
            ("White Heat", Like(HotCoals), 1),
            ("Iron Will", HAMMER, 5),
            ("Slag", ForgeFee, 6),
            ("Hammerfall", HAMMER, 5),
        ],
        [
            ("Runesmith", (HAMMER, 30), (Like(HotCoals), 2)),
            ("Everburning", (Like(HotCoals), 6), NONE),
            ("Heart of the Mountain", (HAMMER, 60), (Like(NightWatch), -20)),
        ],
    ),
    group(
        "The Still Room",
        2,
        [
            ("Clean Glass", Like(StrongBrew), 6),
            ("Slow Boil", Tonics, 3),
            ("Bitter Herbs", Like(StrongBrew), 6),
            ("Corks", Tonics, 3),
            ("Vintage", Like(StrongBrew), 6),
            ("Reduction", Tonics, 3),
            ("Mushroom Cellar", Materials, 4),
            ("Herb Garden", Materials, 4),
        ],
        [
            ("Cellar Master", (Like(StrongBrew), 40), NONE),
            ("Proof Spirit", (Tonics, 15), NONE),
            ("Liquid Courage", (Tonics, 40), (Like(SecondWind), -10)),
        ],
    ),
    group(
        "The Armoury",
        3,
        [
            ("Buckles", Sets, 3),
            ("Polish", Like(HotCoals), 1),
            ("Tailoring", Sets, 3),
            ("Rivets", Might, 2),
            ("Fitted Plate", Might, 2),
            ("Oilcloth", Like(HotCoals), 1),
            ("Engraving", Champion, 5),
            ("Gilding", Champion, 5),
        ],
        [
            ("Matching Set", (Sets, 15), NONE),
            ("Parade Ready", (Might, 15), NONE),
            ("Walking Fortress", (Sets, 50), (Like(DeepPockets), -20)),
        ],
    ),
    group(
        "The Inventor's Dream",
        4,
        [
            ("Blueprints", CraftCost, 1),
            ("Cogs", Like(CarefulHands), 3),
            ("Springs", CraftCost, 1),
            ("Lenses", Like(KeenEyes), 1),
            ("Clockwork", Like(SecondWind), 1),
            ("Prototype", Like(HotCoals), 1),
            ("Black Powder", Slayer, 2),
            ("Perpetual Motion", Like(NightWatch), 6),
        ],
        [
            ("Second Draft", (CraftCost, 5), NONE),
            ("Automaton", (Like(NightWatch), 45), NONE),
            ("Magnum Opus", (Like(Masterwork), 1), (Like(HotCoals), -10)),
        ],
    ),
];

/// Between War and Fortune, Fortune and Lore, Lore and Craft, Craft and War: three small ones and a notable one.
pub(super) static BRIDGES: [([Small; 3], Large); 4] = [
    (
        [("Spoils of War", Like(CoinSense), 1), ("Hired Swords", Might, 2), ("Bounty Board", Slayer, 2)],
        ("Mercenary King", (Might, 15), (Like(CoinSense), 8)),
    ),
    (
        [("Rare Books", Like(OldStories), 1), ("Treasure Maps", Like(KeenEyes), 1), ("Auctioneer", Like(SilverTongue), 4)],
        ("Curator", (Like(KeenEyes), 6), (Like(OldStories), 6)),
    ),
    (
        [("Alchemy", Tonics, 3), ("Written Recipes", Like(CarefulHands), 3), ("Star Metal", Like(HotCoals), 1)],
        ("Philosopher's Stone", (Materials, 20), (Like(CarefulHands), 20)),
    ),
    (
        [("Field Repairs", Like(HotCoals), 1), ("Weapon Racks", Sets, 3), ("War Machines", Slayer, 2)],
        ("Quartermaster", (Sets, 10), (Might, 15)),
    ),
];
