//! One node's copy of the ledger: storage, block building, block checking, and the mempool.
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use borsh::{BorshDeserialize, BorshSerialize};
use eyre::{bail, eyre, Result, WrapErr};
use malachite::app::types::core::Round;
use malachite_ed25519::PublicKey;
use redb::{Database, ReadOnlyTable, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};

use crate::bft::{Block, BlockId, Commit, ConsAddr, Evidence, Height, Keyring, Part, SignedBlock, ValidatorSet};
use crate::exec::*;
use crate::keys::{next_beacon, NodeKeys};
use crate::rules::*;
use crate::state::*;
use crate::types::*;

mod audit;
mod blocks;
mod pool;
pub use audit::{audit, Nothing};
use pool::Limiter;
const STATE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("state");
const BLOCKS: TableDefinition<u64, &[u8]> = TableDefinition::new("blocks");
/// Blocks we have proposed or accepted at the current height, kept so a crash cannot make us
/// propose something different after a restart.
const DRAFTS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("drafts");
/// Who signed from which height on, so that older join codes keep working.
const SIGNERS: TableDefinition<u64, &[u8]> = TableDefinition::new("signers");
const KEEP_SIGNERS: u64 = 1000;
const LOCAL: TableDefinition<&str, &[u8]> = TableDefinition::new("local");

const MAX_BLOCK_TXS: usize = 400;
const MAX_BLOCK_BYTES: usize = 256 * 1024;
const MAX_EVIDENCE: usize = 4;
const MAX_ROUNDS_AHEAD: u32 = 10;
/// How far a block's clock may run ahead of ours.
const CLOCK_DRIFT_MS: u64 = 10_000;
/// About a day; enough for peers that were offline overnight.
const KEEP_BLOCKS: u64 = 20_000;
const POOL_MAX: usize = 4000;
const POOL_PER_PLAYER: usize = 16;
const POOL_SECONDS: u64 = 90;
const REPEAT_SECONDS: u64 = 10;

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub struct Disk(ReadOnlyTable<&'static [u8], &'static [u8]>);

impl Read for Disk {
    fn get_raw(&self, k: &[u8]) -> Option<Vec<u8>> {
        // A node that cannot read its own state must stop, not vote.
        self.0.get(k).expect("cannot read chain state").map(|v| v.value().to_vec())
    }
    fn range(&self, from: &[u8], to: &[u8]) -> Vec<Kv> {
        self.0
            .range(from..to)
            .expect("cannot read chain state")
            .map(|e| e.map(|(k, v)| (k.value().to_vec(), v.value().to_vec())).expect("cannot read chain state"))
            .collect()
    }
}

impl Disk {
    /// Up to `n` entries after `after`, for streaming the whole state without loading it at once.
    pub fn page(&self, after: Option<&[u8]>, n: usize) -> Result<Vec<Kv>> {
        use std::ops::Bound::*;
        let from = after.map_or(Unbounded, Excluded);
        let all = self.0.range((from, Unbounded))?;
        all.take(n).map(|e| e.map(|(k, v)| (k.value().to_vec(), v.value().to_vec())).map_err(Into::into)).collect()
    }
}

