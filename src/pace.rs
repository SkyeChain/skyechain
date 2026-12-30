//! Keeps the signers in step, so that nobody loses a turn just because the others started the block sooner.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use malachite::app::engine::host::HeightParams;
use malachite::app::types::core::LinearTimeouts;

use crate::bft::Ctx;
use crate::chain::Chain;
use crate::rules::BLOCK_SECONDS;

const BLOCK: Duration = Duration::from_secs(BLOCK_SECONDS);
const PATIENCE: Duration = Duration::from_secs(3);
/// Being off by less than this is the network, not a signer out of step.
const SLACK: Duration = Duration::from_secs(1);

/// When this machine first saw a good block for each recent height, by its own stopwatch: clocks may disagree.
#[derive(Default)]
pub struct Pace(BTreeMap<u64, Instant>);

impl Pace {
    pub fn saw(&mut self, height: u64) {
        self.0.entry(height).or_insert_with(Instant::now);
    }

    /// How to spend the block after the last one in `c`, which starts now.
    pub fn params(&mut self, c: &Chain) -> HeightParams<Ctx> {
        self.0 = self.0.split_off(&c.meta.height);
        let (propose, target) = plan(self.0.get(&c.meta.height).map(Instant::elapsed));
        let timeouts = LinearTimeouts { propose, max_timeout: Duration::from_secs(20), ..Default::default() };
        HeightParams::new(c.set.clone(), timeouts, Some(target))
    }
}

/// How long to wait for a block, and how long it should last, when the one before was first seen `age` ago.
/// Whoever gets blocks by syncing starts the next at once, and someone else can be a block behind.
fn plan(age: Option<Duration>) -> (Duration, Duration) {
    let age = age.unwrap_or(BLOCK);
    let (early, late) = (BLOCK.saturating_sub(age), age.saturating_sub(BLOCK));
    let fix = |d| if d > SLACK { d } else { Duration::ZERO };
    (PATIENCE + fix(early), (BLOCK + fix(early)).saturating_sub(fix(late)))
}

#[test]
fn signers_fall_into_step() {
    let secs = Duration::from_secs_f32;
    assert_eq!(plan(None), (PATIENCE, BLOCK), "after a restart");
    assert_eq!(plan(Some(secs(3.7))), (PATIENCE, BLOCK), "in step");
    assert_eq!(plan(Some(secs(0.0))), (secs(7.0), secs(8.0)), "a block early");
    assert_eq!(plan(Some(secs(6.0))), (PATIENCE, secs(2.0)), "late");
    assert_eq!(plan(Some(secs(900.0))), (PATIENCE, secs(0.0)), "after a halt");
    // Two signers who start the same block at different times end it together.
    for (a, b) in [(0.0, 4.0), (1.0, 6.5), (2.5, 8.0)] {
        assert_eq!(secs(a) + plan(Some(secs(a))).1, secs(b) + plan(Some(secs(b))).1);
    }
}
