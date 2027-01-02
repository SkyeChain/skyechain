//! Everything that is stored on chain or sent in a transaction.
use std::collections::BTreeMap;

use borsh::{BorshDeserialize, BorshSerialize};
use malachite_ed25519::{PrivateKey, PublicKey, Signature};

use crate::rules::{Crate, Foe, Hero, Item, Talents, PARTY, PERKS, TONICS};
use crate::state::{address, sha, Addr, Hash};

#[derive(Clone, Debug, Default, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Account {
    pub addr: Addr,
    pub name: String,
    pub nonce: u64,
    pub gold: u64,
    pub xp: u64,
    pub stage: u32,
    /// Highest unlocked stage.
    pub best: u32,
    /// Unix seconds; hunting before this is already paid.
    pub hunt_from: u64,
    /// The weakest the party has been since `hunt_from`, so borrowed gear cannot be used retroactively.
    pub hunt: Team,
    /// The weakest it has been since `next_from`. Takes over once claims have paid up to there.
    pub next: Team,
    pub next_from: u64,
    pub claims: u64,
    pub kills: u64,
    pub boss_at: u64,
    /// Heroes on duty. They are also listed in `heroes`.
    pub party: [Option<u64>; PARTY],
    pub heroes: Vec<u64>,
    pub bag: Vec<u64>,
    /// Shards, materials and consumables. Holds no zeroes.
    pub goods: BTreeMap<u8, u64>,
    /// What the party has drunk: percent, and seconds of hunting left.
    pub tonics: [(u64, u64); TONICS],
    /// Points added to the next boss challenge.
    pub draught: u64,
    /// Must stay last, see there.
    pub talents: Talents,
}

impl Account {
    pub fn has(&self, good: u8) -> u64 {
        self.goods.get(&good).copied().unwrap_or(0)
    }
    pub fn gain(&mut self, good: u8, n: u64) {
        if n > 0 {
            *self.goods.entry(good).or_default() += n;
        }
    }
    pub fn spend(&mut self, good: u8, n: u64) -> Result<(), &'static str> {
        match self.has(good).checked_sub(n).ok_or("not enough materials")? {
            0 => self.goods.remove(&good),
            left => self.goods.insert(good, left),
        };
        Ok(())
    }
    /// What its tonics add to a hunt of `secs`, in percent spread over all of it. Uses up what was drunk.
    pub fn sip(&mut self, secs: u64) -> [u64; TONICS] {
        std::array::from_fn(|k| {
            let (pct, left) = &mut self.tonics[k];
            let used = secs.min(*left);
            *left -= used;
            (*pct * used).checked_div(secs).unwrap_or(0)
        })
    }
}

/// What a party is capable of.
#[derive(Clone, Copy, Debug, Default, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Team {
    pub power: u64,
    /// Summed perk percentages, indexed by `Perk`.
    pub perks: [u64; PERKS],
}

impl Team {
    pub fn weakest(&self, other: &Team) -> Team {
        Team { power: self.power.min(other.power), perks: std::array::from_fn(|i| self.perks[i].min(other.perks[i])) }
    }
}

/// Anything with an owner that can be traded.
#[derive(Clone, Debug, PartialEq)]
pub enum Asset {
    Item(Item),
    Hero(Hero),
    Crate(Crate),
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Auction {
    pub id: u64,
    /// An item, a hero or a crate.
    pub asset: u64,
    pub seller: Addr,
    pub min: u64,
    /// Zero means no buyout.
    pub buyout: u64,
    pub bid: u64,
    pub bidder: Option<Addr>,
    pub end: u64,
}

/// An atomic swap. The giver's side is in escrow until accepted, cancelled or expired.
#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Offer {
    pub id: u64,
    pub from: Addr,
    /// `None` is open to anyone.
    pub to: Option<Addr>,
    pub give: Vec<u64>,
    pub give_gold: u64,
    pub want: Vec<u64>,
    pub want_gold: u64,
    pub end: u64,
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Validator {
    pub owner: Addr,
    pub keys: ValidatorKeys,
    pub stake: u64,
    /// Consecutive blocks without this validator's signature.
    pub missed: u32,
    pub jailed: bool,
    /// The height it was jailed at.
    pub jailed_at: u64,
    /// Caught double-signing. Permanent for these keys.
    pub banned: bool,
    pub blocks: u64,
    /// When each recent spell of skipped turns began. Signing a block ends a spell, so an outage is one.
    pub skips: Vec<u64>,
    pub skipping: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct ValidatorKeys {
    pub consensus: [u8; 32],
    pub vrf: [u8; 32],
}

/// A member of the active set for one block.
#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Active {
    pub owner: Addr,
    pub keys: ValidatorKeys,
    pub power: u64,
}

/// Who may sign blocks. Until the signers vote to open staking, that is by invitation, one vote each.
#[derive(Clone, Debug, Default, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Council {
    /// Anyone may stake to sign, weighted by stake. Never closes again.
    pub open: bool,
    /// Players who may stake while signing is by invitation.
    pub invited: Vec<Addr>,
    /// Invited players who staked and took their place. Only they vote. Being offline does not lose
    /// a seat for a week, or knocking signers off the network would hand the vote to the rest.
    pub seats: Vec<Addr>,
    pub ballots: Vec<Ballot>,
    /// When someone last lost their seat for skipping turns.
    pub turned_out: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Ballot {
    pub motion: Motion,
    pub yes: Vec<Addr>,
}

#[derive(Clone, Copy, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum Motion {
    Admit(Addr),
    Remove(Addr),
    /// Let anyone stake to sign.
    Open,
    /// Play by the next rules, two days from now. Programs that do not know them stop there.
    Upgrade(u16),
}

