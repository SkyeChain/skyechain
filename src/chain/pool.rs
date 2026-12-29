//! Transactions waiting for a block.
use super::*;

/// Bad newcomers a player may vouch for: this many at once, then one in five minutes.
const HOST_BURST: f32 = 3.0;
const HOST_RATE: f32 = 1.0 / 300.0;

impl Chain {
    /// Drop everything optional a block could contain.
    pub fn clear_pool(&mut self) {
        self.pool.clear();
        self.evidence.clear();
        self.recheck_pool();
    }

    pub(super) fn recheck_pool(&mut self) {
        let mut meta = self.meta.clone();
        (meta.height, meta.time_ms) = (self.meta.height + 1, now_ms().max(self.meta.time_ms));
        let mut e = Exec::new(&self.state, meta);
        self.pool.retain(|p| {
            // Work was checked on arrival; a block re-checks it anyway.
            let ok = e.tx(&p.tx, false).is_ok();
            let used = e.s.get::<Account>(k_acc(&p.tx.from())).is_some_and(|a| a.nonce > p.tx.nonce);
            ok || (!used && p.since.elapsed().as_secs() < POOL_SECONDS)
        });
        self.pool_state = (e.s.writes, e.meta);
    }

    /// Accept a transaction into the mempool. Returns false if we already had it.
    pub fn submit(&mut self, tx: Tx, own: bool) -> Result<bool> {
        self.receive(tx, None, own)
    }

    /// `pass` is another player's word for someone who registers.
    pub fn receive(&mut self, tx: Tx, pass: Option<Pass>, own: bool) -> Result<bool> {
        let id = tx.id();
        if self.pool.iter().any(|p| p.id == id) {
            return Ok(false);
        }
        if borsh::to_vec(&tx)?.len() > MAX_TX_BYTES {
            bail!("transaction is too large");
        }
        if self.pool.len() >= POOL_MAX || self.pool.iter().filter(|p| p.tx.key == tx.key).count() >= POOL_PER_PLAYER {
            bail!("too many actions waiting, try again in a moment");
        }
        // Cheapest checks first, and nothing is charged to a player before their signature holds:
        // otherwise anyone could use up someone else's allowance.
        let joins = matches!(tx.action, Action::Register { .. });
        if !joins && self.pending_account(&tx.from()).is_none_or(|a| a.nonce != tx.nonce) {
            bail!("no such player, or not their next action");
        }
        // A player may vouch for others until too many of them cheat. After that their guests queue as strangers.
        let host = pass.filter(|_| joins && !own).map(|p| (p, [b"host", &address(&p.key)[..]].concat()));
        let host = host.filter(|(p, who)| self.account(&address(&p.key)).is_some() && self.limiter.left(who, HOST_RATE, HOST_BURST) >= 1.0);
        let stranger = joins && host.is_none();
        // Someone may be replaying it to use up the player's allowance. Honest repeats are 16 s apart.
        if !own && self.refused.get(&id).is_some_and(|t| t.elapsed().as_secs() < REPEAT_SECONDS) {
            bail!("refused a moment ago");
        }
        // Registering is open to anyone, so it must not use up the hunters' share, and past its own share
        // not even the signature is checked. Measured up to 5000 a second: 15 to 17% of a core.
        if stranger && !own && !self.limiter.allow(b"register", 100.0, 500.0) {
            bail!("the network is busy, try again");
        }
        if !tx.verify(&self.meta.chain) || host.as_ref().is_some_and(|(p, _)| !p.verify(&self.meta.chain, &tx.from())) {
            bail!("bad signature");
        }
        let claim = matches!(tx.action, Action::Claim { .. });
        if !own && !stranger && !(self.limiter.allow(&tx.key, 10.0, 50.0) && (!claim || self.limiter.allow(&tx.from(), 0.2, 5.0))) {
            bail!("too many actions from this player");
        }
        let kind: &[u8] = if host.is_some() { b"guest" } else { b"claim" };
        let work_left = if own || stranger { u32::MAX } else { self.limiter.left(kind, 100.0, 500.0) as u32 };
        let (writes, mut meta) = std::mem::replace(&mut self.pool_state, (Writes::new(), self.meta.clone()));
        meta.time_ms = meta.time_ms.max(now_ms());
        let mut e = Exec::resume(&self.state, meta, writes);
        e.work_left = work_left;
        let r = e.tx(&tx, true);
        let checked = e.work_left < work_left;
        self.pool_state = (e.s.writes, e.meta);
        if checked && !own && !stranger {
            self.limiter.allow(kind, 100.0, 500.0);
        }
        if r.is_err() && !stranger && !own {
            self.refused.insert(id, Instant::now());
            // The game never sends bad work, so this player is cheating: no claims for five minutes.
            // For a guest, whoever let them in pays.
            if checked {
                match &host {
                    Some((_, who)) => *self.limiter.bucket(who, HOST_RATE, HOST_BURST) -= 1.0,
                    None => *self.limiter.bucket(&tx.from(), 0.2, 5.0) = -60.0,
                }
            }
        }
        r.map_err(|m| eyre!(m))?;
        self.pool.push(Pooled { tx, id, since: Instant::now(), own });
        Ok(true)
    }

    /// How our own action travels: registering takes along the word of the player we joined through.
    pub fn parcel(&self, tx: Tx) -> Part {
        match (&tx.action, self.pass) {
            (Action::Register { .. }, Some(p)) => Part::Guest(Box::new(tx), p),
            _ => Part::Tx(Box::new(tx)),
        }
    }

    pub fn own_pending(&self) -> Vec<Part> {
        self.pool.iter().filter(|p| p.own).map(|p| self.parcel(p.tx.clone())).collect()
    }

    pub fn pool_len(&self) -> usize {
        self.pool.len()
    }

    /// The player's account as it will be once waiting transactions are in a block.
    pub fn pending_account(&self, a: &Addr) -> Option<Account> {
        match self.pool_state.0.get(&k_acc(a)) {
            Some(v) => v.as_ref().map(|v| borsh::from_slice(v).unwrap()),
            None => self.account(a),
        }
    }

    /// The state as it will be once waiting transactions are in a block.
    pub fn pending(&self) -> Overlay<'_, Disk> {
        Overlay { writes: self.pool_state.0.clone(), ..Overlay::new(&self.state) }
    }
}

/// Token buckets: allows a burst, then a steady rate. Honest senders repeat what was dropped.
#[derive(Default)]
pub(super) struct Limiter(HashMap<Vec<u8>, (Instant, f32)>);

impl Limiter {
    fn bucket(&mut self, who: &[u8], per_second: f32, burst: f32) -> &mut f32 {
        if self.0.len() > 10_000 {
            self.0.retain(|_, (t, _)| t.elapsed().as_secs() < 30);
        }
        let (t, left) = self.0.entry(who.to_vec()).or_insert_with(|| (Instant::now(), burst));
        *left = (*left + t.elapsed().as_secs_f32() * per_second).min(burst);
        *t = Instant::now();
        left
    }
    fn left(&mut self, who: &[u8], per_second: f32, burst: f32) -> f32 {
        *self.bucket(who, per_second, burst)
    }
    fn allow(&mut self, who: &[u8], per_second: f32, burst: f32) -> bool {
        let left = self.bucket(who, per_second, burst);
        let ok = *left >= 1.0;
        *left -= ok as u8 as f32;
        ok
    }
}
