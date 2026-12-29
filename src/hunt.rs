//! Background upkeep for a player: turn hunted time into claims, and return to validator duty.
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::chain::now_ms;
use crate::keys::Wallet;
use crate::node::Node;
use crate::rules::*;
use crate::state::Addr;
use crate::types::{Account, Action, Motion};

/// Share of one core used while working. The rest of the time the thread sleeps.
const DUTY: f32 = 0.25;
pub const CLAIM_EVERY: u64 = 60;
const MAX_CLAIM: u64 = 300;

/// Search for a proof of work gently. `progress` counts attempts for a progress bar.
pub fn find_work(mut work: Work, progress: &AtomicU32) -> u64 {
    let mut nonce = 0;
    loop {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(4) {
            if work.check(nonce) {
                return nonce;
            }
            nonce += 1;
        }
        progress.store(nonce as u32, Ordering::Relaxed);
        std::thread::sleep(t.elapsed().mul_f32(1.0 / DUTY - 1.0));
    }
}

/// Seconds that could be claimed right now.
pub fn claimable(a: &Account) -> u64 {
    let now = now_ms() / 1000;
    now.saturating_sub(a.hunt_from.max(now.saturating_sub(a.max_hunt())))
}

pub fn register(node: &Node, w: &Wallet, name: &str, progress: &AtomicU32) -> eyre::Result<()> {
    let chain = node.chain().meta.chain;
    let work = find_work(Work::register(&chain, &w.addr), progress);
    node.act(w, Action::Register { name: name.into(), work })
}

pub fn spawn(node: Node, w: Wallet) -> Arc<AtomicU32> {
    let progress = Arc::new(AtomicU32::new(0));
    let p = progress.clone();
    std::thread::Builder::new()
        .name("hunt".into())
        .spawn(move || {
            let mut unjail_at = Instant::now();
            let mut asked: Option<Instant> = None;
            loop {
                std::thread::sleep(Duration::from_secs(2));
                if !node.synced() {
                    continue;
                }
                let me: Addr = w.addr;
                let (chain, account, jailed, upgrade) = {
                    let c = node.chain();
                    (c.meta.chain, c.pending_account(&me), c.validator(&me).is_some_and(|v| v.jailed && !v.banned), c.upgrade_to_ask(&me))
                };
                let Some(a) = account else { continue };
                if jailed && unjail_at.elapsed() > Duration::from_secs(20) {
                    unjail_at = Instant::now();
                    let _ = node.act(&w, Action::Unjail);
                }
                // A signer who installs a newer version is ready for its rules, and says so.
                if let Some(rules) = upgrade.filter(|_| asked.is_none_or(|t| t.elapsed() > Duration::from_secs(60))) {
                    asked = Some(Instant::now());
                    let _ = node.act(&w, Action::Vote { motion: Motion::Upgrade(rules), yes: true });
                }
                // Stay a little behind the chain's clock, which trails real time by about a block.
                let secs = claimable(&a).saturating_sub(2 * BLOCK_SECONDS);
                if secs >= CLAIM_EVERY {
                    // After time away, pay out in pieces: the first reward comes within seconds, not minutes.
                    let secs = secs.min(MAX_CLAIM);
                    let began = Instant::now();
                    let work = find_work(Work::hunt(&chain, &me, a.claims, secs), &p);
                    match node.act(&w, Action::Claim { secs, work }) {
                        Ok(()) => tracing::info!("claimed {secs}s of hunting after {} hashes in {:.0?}", work + 1, began.elapsed()),
                        Err(e) => tracing::warn!("claim failed: {e:#}"),
                    }
                }
            }
        })
        .unwrap();
    progress
}
