//! Building, checking and committing blocks.
use super::*;

impl Chain {
    pub(super) fn execute(&self, b: &Block, beacon: Hash) -> Result<Executed> {
        self.known(b.height)?;
        let mut meta = self.meta.clone();
        (meta.height, meta.time_ms, meta.beacon, meta.last_block) = (b.height, b.time_ms, beacon, b.id().0);
        let mut e = Exec::new(&self.state, meta);
        if let Some(c) = &b.commit {
            e.attendance(&c.sigs.iter().map(|(a, _)| a.0).collect::<Vec<_>>());
        }
        // Whoever's turn it was in the rounds before let it pass. A block keeps the round it was made in, so one
        // that is only agreed on later blames nobody.
        for r in 0..b.round.min(100) {
            e.skipped(&self.set.proposer(Height(b.height), Round::new(r)).owner);
        }
        for ev in &b.evidence {
            e.slash(&ev.offender().0).map_err(|m| eyre!("evidence: {m}"))?;
        }
        e.open();
        for tx in &b.txs {
            if !tx.verify(&self.meta.chain) {
                bail!("a transaction is not signed by its sender");
            }
            e.tx(tx, true).map_err(|m| eyre!("transaction: {m}"))?;
        }
        e.close(self.set.find(&b.proposer).map(|v| v.owner));
        Ok(Executed { writes: e.s.writes, meta: e.meta, events: e.events })
    }

    /// Every rule a block must satisfy. `live` also checks its clock against ours, which is only
    /// meaningful for blocks being voted on now.
    pub fn check(&mut self, sb: &SignedBlock, live: bool) -> Result<()> {
        let b = &sb.block;
        let id = b.id();
        if b.height != self.meta.height + 1 || b.prev != self.meta.last_block {
            bail!("does not extend our chain");
        }
        let proposer = self.set.find(&b.proposer).ok_or_else(|| eyre!("proposer is not a validator"))?;
        if self.set.proposer(Height(b.height), Round::new(b.round)).address != b.proposer {
            bail!("not this validator's turn");
        }
        if !sb.verify(&self.meta.chain, &proposer.key) {
            bail!("block signature is wrong");
        }
        if b.time_ms <= self.meta.time_ms || (live && b.time_ms > now_ms() + CLOCK_DRIFT_MS) {
            bail!("block time is wrong");
        }
        if self.checked.contains_key(&id) {
            return Ok(());
        }
        if live {
            // Executing and storing a block costs far more than signing one. Two are enough to
            // prove a proposer cheated; any more are only a flood. For past rounds, only consensus
            // knows whether others already voted for the block, so there the node decides.
            if self.seen.contains_key(&id) {
                bail!("already rejected this block");
            }
            let same_round = self.seen.values().filter(|r| **r == b.round).count();
            if b.round > self.round.saturating_add(MAX_ROUNDS_AHEAD) || (b.round >= self.round && same_round >= 2) {
                bail!("too many blocks from this proposer");
            }
            self.seen.insert(id, b.round);
        }
        if b.root != self.root() {
            bail!("disagrees about the game state");
        }
        let beacon = next_beacon(&self.meta.chain, b.height, &self.meta.beacon, &proposer.vrf, &b.vrf_out, &b.vrf_proof)
            .ok_or_else(|| eyre!("random beacon proof is wrong"))?;
        match &b.commit {
            None if b.height == 1 => {}
            Some(c) if b.height > 1 => {
                let prev = ValidatorSet::new(&self.state.get::<Vec<Active>>(K_PREV_SET).unwrap_or_default(), [0; 32]);
                if !c.proves(&self.meta.chain, &prev, self.meta.height, BlockId(self.meta.last_block)) {
                    bail!("previous block is not proven final");
                }
            }
            _ => bail!("commit is missing or unexpected"),
        }
        if b.evidence.len() > MAX_EVIDENCE || !b.evidence.iter().all(|e| self.evidence_ok(e, b.height)) {
            bail!("bad evidence");
        }
        if b.txs.len() > MAX_BLOCK_TXS || borsh::to_vec(&b.txs)?.len() > MAX_BLOCK_BYTES {
            bail!("block is too large");
        }
        if b.txs.iter().any(|t| borsh::to_vec(t).unwrap().len() > MAX_TX_BYTES) {
            bail!("transaction is too large");
        }
        let done = self.execute(b, beacon)?;
        self.checked.insert(id, done);
        Ok(())
    }

    pub(super) fn evidence_ok(&self, e: &Evidence, height: u64) -> bool {
        let Some(owner) = self.state.get::<Addr>(k_cons(&e.offender().0)) else { return false };
        let Some(v) = self.state.get::<Validator>(k_val(&owner)) else { return false };
        !v.banned
            && address(&v.keys.consensus) == e.offender().0
            && e.height() < height
            && e.height() + EVIDENCE_SECONDS / BLOCK_SECONDS >= height
            && PublicKey::from_bytes(v.keys.consensus).is_ok_and(|k| e.proves(&self.meta.chain, &k))
    }

    pub fn seen(&self) -> &BTreeMap<BlockId, u32> {
        &self.seen
    }

    pub fn add_evidence(&mut self, e: Evidence) {
        let known = self.evidence.len() >= 64 || self.evidence.iter().any(|x| x.offender() == e.offender());
        // Only keep what a block can carry, or junk would take the place of real proof.
        if !known && self.evidence_ok(&e, self.meta.height + 1) {
            self.evidence.push(e);
        }
    }