impl Council {
    /// Forget votes from players who no longer hold a seat.
    pub fn tidy(&mut self) {
        for b in &mut self.ballots {
            b.yes.retain(|a| self.seats.contains(a));
        }
        self.ballots.retain(|b| !b.yes.is_empty());
    }
    /// The last seat stays, because nobody would be left to fill the others.
    pub fn expel(&mut self, who: &Addr) -> Result<(), &'static str> {
        if self.seats == [*who] {
            return Err("the last signer cannot be removed");
        }
        self.invited.retain(|a| a != who);
        self.seats.retain(|a| a != who);
        self.ballots.retain(|b| b.motion != Motion::Remove(*who));
        self.tidy();
        Ok(())
    }
}

/// A committed roll waiting for a beacon nobody could know when it was submitted.
#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Pending {
    pub id: u64,
    pub addr: Addr,
    pub kind: Roll,
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum Roll {
    Loot {
        kills: u64,
        stage: u32,
    },
    Boss {
        stage: u32,
        chance: u64,
    },
    /// `parts` are the type and realm of each melted item.
    Forge {
        rarity: u8,
        parts: [(u8, u8); 3],
        level: u32,
    },
    Craft {
        kind: u8,
        theme: u8,
        tier: u8,
        level: u32,
    },
    Summon {
        n: u8,
        /// The lowest rank that can come.
        floor: u8,
    },
    /// The first boss of a run.
    Foe,
    /// The fight with the boss that waits on a run.
    Fight,
    /// What these bosses of a run left.
    Spoils(Vec<Foe>),
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum Expiry {
    Auction(u64),
    Offer(u64),
    Unbond { owner: Addr, gold: u64 },
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Meta {
    pub chain: Hash,
    pub height: u64,
    pub time_ms: u64,
    pub last_block: Hash,
    pub beacon: Hash,
    pub next_id: u64,
    /// All gold in existence, wherever it sits.
    pub supply: u64,
    pub players: u64,
    /// The rules in force.
    pub rules: u16,
    /// Agreed on: new rules, and the first block that follows them.
    pub upgrade: Option<(u16, u64)>,
}

impl Meta {
    pub fn now(&self) -> u64 {
        self.time_ms / 1000
    }
    /// The rules this block has to follow.
    pub fn rules_at(&self, height: u64) -> u16 {
        self.upgrade.filter(|(_, from)| height >= *from).map_or(self.rules, |(rules, _)| rules)
    }
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum Action {
    Register {
        name: String,
        work: u64,
    },
    Claim {
        secs: u64,
        work: u64,
    },
    Stage(u32),
    Boss,
    Party([Option<u64>; PARTY]),
    Equip {
        hero: u64,
        item: u64,
    },
    Unequip {
        hero: u64,
        slot: u8,
    },
    Summon(u8),
    /// Raise a hero one rank by consuming two others of the same rank.
    Ascend {
        hero: u64,
        food: [u64; 2],
    },
    /// Turn heroes into experience for another.
    Sacrifice {
        hero: u64,
        food: Vec<u64>,
    },
    /// Melt three items of one rarity into one of the next.
    Forge([u64; 3]),
    Craft {
        kind: u8,
        theme: u8,
        tier: u8,
    },
    Upgrade(u64),
    Salvage(Vec<u64>),
    Sell(Vec<u64>),
    Send {
        to: Addr,
        gold: u64,
    },
    Offer {
        to: Option<Addr>,
        give: Vec<u64>,
        give_gold: u64,
        want: Vec<u64>,
        want_gold: u64,
    },
    Accept(u64),
    Withdraw(u64),
    Auction {
        asset: u64,
        min: u64,
        buyout: u64,
        secs: u64,
    },
    Bid {
        auction: u64,
        gold: u64,
    },
    Unlist(u64),
    /// `proof` signs the owner's address with the consensus key, so nobody can bond a stranger's key.
    Bond {
        gold: u64,
        keys: ValidatorKeys,
        proof: [u8; 64],
    },
    Unbond(u64),
    Unjail,
    /// Agree to a change of signers, or take that back.
    Vote {
        motion: Motion,
        yes: bool,
    },
    /// Make this many of a consumable.
    Brew {
        good: u8,
        count: u64,
    },
    /// Use up a consumable, on one of your heroes or items if it needs one.
    Use {
        good: u8,
        on: u64,
    },
    /// Put goods in a crate, which can be sold and traded like an item.
    Pack {
        good: u8,
        count: u64,
    },
    Unpack(u64),
    /// One more rank of a talent.
    Learn(u8),
    /// Give all talents back for their points.
    Forget,
    Run(RunStep),
}

#[derive(Clone, Copy, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum RunStep {
    /// Spend a key on a new boss run.
    Start,
    Fight,
    /// End the run and keep its loot.
    Take,
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Tx {
    pub key: [u8; 32],
    pub nonce: u64,
    pub action: Action,
    pub sig: [u8; 64],
}

pub const MAX_TX_BYTES: usize = 1024;

impl Tx {
    fn message(chain: &Hash, key: &[u8; 32], nonce: u64, action: &Action) -> Vec<u8> {
        borsh::to_vec(&("skyechain/tx/v1", chain, key, nonce, action)).unwrap()
    }
    pub fn sign(chain: &Hash, key: &PrivateKey, nonce: u64, action: Action) -> Tx {
        let public = *key.public_key().as_bytes();
        let sig = key.sign(&Self::message(chain, &public, nonce, &action)).to_bytes();
        Tx { key: public, nonce, action, sig }
    }
    pub fn verify(&self, chain: &Hash) -> bool {
        PublicKey::from_bytes(self.key)
            .is_ok_and(|k| k.verify(&Self::message(chain, &self.key, self.nonce, &self.action), &Signature::from_bytes(self.sig)).is_ok())
    }
    pub fn from(&self) -> Addr {
        address(&self.key)
    }
    pub fn id(&self) -> Hash {
        sha(&[&borsh::to_vec(self).unwrap()])
    }
}

/// A player's word that a newcomer is no flood. It only travels between nodes; no block holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Pass {
    pub key: [u8; 32],
    pub sig: [u8; 64],
}

impl Pass {
    fn message(chain: &Hash, guest: &Addr) -> Vec<u8> {
        borsh::to_vec(&("skyechain/pass/v1", chain, guest)).unwrap()
    }
    pub fn sign(chain: &Hash, key: &PrivateKey, guest: &Addr) -> Pass {
        Pass { key: *key.public_key().as_bytes(), sig: key.sign(&Self::message(chain, guest)).to_bytes() }
    }
    pub fn verify(&self, chain: &Hash, guest: &Addr) -> bool {
        PublicKey::from_bytes(self.key).is_ok_and(|k| k.verify(&Self::message(chain, guest), &Signature::from_bytes(self.sig)).is_ok())
    }
}

pub fn bond_message(chain: &Hash, owner: &Addr, keys: &ValidatorKeys) -> Vec<u8> {
    borsh::to_vec(&("skyechain/bond/v1", chain, owner, keys)).unwrap()
}

/// What happened, for the UI. Not part of consensus state.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Joined {
        who: Addr,
    },
    Hunt {
        who: Addr,
        kills: u64,
        gold: u64,
        xp: u64,
        shards: u64,
        theme: u8,
    },
    Loot {
        who: Addr,
        item: Item,
        sold: Option<u64>,
    },
    Boss {
        who: Addr,
        stage: u32,
        won: bool,
    },
    /// A fight on a boss run.
    Run {
        who: Addr,
        foe: Foe,
        won: bool,
    },
    /// The loot of a boss run, each piece of gear with what it sold for if the bag was full.
    Spoils {
        who: Addr,
        goods: Vec<(u8, u64)>,
        items: Vec<(Item, Option<u64>)>,
    },
    Forged {
        who: Addr,
        item: Item,
    },
    Summoned {
        who: Addr,
        hero: Hero,
    },
    Ascended {
        who: Addr,
        hero: Hero,
    },
    Paid {
        from: Addr,
        to: Addr,
        gold: u64,
    },
    Found {
        who: Addr,
        goods: Vec<(u8, u64)>,
    },
    Traded {
        from: Addr,
        to: Addr,
    },
    Outbid {
        who: Addr,
        asset: u64,
        gold: u64,
    },
    Sold {
        seller: Addr,
        buyer: Addr,
        asset: Asset,
        gold: u64,
    },
    Unsold {
        seller: Addr,
        asset: u64,
    },
    Slashed {
        who: Addr,
        gold: u64,
    },
    Jailed {
        who: Addr,
    },
    Admitted {
        who: Addr,
    },
    Removed {
        who: Addr,
    },
    /// Lost their seat for skipping turns.
    Skipped {
        who: Addr,
    },
    Opened,
    /// New rules were agreed on, from this block.
    Upgrading {
        rules: u16,
        from: u64,
    },
}

#[derive(Clone, Debug, BorshSerialize, BorshDeserialize)]
pub struct Genesis {
    pub name: String,
    pub time_ms: u64,
    pub founders: Vec<Founder>,
    /// Whether anyone may stake to sign from the start.
    pub open: bool,
}

#[derive(Clone, Debug, BorshSerialize, BorshDeserialize)]
pub struct Founder {
    pub addr: Addr,
    pub name: String,
    pub gold: u64,
    pub stake: u64,
    pub keys: ValidatorKeys,
}

impl Genesis {
    /// The chain id: every signature on the network commits to it.
    pub fn id(&self) -> Hash {
        sha(&[b"skyechain/genesis", &borsh::to_vec(self).unwrap()])
    }
}
