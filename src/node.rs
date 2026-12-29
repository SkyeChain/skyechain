//! Runs a full node: connects the ledger to the consensus engine and the peer-to-peer network.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytesize::ByteSize;
use eyre::{eyre, Result};
use malachite::app::config::{
    ConsensusConfig, DiscoveryConfig, GossipSubConfig, NodeConfig, P2pConfig, ProtocolNames, PubSubProtocol, ValuePayload, ValueSyncConfig,
};
use malachite::app::engine::host::{HeightParams, SyncedValueOutcome};
use malachite::app::engine::network::{NetworkIdentity, PersistentPeerError};
use malachite::app::streaming::{StreamContent, StreamId, StreamMessage};
use malachite::app::types::codec::Codec;
use malachite::app::types::core::{LinearTimeouts, Round, Validity};
use malachite::app::types::sync::RawDecidedValue;
use malachite::app::types::{Keypair, LocallyProposedValue, ProposedValue};
use malachite::{
    AppMsg, Channels, ConsensusContext, EngineBuilder, NetworkContext, NetworkMsg, NetworkRequest, RequestContext, SyncContext, WalContext,
};
use malachite_signing::Signer;
use tokio::sync::mpsc;

use crate::bft::*;
use crate::chain::{now_ms, Chain};
use crate::keys::{NodeKeys, Wallet};
use crate::rules::*;
use crate::types::*;

#[derive(Clone)]
pub struct Options {
    pub dir: PathBuf,
    pub port: u16,
    /// Multiaddrs of peers to keep connected.
    pub peers: Vec<String>,
    /// Listen on this machine only. For tests and solo play.
    pub local: bool,
    pub archive: bool,
}

#[derive(Clone)]
struct Config {
    consensus: ConsensusConfig,
    sync: ValueSyncConfig,
}
impl NodeConfig for Config {
    fn moniker(&self) -> &str {
        "hero"
    }
    fn consensus(&self) -> &ConsensusConfig {
        &self.consensus
    }
    fn consensus_mut(&mut self) -> &mut ConsensusConfig {
        &mut self.consensus
    }
    fn value_sync(&self) -> &ValueSyncConfig {
        &self.sync
    }
    fn value_sync_mut(&mut self) -> &mut ValueSyncConfig {
        &mut self.sync
    }
}

#[derive(Clone, Default)]
pub struct Status {
    pub peers: usize,
    /// Set when this node cannot follow the network, for example because it is out of date.
    pub fault: Option<String>,
    /// Consensus has ended for good; only a restart helps.
    pub stopped: bool,
}

/// A running node. Cheap to clone; everything the game needs goes through here.
#[derive(Clone)]
pub struct Node {
    chain: Arc<Mutex<Chain>>,
    status: Arc<Mutex<Status>>,
    out: mpsc::UnboundedSender<Part>,
    net: mpsc::Sender<NetworkRequest>,
    pub keys: NodeKeys,
}

