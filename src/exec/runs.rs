//! Boss runs, from the key to the loot.
use super::*;

impl<R: Read> Exec<'_, R> {
    fn run(&self, who: &Addr) -> Run {
        self.s.get(k_run(who)).unwrap_or_default()
    }
    /// Hunting finds keys.
    pub(super) fn find_keys(&mut self, who: &Addr, secs: u64) {
        if self.meta.rules >= RUN_RULES {
            let mut run = self.run(who);
            run.hunted = (run.hunted + secs).min(MAX_KEYS * KEY_HUNT);
            self.s.put(k_run(who), &run);
        }
    }

    pub(super) fn run_step(&mut self, a: &Account, step: RunStep) -> Res {
        if self.meta.rules < RUN_RULES {
            return Err("boss runs have not begun in this realm");
        }
        let mut run = self.run(&a.addr);
        if run.busy {
            return Err("wait for the run to go on");
        }
        match step {
            RunStep::Start => {
                if run.on() {
                    return Err("finish the run you are on first");
                }
                if a.best < 2 {
                    return Err("beat a boss first");
                }
                run.hunted = run.hunted.checked_sub(KEY_HUNT).ok_or("hunt longer to find a key")?;
                run.busy = true;
                self.pending(a.addr, Roll::Foe);
            }
            RunStep::Fight => {
                if run.foe.is_none() {
                    return Err("no boss is waiting");
                }
                run.busy = true;
                self.pending(a.addr, Roll::Fight);
            }
            RunStep::Take => {
                if run.won.is_empty() {
                    return Err("beat a boss of this run first");
                }
                run.foe = None;
                self.pending(a.addr, Roll::Spoils(std::mem::take(&mut run.won)));
            }
        }
        self.s.put(k_run(&a.addr), &run);
        Ok(())
    }

    /// The first boss appears, or the fight with the one that waits is over.
    pub(super) fn run_on(&mut self, who: Addr, rng: &mut Rng) {
        let (best, mut run) = (self.acc(&who).unwrap().best, self.run(&who));
        run.busy = false;
        if let Some(foe) = run.foe.take() {
            let won = rng.below(100) < foe.odds as u64;
            self.events.push(Event::Run { who, foe, won });
            if won {
                run.won.push(foe);
            } else {
                run.won.clear();
                self.s.put(k_run(&who), &run);
                return;
            }
        }
        if run.won.len() < MAX_RUN {
            run.foe = Some(rng.foe(best, run.won.len()));
        }
        self.s.put(k_run(&who), &run);
    }

    /// Everything the beaten bosses left, told as one event.
    pub(super) fn run_over(&mut self, who: Addr, won: &[Foe], rng: &mut Rng) {
        let from = self.events.len();
        won.iter().for_each(|f| self.spoils(rng, who, f.stage, f.prize as u64));
        let (mut all, mut items) = (std::collections::BTreeMap::new(), vec![]);
        for e in self.events.split_off(from) {
            match e {
                Event::Found { goods, .. } => goods.into_iter().for_each(|(good, n)| *all.entry(good).or_insert(0) += n),
                Event::Loot { item, sold, .. } => items.push((item, sold)),
                _ => {}
            }
        }
        self.events.push(Event::Spoils { who, goods: all.into_iter().collect(), items });
    }
}