/// The blocks this node still has.
pub struct Blocks(ReadOnlyTable<u64, &'static [u8]>);

impl Blocks {
    pub fn raw(&self, height: u64) -> Result<Option<Vec<u8>>> {
        Ok(self.0.get(height)?.map(|v| v.value().to_vec()))
    }
    pub fn first(&self) -> Result<Option<u64>> {
        Ok(self.0.first()?.map(|(k, _)| k.value()))
    }
}

struct Executed {
    writes: Writes,
    meta: Meta,
    events: Vec<Event>,
}

struct Pooled {
    tx: Tx,
    id: Hash,
    since: Instant,
    /// Sent from this machine, so we keep re-announcing it.
    own: bool,
}

/// Everything a new node needs to start from a recent height.
#[derive(BorshSerialize, BorshDeserialize)]
pub struct Tip {
    pub block: SignedBlock,
    pub commit: Commit,
}

pub struct Chain {
    db: Database,
    pub state: Disk,
    pub genesis: Genesis,
    pub meta: Meta,
    lt: LtHash,
    /// Validators of the next block.
    pub set: ValidatorSet,
    archive: bool,
    checked: BTreeMap<BlockId, Executed>,
    /// Blocks judged live at this height, good or bad, with their rounds.
    seen: BTreeMap<BlockId, u32>,
    /// The round consensus is in.
    pub round: u32,
    pool: Vec<Pooled>,
    /// From the player we joined through.
    pass: Option<Pass>,
    pool_state: (Writes, Meta),
    limiter: Limiter,
    /// Signed actions that just failed.
    refused: HashMap<Hash, Instant>,
    evidence: Vec<Evidence>,
    pub events: VecDeque<(u64, Event)>,
    pub event_count: u64,
    /// The newest rules this program can follow. Only tests change it.
    #[doc(hidden)]
    pub knows: u16,
}

/// Names a realm and its signers in 100 bits: 20 letters and digits, none of them easily confused.
pub fn join_code(chain: &Hash, signers: &[Active]) -> String {
    let h = sha(&[b"skyechain/join-code", chain, &borsh::to_vec(signers).unwrap()]);
    let n = u128::from_be_bytes(h[..16].try_into().unwrap());
    (0..20).map(|i| b"0123456789abcdefghjkmnpqrstvwxyz"[(n >> (i * 5)) as usize & 31] as char).collect()
}

impl Chain {
    pub fn exists(dir: &Path) -> bool {
        dir.join("chain.redb").exists()
    }

    /// Start a new ledger from genesis.
    pub fn create(dir: &Path, genesis: &Genesis, archive: bool) -> Result<Self> {
        let meta = Meta {
            chain: genesis.id(),
            height: 0,
            time_ms: genesis.time_ms,
            last_block: genesis.id(),
            beacon: sha(&[b"skyechain/first-beacon", &genesis.id()]),
            next_id: 0,
            supply: 0,
            players: 0,
            rules: FIRST_RULES,
            upgrade: None,
        };
        let empty = Nothing;
        let mut e = Exec::new(&empty, meta);
        e.genesis(genesis).map_err(|m| eyre!("bad genesis: {m}"))?;
        let kvs = e.s.writes.into_iter().filter_map(|(k, v)| Some((k, v?)));
        Self::import(dir, genesis, kvs, None, archive)
    }

    /// Start from someone else's state, which `join` has checked against the signed hash of it.
    pub fn import(dir: &Path, genesis: &Genesis, kvs: impl Iterator<Item = Kv>, tip: Option<Tip>, archive: bool) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join("chain.new");
        let _ = std::fs::remove_file(&tmp);
        let db = Database::create(&tmp)?;
        let mut lt = LtHash::default();
        let w = db.begin_write()?;
        {
            let mut t = w.open_table(STATE)?;
            for (k, v) in kvs {
                lt.mix(&k, &v, true);
                t.insert(&k[..], &v[..])?;
            }
            let mut l = w.open_table(LOCAL)?;
            l.insert("genesis", &borsh::to_vec(genesis)?[..])?;
            l.insert("lt", &borsh::to_vec(&lt)?[..])?;
            let mut b = w.open_table(BLOCKS)?;
            if let Some(tip) = tip {
                b.insert(tip.block.block.height, &borsh::to_vec(&tip)?[..])?;
            }
            w.open_table(DRAFTS)?;
            w.open_table(SIGNERS)?;
        }
        w.commit()?;
        drop(db);
        // Only a ledger that opens takes its place, and never the place of another.
        drop(Self::load(&tmp, archive)?);
        if Self::exists(dir) {
            bail!("there is already a ledger here");
        }
        std::fs::rename(tmp, dir.join("chain.redb"))?;
        Self::open(dir, archive)
    }

    pub fn open(dir: &Path, archive: bool) -> Result<Self> {
        Self::load(&dir.join("chain.redb"), archive)
    }

    fn load(file: &Path, archive: bool) -> Result<Self> {
        let db =
            Database::builder().set_cache_size(32 << 20).open(file).wrap_err("cannot open the ledger (is the game already running?)")?;
        let r = db.begin_read()?;
        let state = Disk(r.open_table(STATE)?);
        let local = r.open_table(LOCAL)?;
        let load = |k: &str| -> Result<Vec<u8>> { Ok(local.get(k)?.ok_or_else(|| eyre!("damaged ledger"))?.value().to_vec()) };
        let genesis: Genesis = borsh::from_slice(&load("genesis")?)?;
        let lt = borsh::from_slice(&load("lt")?)?;
        let pass = local.get("pass")?.and_then(|v| borsh::from_slice(v.value()).ok());
        let meta: Meta = state.get(K_META).ok_or_else(|| eyre!("damaged ledger"))?;
        if meta.chain != genesis.id() {
            bail!("this ledger belongs to a different network");
        }
        let set = ValidatorSet::new(&state.get::<Vec<Active>>(K_SET).ok_or_else(|| eyre!("damaged ledger"))?, meta.beacon);
        let mut c = Chain {
            db,
            state,
            genesis,
            lt,
            set,
            archive,
            pool_state: (Writes::new(), meta.clone()),
            meta,
            checked: BTreeMap::new(),
            seen: BTreeMap::new(),
            round: 0,
            pool: vec![],
            pass,
            limiter: Limiter::default(),
            refused: HashMap::new(),
            evidence: vec![],
            events: VecDeque::new(),
            event_count: 0,
            knows: RULES,
        };
        c.known(c.meta.height)?;
        c.recheck_pool();
        Ok(c)
    }

    /// Remember who vouched for us until we have registered, even over a restart.
    pub fn keep_pass(&mut self, p: Pass) -> Result<()> {
        let w = self.db.begin_write()?;
        w.open_table(LOCAL)?.insert("pass", &borsh::to_vec(&p)?[..])?;
        w.commit()?;
        self.pass = Some(p);
        Ok(())
    }

    /// Refuse to go past an upgrade this program has not had.
    fn known(&self, height: u64) -> Result<()> {
        match self.meta.rules_at(height) {
            r if r > self.knows => bail!("the realm plays by rules {r} from here, and this program knows them up to {}", self.knows),
            _ => Ok(()),
        }
    }

    /// Rules this program has and the realm does not, if `me` still has a vote to give for them.
    pub fn upgrade_to_ask(&self, me: &Addr) -> Option<u16> {
        let (next, c) = (self.meta.rules + 1, self.council());
        let voted = c.ballots.iter().any(|b| b.motion == Motion::Upgrade(next) && b.yes.contains(me));
        (next <= self.knows && self.meta.upgrade.is_none() && c.seats.contains(me) && !voted).then_some(next)
    }

    pub fn root(&self) -> Hash {
        self.lt.root()
    }

    pub fn tip(&self, height: u64) -> Option<Tip> {
        let t = self.db.begin_read().ok()?.open_table(BLOCKS).ok()?;
        let v = t.get(height).ok()??;
        borsh::from_slice(v.value()).ok()
    }

    pub fn first_block(&self) -> u64 {
        let first = || Some(self.db.begin_read().ok()?.open_table(BLOCKS).ok()?.first().ok()??.0.value());
        first().unwrap_or(1)
    }

    /// A consistent copy of the state as of the last block. redb readers do not block writers.
    pub fn snapshot(&self) -> Result<(Disk, Option<Tip>)> {
        Ok((Disk(self.db.begin_read()?.open_table(STATE)?), self.tip(self.meta.height)))
    }

    /// The signers a join code stands for, if this node has seen them.
    pub fn signers_of(&self, code: &str) -> Option<Vec<Active>> {
        let now = self.state.get::<Vec<Active>>(K_SET)?;
        if join_code(&self.meta.chain, &now) == code {
            return Some(now);
        }
        let t = self.db.begin_read().ok()?.open_table(SIGNERS).ok()?;
        let sets = t.iter().ok()?.rev().filter_map(|e| borsh::from_slice::<Vec<Active>>(e.ok()?.1.value()).ok());
        let mut sets = sets.filter(|s| join_code(&self.meta.chain, s) == code);
        sets.next()
    }
    pub fn join_code(&self) -> String {
        join_code(&self.meta.chain, &self.state.get::<Vec<Active>>(K_SET).unwrap_or_default())
    }

    /// State and blocks as of one moment, to read after letting go of the ledger.
    pub fn reader(&self) -> Result<(Disk, Blocks)> {
        let r = self.db.begin_read()?;
        Ok((Disk(r.open_table(STATE)?), Blocks(r.open_table(BLOCKS)?)))
    }

    pub fn account(&self, a: &Addr) -> Option<Account> {
        self.state.get(k_acc(a))
    }
    pub fn find(&self, name: &str) -> Option<Addr> {
        self.state.get([b"n/", name.to_ascii_lowercase().as_bytes()].concat())
    }
    pub fn item(&self, id: u64) -> Option<Item> {
        self.state.get(k_id("i/", id))
    }
    pub fn asset(&self, id: u64) -> Option<Asset> {
        asset(&self.state, id)
    }
    pub fn auctions(&self) -> Vec<Auction> {
        self.state.prefix(b"u/")
    }
    pub fn offers(&self) -> Vec<Offer> {
        self.state.prefix(b"o/")
    }
    pub fn council(&self) -> Council {
        self.state.get(K_COUNCIL).expect("corrupt chain state")
    }
    pub fn validator(&self, a: &Addr) -> Option<Validator> {
        self.state.get(k_val(a))
    }
    /// shortcut: scans every account, fine to ~100k players; add an on-chain index beyond that.
    pub fn leaders(&self, n: usize) -> Vec<Account> {
        let mut all: Vec<Account> = self.state.prefix(b"a/");
        all.sort_by_key(|a| std::cmp::Reverse((a.best, a.xp)));
        all.truncate(n);
        all
    }

    /// Apply raw writes without a block. Only for the randomised economy test.
    #[doc(hidden)]
    pub fn force_state(&mut self, writes: Writes) {
        self.lt.apply(&self.state, &writes);
        let w = self.db.begin_write().unwrap();
        {
            let mut t = w.open_table(STATE).unwrap();
            for (k, v) in &writes {
                match v {
                    Some(v) => t.insert(&k[..], &v[..]).unwrap(),
                    None => t.remove(&k[..]).unwrap(),
                };
            }
            w.open_table(LOCAL).unwrap().insert("lt", &borsh::to_vec(&self.lt).unwrap()[..]).unwrap();
        }
        w.commit().unwrap();
        self.state = Disk(self.db.begin_read().unwrap().open_table(STATE).unwrap());
        self.meta = self.state.get(K_META).unwrap();
    }

    /// Recount everything from scratch and compare with the running totals. Used by tests and
    /// `skyechain-node audit`.
    pub fn audit(&self) -> Result<()> {
        audit(&self.state)?;
        let mut lt = LtHash::default();
        self.state.range(b"", b"\xff").iter().for_each(|(k, v)| lt.mix(k, v, true));
        if lt != self.lt {
            bail!("state does not match its commitment");
        }
        Ok(())
    }
}
