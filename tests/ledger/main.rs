//! Drives the ledger block by block without a network, to check the rules and attack them.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use skyechain::bft::*;
use skyechain::chain::{now_ms, Chain};
use skyechain::exec::*;
use skyechain::keys::{NodeKeys, Wallet};
use skyechain::rules::*;
use skyechain::state::Read;
use skyechain::types::*;

use malachite::app::types::core::{Context, NilOrVal, Round};

mod consensus;
mod economy;
mod goods;
mod hunting;
mod runs;
mod talents;

struct World {
    _dir: tempfile::TempDir,
    c: Chain,
    keys: NodeKeys,
    /// Seconds the test clock runs ahead of real time.
    ahead: u64,
}

/// Find a proof of work on every core.
fn mine(job: impl Fn() -> Work + Sync) -> u64 {
    let (cores, found) = (std::thread::available_parallelism().unwrap().get() as u64, AtomicU64::new(u64::MAX));
    std::thread::scope(|s| {
        for i in 0..cores {
            let (job, found) = (&job, &found);
            s.spawn(move || {
                let mut job = job();
                let mut mine = (i..).step_by(cores as usize).take_while(|_| found.load(Relaxed) == u64::MAX);
                if let Some(n) = mine.find(|n| job.check(*n)) {
                    found.store(n, Relaxed);
                }
            });
        }
    });
    found.into_inner()
}

fn wallet(n: u8) -> Wallet {
    Wallet::from_seed([n; 32])
}

fn precommit(keys: &NodeKeys, chain: &[u8; 32], height: u64, round: u32, id: BlockId) -> SignedVote {
    let ring = Keyring { chain: *chain, key: keys.consensus.clone() };
    ring.signed_vote(Ctx.new_precommit(Height(height), Round::new(round), NilOrVal::Val(id), ConsAddr(keys.address())))
}

impl World {
    /// Anyone may stake.
    fn new() -> Self {
        Self::start(true)
    }
    fn start(open: bool) -> Self {
        Self::named("test", open)
    }
    fn named(realm: &str, open: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let keys = NodeKeys::from_seed([9; 32]);
        let founders =
            vec![Founder { addr: wallet(1).addr, name: "Founder".into(), gold: 1_000_000, stake: 1_000_000, keys: keys.public() }];
        // A genesis far in the past lets blocks carry any time we like without tripping the live clock.
        let g = Genesis { name: realm.into(), time_ms: now_ms() - 400 * 86_400_000, founders, open };
        let c = Chain::create(dir.path(), &g, true).unwrap();
        World { _dir: dir, c, keys, ahead: 0 }
    }
    fn time(&self) -> u64 {
        self.c.genesis.time_ms + self.ahead * 1000 + self.c.meta.height + 1
    }
    fn draft(&mut self, txs: Vec<Tx>) -> Block {
        // An absent validator's turn times out into the next round, as it would on a real network.
        let ours = |r: &u32| self.c.set.proposer(Height(self.c.meta.height + 1), Round::new(*r)).address == ConsAddr(self.keys.address());
        let round = (0..).find(ours).unwrap();
        let mut b = self.c.build(round, &self.keys).unwrap().block;
        b.time_ms = self.time();
        b.txs = txs;
        b
    }
    fn sign(&self, b: Block) -> SignedBlock {
        Keyring { chain: self.c.meta.chain, key: self.keys.consensus.clone() }.sign_block(b)
    }
    fn finish(&mut self, sb: SignedBlock) -> eyre::Result<()> {
        // Not live, because these tests try more bad blocks per round than a live node looks at.
        self.c.check(&sb, false)?;
        self.c.save_draft(&sb)?;
        let id = sb.block.id();
        let round = sb.block.round;
        let v = precommit(&self.keys, &self.c.meta.chain, sb.block.height, round, id);
        self.c.commit(id, Commit { round: Round::new(round), sigs: vec![(v.message.address, v.signature)] })
    }
    fn block(&mut self, txs: Vec<Tx>) -> eyre::Result<()> {
        let b = self.draft(txs);
        let sb = self.sign(b);
        self.finish(sb)
    }
    fn wait(&mut self, secs: u64) {
        self.ahead += secs;
        self.block(vec![]).unwrap();
    }
    /// Let every waiting roll be decided.
    fn settle(&mut self) {
        (0..SETTLE_DELAY).for_each(|_| self.wait(1));
    }
    fn tx(&self, w: &Wallet, a: Action) -> Tx {
        let nonce = self.acc(w).map_or(0, |a| a.nonce);
        Tx::sign(&self.c.meta.chain, &w.key, nonce, a)
    }
    fn act(&mut self, w: &Wallet, a: Action) -> eyre::Result<()> {
        let t = self.tx(w, a);
        self.block(vec![t])
    }
    fn acc(&self, w: &Wallet) -> Option<Account> {
        self.c.account(&w.addr)
    }
    fn gold(&self, w: &Wallet) -> u64 {
        self.acc(w).unwrap().gold
    }
    fn register(&mut self, n: u8) -> Wallet {
        let w = wallet(n);
        let work = mine(|| Work::register(&self.c.meta.chain, &w.addr));
        self.act(&w, Action::Register { name: format!("player_{n}"), work }).unwrap();
        w
    }
    fn claim(&mut self, w: &Wallet, secs: u64) -> eyre::Result<()> {
        let claims = self.acc(w).unwrap().claims;
        let work = mine(|| Work::hunt(&self.c.meta.chain, &w.addr, claims, secs));
        self.act(w, Action::Claim { secs, work })
    }
    fn team(&self, w: &Wallet) -> Team {
        team(&self.c.state, &self.acc(w).unwrap())
    }
    /// Put on whatever fits someone, and report how many pieces did.
    fn equip_all(&mut self, w: &Wallet) -> usize {
        let a = self.acc(w).unwrap();
        let mut n = 0;
        for item in a.bag {
            for hero in a.party.into_iter().flatten() {
                if self.act(w, Action::Equip { hero, item }).is_ok() {
                    n += 1;
                    break;
                }
            }
        }
        n
    }
    /// Hunt until the wallet holds at least `n` items.
    fn farm(&mut self, w: &Wallet, n: usize) -> Vec<u64> {
        while self.acc(w).unwrap().bag.len() < n {
            self.wait(1800);
            self.claim(w, 1800).unwrap();
            self.settle();
        }
        self.acc(w).unwrap().bag
    }
}

fn err(r: eyre::Result<()>) -> String {
    format!("{:#}", r.expect_err("this should have been refused"))
}