    pub fn build(&mut self, round: u32, keys: &NodeKeys) -> Result<SignedBlock> {
        let height = self.meta.height + 1;
        self.known(height)?;
        let (vrf_out, vrf_proof) = keys.beacon(&self.meta.chain, height, &self.meta.beacon);
        let mut b = Block {
            height,
            round,
            time_ms: now_ms().max(self.meta.time_ms + 1),
            prev: self.meta.last_block,
            root: self.root(),
            proposer: ConsAddr(keys.address()),
            vrf_out,
            vrf_proof,
            commit: self.tip(self.meta.height).map(|t| t.commit),
            evidence: vec![],
            txs: vec![],
        };
        let evidence = std::mem::take(&mut self.evidence);
        self.evidence = evidence.into_iter().filter(|e| self.evidence_ok(e, height)).collect();
        b.evidence = self.evidence.iter().take(MAX_EVIDENCE).cloned().collect();

        // Dry-run the mempool so the block only contains transactions that will succeed. Rolls
        // settled at the start of the block can change balances, so run those first.
        let beacon = next_beacon(&self.meta.chain, height, &self.meta.beacon, &keys.public().vrf, &vrf_out, &vrf_proof).unwrap();
        let mut meta = self.meta.clone();
        (meta.height, meta.time_ms, meta.beacon) = (height, b.time_ms, beacon);
        let mut e = Exec::new(&self.state, meta);
        for ev in &b.evidence {
            let _ = e.slash(&ev.offender().0);
        }
        e.open();
        let mut bytes = 0;
        for p in &self.pool {
            let len = borsh::to_vec(&p.tx)?.len();
            if b.txs.len() == MAX_BLOCK_TXS || bytes + len + 4 > MAX_BLOCK_BYTES {
                break;
            }
            if e.tx(&p.tx, true).is_ok() {
                bytes += len;
                b.txs.push(p.tx.clone());
            }
        }
        let keyring = Keyring { chain: self.meta.chain, key: keys.consensus.clone() };
        Ok(keyring.sign_block(b))
    }

    pub fn save_draft(&mut self, sb: &SignedBlock) -> Result<()> {
        if self.draft(&sb.block.id()).is_some() {
            return Ok(());
        }
        let w = self.db.begin_write()?;
        w.open_table(DRAFTS)?.insert(&sb.block.id().0[..], &borsh::to_vec(sb)?[..])?;
        w.commit()?;
        Ok(())
    }

    pub fn drafts(&self) -> Vec<SignedBlock> {
        let read = || -> Result<Vec<SignedBlock>> {
            let t = self.db.begin_read()?.open_table(DRAFTS)?;
            let all = t.iter()?.map(|e| Ok(borsh::from_slice(e?.1.value())?)).collect();
            all
        };
        read().unwrap_or_default()
    }

    pub fn draft(&self, id: &BlockId) -> Option<SignedBlock> {
        let t = self.db.begin_read().ok()?.open_table(DRAFTS).ok()?;
        let v = t.get(&id.0[..]).ok()??;
        borsh::from_slice(v.value()).ok()
    }

    /// Make a decided block permanent.
    pub fn commit(&mut self, id: BlockId, commit: Commit) -> Result<()> {
        let block = self.draft(&id).ok_or_else(|| eyre!("decided on a block we never saw"))?;
        if !commit.proves(&self.meta.chain, &self.set, block.block.height, id) {
            bail!("commit does not prove this block");
        }
        self.check(&block, false)?;
        let done = self.checked.remove(&id).unwrap();
        let height = block.block.height;
        self.lt.apply(&self.state, &done.writes);

        let w = self.db.begin_write()?;
        {
            let mut t = w.open_table(STATE)?;
            for (k, v) in &done.writes {
                match v {
                    Some(v) => t.insert(&k[..], &v[..])?,
                    None => t.remove(&k[..])?,
                };
            }
            w.open_table(LOCAL)?.insert("lt", &borsh::to_vec(&self.lt)?[..])?;
            let mut blocks = w.open_table(BLOCKS)?;
            blocks.insert(height, &borsh::to_vec(&Tip { block, commit })?[..])?;
            if !self.archive && height > KEEP_BLOCKS {
                blocks.retain_in(..height - KEEP_BLOCKS, |_, _| false)?;
            }
            w.open_table(DRAFTS)?.retain(|_, _| false)?;
            let old = self.state.get_raw(K_SET).unwrap_or_default();
            if done.writes.get(K_SET).is_some_and(|new| new.as_ref() != Some(&old)) {
                let mut s = w.open_table(SIGNERS)?;
                s.insert(height, &old[..])?;
                while s.len()? > KEEP_SIGNERS {
                    s.pop_first()?;
                }
            }
        }
        w.commit()?;

        self.state = Disk(self.db.begin_read()?.open_table(STATE)?);
        self.meta = done.meta;
        self.set = ValidatorSet::new(&self.state.get::<Vec<Active>>(K_SET).unwrap(), self.meta.beacon);
        self.checked.clear();
        self.seen.clear();
        self.refused.retain(|_, t| t.elapsed().as_secs() < REPEAT_SECONDS);
        self.round = 0;
        for e in done.events {
            self.event_count += 1;
            self.events.push_back((self.event_count, e));
        }
        let extra = self.events.len().saturating_sub(500);
        self.events.drain(..extra);
        self.recheck_pool();
        Ok(())
    }

    /// Late signatures for the block we just committed, so slow validators still count as present.
    pub fn extend_commit(&mut self, height: u64, commit: Commit) -> Result<()> {
        let Some(mut tip) = self.tip(height) else { return Ok(()) };
        if tip.commit.sigs.len() >= commit.sigs.len() || tip.commit.round != commit.round {
            return Ok(());
        }
        tip.commit = commit;
        let w = self.db.begin_write()?;
        w.open_table(BLOCKS)?.insert(height, &borsh::to_vec(&tip)?[..])?;
        w.commit()?;
        Ok(())
    }
}