impl Node {
    pub fn chain(&self) -> MutexGuard<'_, Chain> {
        self.chain.lock().unwrap_or_else(|_| {
            // A panic while holding the ledger means a broken rule. Never keep signing after that.
            eprintln!("the ledger hit an internal error; stopping");
            std::process::exit(70)
        })
    }
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
    /// Blocks come at least this often when the network is healthy.
    pub fn synced(&self) -> bool {
        now_ms().saturating_sub(self.chain().meta.time_ms) < 30_000
    }

    /// Sign an action and send it to the network.
    pub fn act(&self, w: &Wallet, action: Action) -> Result<()> {
        let mut c = self.chain();
        let nonce = c.pending_account(&w.addr).map_or(0, |a| a.nonce);
        let tx = Tx::sign(&c.meta.chain, &w.key, nonce, action);
        c.submit(tx.clone(), true)?;
        let part = c.parcel(tx);
        drop(c);
        let _ = self.out.send(part);
        Ok(())
    }
    /// Dial this multiaddr now, and again whenever the connection drops.
    pub async fn keep(&self, addr: &str) -> Result<()> {
        match NetworkRequest::add_persistent_peer(&self.net, addr.parse()?).await? {
            Ok(()) | Err(PersistentPeerError::AlreadyExists) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn submit_raw(&self, tx: Tx) {
        let _ = self.out.send(Part::Tx(Box::new(tx)));
    }
}

fn wrap(part: Part) -> StreamMessage<Part> {
    // The id only has to be unique, so gossip does not mistake a re-announcement for a duplicate.
    let id = [now_ms().to_be_bytes(), (std::process::id() as u64).to_be_bytes()].concat();
    StreamMessage::new(StreamId::new(id.into()), 0, StreamContent::Data(part))
}

pub async fn start(chain: Chain, keys: NodeKeys, opt: Options) -> Result<Node> {
    let id = chain.meta.chain;
    let keyring = Keyring { chain: id, key: keys.consensus.clone() };
    let me = ConsAddr(keys.address());
    let host = if opt.local { "127.0.0.1" } else { "0.0.0.0" };
    // Different networks use different protocol names, so their nodes cannot even talk.
    let name = |s: &str| format!("/skyechain/{}/{s}/1", hex::encode(&id[..8]));
    let p2p = P2pConfig {
        listen_addr: format!("/ip4/{host}/tcp/{}", opt.port).parse()?,
        persistent_peers: opt.peers.iter().map(|p| p.parse()).collect::<Result<_, _>>()?,
        discovery: DiscoveryConfig {
            enabled: true,
            num_outbound_peers: 8,
            num_inbound_peers: 32,
            max_connections_per_ip: if opt.local { 64 } else { 5 },
            ..Default::default()
        },
        protocol: PubSubProtocol::GossipSub(GossipSubConfig::new(6, 12, 4, 2, true, false, true)),
        pubsub_max_size: ByteSize::kib(512),
        rpc_max_size: ByteSize::mib(4),
        protocol_names: ProtocolNames {
            consensus: name("bft"),
            discovery_kad: name("kad"),
            discovery_regres: name("peers"),
            sync: name("sync"),
            validator_proof: name("proof"),
        },
        ..Default::default()
    };
    let config = Config {
        consensus: ConsensusConfig { p2p, value_payload: ValuePayload::ProposalAndParts, ..Default::default() },
        sync: ValueSyncConfig {
            status_update_interval: Duration::from_secs(5),
            max_response_size: ByteSize::mib(4),
            batch_size: 20,
            ..Default::default()
        },
    };

    let keypair = Keypair::ed25519_from_bytes(keys.network)?;
    // Always run with a signer: a player can start validating by staking, without a restart.
    let proof = keyring
        .sign_validator_proof(keys.public().consensus.to_vec(), keypair.public().to_peer_id().to_bytes())
        .await
        .map_err(|e| eyre!("{e:?}"))?;
    let identity = NetworkIdentity::new_validator("hero".into(), keypair, me.to_string(), Wire.encode(&proof)?);

    let (channels, _engine) = EngineBuilder::new(Ctx, config)
        .with_default_wal(WalContext::new(opt.dir.join("wal").join("consensus.wal"), Wire))
        .with_default_network(NetworkContext::new(identity, Wire))
        .with_default_consensus(ConsensusContext::new_validator(me, Box::new(keyring.clone()), Box::new(keyring)))
        .with_default_sync(SyncContext::new(Wire))
        .with_default_request(RequestContext::new(100))
        .build()
        .await?;

    let (out, rx) = mpsc::unbounded_channel();
    let node = Node { chain: Arc::new(Mutex::new(chain)), status: Default::default(), out, net: channels.net_requests.clone(), keys };
    tokio::spawn(announce(node.clone(), rx, channels.network.clone(), channels.net_requests.clone()));
    let n = node.clone();
    tokio::spawn(async move {
        let e = run(n.clone(), channels).await.unwrap_err();
        tracing::error!("node stopped: {e:#}");
        let mut s = n.status.lock().unwrap();
        (s.fault, s.stopped) = (Some(format!("{e:#}")), true);
    });
    Ok(node)
}

/// Sends our transactions, repeating them until they are in a block, and counts peers.
async fn announce(
    node: Node,
    mut rx: mpsc::UnboundedReceiver<Part>,
    net: mpsc::Sender<NetworkMsg<Ctx>>,
    req: mpsc::Sender<NetworkRequest>,
) {
    let mut tick = tokio::time::interval(Duration::from_secs(4));
    let mut n = 0u32;
    loop {
        tokio::select! {
            part = rx.recv() => {
                let Some(part) = part else { return };
                let _ = net.send(NetworkMsg::PublishProposalPart(wrap(part))).await;
            }
            _ = tick.tick() => {
                if let Ok(Some(d)) = NetworkRequest::dump_state(&req).await {
                    node.status.lock().unwrap().peers = d.peers.len();
                }
                n += 1;
                if n.is_multiple_of(4) {
                    for part in { let c = node.chain(); c.own_pending() } {
                        let _ = net.send(NetworkMsg::PublishProposalPart(wrap(part))).await;
                    }
                }
            }
        }
    }
}

fn params(c: &Chain) -> HeightParams<Ctx> {
    let timeouts = LinearTimeouts { propose: Duration::from_secs(3), max_timeout: Duration::from_secs(20), ..Default::default() };
    HeightParams::new(c.set.clone(), timeouts, Some(Duration::from_secs(BLOCK_SECONDS)))
}

fn proposed(sb: &SignedBlock, validity: Validity) -> ProposedValue<Ctx> {
    ProposedValue {
        height: Height(sb.block.height),
        round: Round::new(sb.block.round),
        valid_round: Round::Nil,
        proposer: sb.block.proposer,
        value: sb.block.id(),
        validity,
    }
}

/// Check a block for voting. `None` means it is not even worth voting against.
fn judge(c: &mut Chain, sb: &SignedBlock) -> Result<Option<ProposedValue<Ctx>>> {
    match c.check(sb, true) {
        Ok(()) => {
            c.save_draft(sb)?;
            Ok(Some(proposed(sb, Validity::Valid)))
        }
        Err(e) => {
            tracing::warn!(height = sb.block.height, "rejected a block: {e:#}");
            Ok(c.seen().contains_key(&sb.block.id()).then(|| proposed(sb, Validity::Invalid)))
        }
    }
}

async fn run(node: Node, mut ch: Channels<Ctx>) -> Result<()> {
    let me = ConsAddr(node.keys.address());
    // Blocks for the next height that arrived before we finished this one.
    // At most one per validator, so nobody can crowd out the rest.
    let mut early: Vec<SignedBlock> = vec![];

    while let Some(msg) = ch.consensus.recv().await {
        // Collected here because nothing may be awaited while the ledger is locked.
        let mut publish = None;
        match msg {
            AppMsg::ConsensusReady { reply } => {
                let c = node.chain();
                let _ = reply.send((Height(c.meta.height + 1), params(&c)));
            }

            AppMsg::StartedRound { height, round, reply_value, .. } => {
                let mut c = node.chain();
                c.round = round.as_u32().unwrap_or(0);
                for sb in std::mem::take(&mut early) {
                    if sb.block.height == height.0 {
                        judge(&mut c, &sb)?;
                    }
                }
                let known = c.drafts().into_iter().filter(|d| d.block.height == height.0 && Round::new(d.block.round) == round);
                let values =
                    known.collect::<Vec<_>>().iter().filter(|d| c.check(d, false).is_ok()).map(|d| proposed(d, Validity::Valid)).collect();
                let _ = reply_value.send(values);
            }

            AppMsg::GetValue { height, round, reply, .. } => {
                let round_n = round.as_u32().ok_or_else(|| eyre!("proposing in no round"))?;
                let mut c = node.chain();
                // Re-use what we already built: two different blocks for one round is double-signing.
                let ours =
                    c.drafts().into_iter().find(|d| d.block.height == height.0 && d.block.round == round_n && d.block.proposer == me);
                let sb = match ours {
                    Some(sb) => sb,
                    None => {
                        // Not judged by our clock: if that is slow, the network's time still counts.
                        let mut sb = c.build(round_n, &node.keys)?;
                        if let Err(e) = c.check(&sb, false) {
                            tracing::error!("built a bad block, proposing an empty one: {e:#}");
                            c.clear_pool();
                            sb = c.build(round_n, &node.keys)?;
                            c.check(&sb, false)?;
                        }
                        c.save_draft(&sb)?;
                        sb
                    }
                };
                let _ = reply.send(LocallyProposedValue::new(height, round, sb.block.id()));
                publish = Some(sb);
            }

            AppMsg::ReceivedProposalPart { part, reply, .. } => {
                let mut answer = None;
                match part.content {
                    StreamContent::Data(Part::Tx(tx)) => {
                        if let Err(e) = node.chain().submit(*tx, false) {
                            tracing::debug!("ignored a transaction: {e:#}");
                        }
                    }
                    StreamContent::Data(Part::Guest(tx, pass)) => {
                        if let Err(e) = node.chain().receive(*tx, Some(pass), false) {
                            tracing::debug!("ignored a newcomer: {e:#}");
                        }
                    }
                    StreamContent::Data(Part::Block(sb)) => {
                        let mut c = node.chain();
                        if sb.block.height == c.meta.height + 1 {
                            // Consensus also keeps two values per round, but always one that two thirds
                            // have voted for. Refusing such a block could stop the chain for good.
                            let mut keeps = ch.value_admission.snapshot();
                            for (id, round) in c.seen() {
                                keeps.admit(Height(sb.block.height), Round::new(*round), id);
                            }
                            if keeps.admit(Height(sb.block.height), Round::new(sb.block.round), &sb.block.id()) {
                                answer = judge(&mut c, &sb)?;
                            }
                        } else if sb.block.height == c.meta.height + 2
                            && early.iter().all(|e| e.block.proposer != sb.block.proposer)
                            && c.set.find(&sb.block.proposer).is_some_and(|v| sb.verify(&c.meta.chain, &v.key))
                        {
                            early.push(*sb);
                        }
                    }
                    StreamContent::Fin => {}
                }
                let _ = reply.send(answer);
            }

            AppMsg::Decided { certificate, reply, .. } => {
                let commit = Commit {
                    round: certificate.round,
                    sigs: certificate.commit_signatures.iter().map(|s| (s.address, s.signature)).collect(),
                };
                let mut c = node.chain();
                if certificate.height.0 == c.meta.height + 1 {
                    c.commit(certificate.value_id, commit)?;
                    tracing::debug!(height = c.meta.height, "committed");
                    node.status.lock().unwrap().fault = None;
                }
                let _ = reply.send(());
            }

            AppMsg::Finalized { certificate, evidence, reply, .. } => {
                let commit = Commit {
                    round: certificate.round,
                    sigs: certificate.commit_signatures.iter().map(|s| (s.address, s.signature)).collect(),
                };
                let mut c = node.chain();
                if certificate.height.0 == c.meta.height + 1 {
                    c.commit(certificate.value_id, commit)?;
                } else {
                    c.extend_commit(certificate.height.0, commit)?;
                }
                for (who, votes) in evidence.votes.iter() {
                    for (a, b) in votes {
                        tracing::warn!(%who, "caught a validator voting twice");
                        c.add_evidence(Evidence::Votes(a.clone(), b.clone()));
                    }
                }
                for (who, proposals) in evidence.proposals.iter() {
                    for (a, b) in proposals {
                        tracing::warn!(%who, "caught a validator proposing twice");
                        c.add_evidence(Evidence::Proposals(a.clone(), b.clone()));
                    }
                }
                let _ = reply.send(params(&c));
            }

            AppMsg::ProcessSyncedValue { height, value_bytes, certificate_value_id, reply, .. } => {
                let mut c = node.chain();
                let outcome = match borsh::from_slice::<SignedBlock>(&value_bytes) {
                    // The certificate covers the block but not its signature, which a peer could have damaged.
                    Ok(sb) if c.set.find(&sb.block.proposer).is_some_and(|v| !sb.verify(&c.meta.chain, &v.key)) => {
                        SyncedValueOutcome::PeerFault
                    }
                    Ok(sb) if sb.block.id() == certificate_value_id => match c.check(&sb, false) {
                        Ok(()) => {
                            c.save_draft(&sb)?;
                            SyncedValueOutcome::Verdict(proposed(&sb, Validity::Valid))
                        }
                        Err(e) => {
                            // Two thirds signed it and we disagree: the problem is on our side.
                            tracing::error!(%height, "cannot follow the network: {e:#}");
                            node.status.lock().unwrap().fault = Some(format!("cannot follow the network ({e:#}); update the game"));
                            SyncedValueOutcome::LocalTransientError
                        }
                    },
                    _ => SyncedValueOutcome::PeerFault,
                };
                let _ = reply.send(outcome);
            }

            AppMsg::GetDecidedValues { range, reply } => {
                let c = node.chain();
                let mut size = 0;
                let mut values = vec![];
                for h in range.start().0..=range.end().0.min(range.start().0.saturating_add(100)) {
                    let Some(t) = c.tip(h) else { break };
                    let bytes = borsh::to_vec(&t.block)?;
                    size += bytes.len();
                    if size > 3 << 20 {
                        break;
                    }
                    values.push(RawDecidedValue::new(bytes.into(), certificate(h, t.block.block.id(), t.commit)));
                }
                let _ = reply.send(values);
            }

            AppMsg::GetHistoryMinHeight { reply } => {
                let _ = reply.send(Height(node.chain().first_block()));
            }

            AppMsg::RestreamProposal { value_id, .. } => publish = node.chain().draft(&value_id),

            AppMsg::ExtendVote { reply, .. } => {
                let _ = reply.send(None);
            }
            AppMsg::VerifyVoteExtensions { reply, .. } => {
                let _ = reply.send(vec![]);
            }
        }
        if let Some(sb) = publish {
            let _ = ch.network.send(NetworkMsg::PublishProposalPart(wrap(Part::Block(Box::new(sb))))).await;
        }
    }
    Err(eyre!("the consensus engine stopped"))
}

/// A brand-new network with this machine as its first validator. The founder stakes no more than anyone
/// must, so opening staking later does not hand them the realm.
pub fn found(dir: &Path, name: &str, w: &Wallet, keys: &NodeKeys, archive: bool) -> Result<Chain> {
    let founder = Founder { addr: w.addr, name: name.into(), gold: 500, stake: MIN_STAKE, keys: keys.public() };
    Chain::create(dir, &Genesis { name: "Skyechain".into(), time_ms: now_ms(), founders: vec![founder], open: false }, archive)
}
