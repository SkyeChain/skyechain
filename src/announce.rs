//! Says what this node has to say until it is in a block, and notices when nobody hears it.
use std::time::Duration;

use malachite::app::engine::network::{Multiaddr, PersistentPeerError};
use malachite::app::streaming::{StreamContent, StreamId, StreamMessage};
use malachite::{NetworkMsg, NetworkRequest};
use tokio::sync::mpsc;

use crate::bft::{Ctx, Part};
use crate::chain::now_ms;
use crate::node::Node;

/// Ticks of having something to say and nobody listening before the connections are made anew.
const DEAF_AFTER: u32 = 5;

pub(crate) fn wrap(part: Part) -> StreamMessage<Part> {
    // The id only has to be unique, so gossip does not mistake a re-announcement for a duplicate.
    let id = [now_ms().to_be_bytes(), (std::process::id() as u64).to_be_bytes()].concat();
    StreamMessage::new(StreamId::new(id.into()), 0, StreamContent::Data(part))
}

/// Sends our transactions, repeating them until they are in a block, and counts peers.
///
/// A peer says what it listens to only when it first connects. When a connection dies on our side alone, the
/// peer takes the next one for a second line and stays silent, and nothing we say reaches it. Hanging up on
/// it and calling again a tick later starts afresh, once the peer has given up on the dead line too.
pub(crate) async fn announce(
    node: Node,
    mut rx: mpsc::UnboundedReceiver<Part>,
    net: mpsc::Sender<NetworkMsg<Ctx>>,
    req: mpsc::Sender<NetworkRequest>,
) {
    let mut tick = tokio::time::interval(Duration::from_secs(4));
    let (mut n, mut deaf) = (0u32, 0u32);
    let mut lost = false;
    let mut redial: Vec<Multiaddr> = vec![];
    loop {
        tokio::select! {
            part = rx.recv() => {
                let Some(part) = part else { return };
                let _ = net.send(NetworkMsg::PublishProposalPart(wrap(part))).await;
            }
            _ = tick.tick() => {
                let ours = { let c = node.chain(); c.own_pending() };
                let mut failed = vec![];
                for addr in redial.drain(..) {
                    match NetworkRequest::add_persistent_peer(&req, addr.clone()).await {
                        Ok(Ok(()) | Err(PersistentPeerError::AlreadyExists)) => {}
                        _ => failed.push(addr),
                    }
                }
                redial = failed;
                if let Ok(Some(d)) = NetworkRequest::dump_state(&req).await {
                    let alone = d.peers.values().all(|p| p.topics.is_empty());
                    // Someone we reach only through a crowded peer is in nobody's circle, but is heard.
                    let unheard = !ours.is_empty() && !d.peers.is_empty() && alone;
                    deaf = if unheard { deaf + 1 } else { 0 };
                    lost = (lost || deaf >= DEAF_AFTER) && alone && !ours.is_empty();
                    node.set_peers(d.peers.len(), lost);
                    if deaf >= DEAF_AFTER {
                        deaf = 0;
                        tracing::warn!("nobody listens to this node; connecting again");
                        for addr in d.persistent_peer_addrs {
                            if let Ok(Ok(())) = NetworkRequest::remove_persistent_peer(&req, addr.clone()).await {
                                redial.push(addr);
                            }
                        }
                    }
                }
                n += 1;
                if n.is_multiple_of(4) {
                    for part in ours {
                        let _ = net.send(NetworkMsg::PublishProposalPart(wrap(part))).await;
                    }
                }
            }
        }
    }
}
