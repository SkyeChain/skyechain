//! Our types plugged into Malachite, the Tendermint BFT engine. Consensus only ever sees a
//! block's 32-byte id; block bodies travel as a single signed part.
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use borsh::{BorshDeserialize, BorshSerialize};
use bytes::Bytes;
use malachite::app::streaming::StreamMessage;
use malachite::app::types::codec::{Codec, HasEncodedLen};
use malachite::app::types::core::{
    self as core, Context, ExtendedCommitCertificate, ExtendedCommitSignature, LinearTimeouts, NilOrVal, Round, SignedExtension,
    SignedMessage, SigningScheme, ValidatorProof, VoteExtensionScope, VoteType,
};
use malachite::app::types::sync::{RawDecidedValue, Request, Response, Status};
use malachite::app::types::{ProposedValue, SignedConsensusMsg};
use malachite_app::consensus::LivenessMsg;
use malachite_ed25519::{Ed25519, PrivateKey, PublicKey};
use malachite_signing::{Error as SignError, Signer, VerificationResult, Verifier};

use crate::state::{address, sha, Addr, Hash};
use crate::types::{Active, Pass, Tx};

#[derive(Copy, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, BorshSerialize, BorshDeserialize)]
pub struct Height(pub u64);

impl fmt::Display for Height {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl core::Height for Height {
    const ZERO: Self = Height(0);
    const INITIAL: Self = Height(1);
    fn increment_by(&self, n: u64) -> Self {
        Height(self.0 + n)
    }
    fn decrement_by(&self, n: u64) -> Option<Self> {
        self.0.checked_sub(n).map(Height)
    }
    fn as_u64(&self) -> u64 {
        self.0
    }
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug, BorshSerialize, BorshDeserialize)]
pub struct ConsAddr(pub Addr);

impl fmt::Display for ConsAddr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}
impl core::Address for ConsAddr {}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug, BorshSerialize, BorshDeserialize)]
pub struct BlockId(pub Hash);

impl fmt::Display for BlockId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&hex::encode(&self.0[..6]))
    }
}
impl core::Value for BlockId {
    type Id = BlockId;
    fn id(&self) -> BlockId {
        *self
    }
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, BorshSerialize, BorshDeserialize)]
pub struct Sig(pub [u8; 64]);

impl fmt::Debug for Sig {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Sig({})", hex::encode(&self.0[..4]))
    }
}

/// Ed25519 with a signature type we can serialise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scheme;

impl SigningScheme for Scheme {
    type DecodingError = String;
    type Signature = Sig;
    type PublicKey = PublicKey;
    type PrivateKey = PrivateKey;
    fn decode_signature(bytes: &[u8]) -> Result<Sig, String> {
        bytes.try_into().map(Sig).map_err(|_| "bad signature length".into())
    }
    fn encode_signature(s: &Sig) -> Vec<u8> {
        s.0.to_vec()
    }
    fn decode_public_key(bytes: &[u8]) -> Result<PublicKey, String> {
        Ed25519::decode_public_key(bytes).map_err(|e| e.to_string())
    }
    fn encode_public_key(k: &PublicKey) -> Vec<u8> {
        k.as_bytes().to_vec()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Vote {
    pub kind: VoteType,
    pub height: Height,
    pub round: Round,
    pub value: NilOrVal<BlockId>,
    pub address: ConsAddr,
}

impl core::Vote<Ctx> for Vote {
    fn height(&self) -> Height {
        self.height
    }
    fn round(&self) -> Round {
        self.round
    }
    fn value(&self) -> &NilOrVal<BlockId> {
        &self.value
    }
    fn take_value(self) -> NilOrVal<BlockId> {
        self.value
    }
    fn vote_type(&self) -> VoteType {
        self.kind
    }
    fn validator_address(&self) -> &ConsAddr {
        &self.address
    }
    fn extension(&self) -> Option<&SignedExtension<Ctx>> {
        None
    }
    fn take_extension(&mut self) -> Option<SignedExtension<Ctx>> {
        None
    }
    fn extend(self, _: SignedExtension<Ctx>) -> Self {
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Proposal {
    pub height: Height,
    pub round: Round,
    pub value: BlockId,
    pub pol_round: Round,
    pub address: ConsAddr,
}

impl core::Proposal<Ctx> for Proposal {
    fn height(&self) -> Height {
        self.height
    }
    fn round(&self) -> Round {
        self.round
    }
    fn value(&self) -> &BlockId {
        &self.value
    }
    fn take_value(self) -> BlockId {
        self.value
    }
    fn pol_round(&self) -> Round {
        self.pol_round
    }
    fn validator_address(&self) -> &ConsAddr {
        &self.address
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Validator {
    pub address: ConsAddr,
    pub key: PublicKey,
    pub vrf: [u8; 32],
    pub owner: Addr,
    pub power: u64,
}

impl core::Validator<Ctx> for Validator {
    fn address(&self) -> &ConsAddr {
        &self.address
    }
    fn public_key(&self) -> &PublicKey {
        &self.key
    }
    fn voting_power(&self) -> u64 {
        self.power
    }
}

/// The validators of one height, plus the random beacon that decides who proposes in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatorSet {
    pub list: Arc<Vec<Validator>>,
    pub seed: Hash,
}

impl ValidatorSet {
    pub fn new(active: &[Active], seed: Hash) -> Self {
        let list = active
            .iter()
            .map(|a| Validator {
                address: ConsAddr(address(&a.keys.consensus)),
                key: PublicKey::from_bytes(a.keys.consensus).expect("key was checked when bonded"),
                vrf: a.keys.vrf,
                owner: a.owner,
                power: a.power,
            })
            .collect();
        ValidatorSet { list: Arc::new(list), seed }
    }
    pub fn find(&self, a: &ConsAddr) -> Option<&Validator> {
        self.list.iter().find(|v| v.address == *a)
    }
    pub fn total(&self) -> u64 {
        self.list.iter().map(|v| v.power).sum()
    }
    /// Stake-weighted and unpredictable until the previous block is final.
    pub fn proposer(&self, height: Height, round: Round) -> &Validator {
        let h = sha(&[b"skyechain/proposer", &self.seed, &height.0.to_be_bytes(), &round.as_i64().to_be_bytes()]);
        let mut x = u64::from_be_bytes(h[..8].try_into().unwrap()) % self.total();
        for v in self.list.iter() {
            if x < v.power {
                return v;
            }
            x -= v.power;
        }
        unreachable!()
    }
}

impl core::ValidatorSet<Ctx> for ValidatorSet {
    fn count(&self) -> usize {
        self.list.len()
    }
    fn total_voting_power(&self) -> u64 {
        self.total()
    }
    fn get_by_address(&self, a: &ConsAddr) -> Option<&Validator> {
        self.find(a)
    }
    fn get_by_index(&self, i: usize) -> Option<&Validator> {
        self.list.get(i)
    }
}

/// What travels on the block channel.
#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub enum Part {
    Block(Box<SignedBlock>),
    Tx(Box<Tx>),
    /// A registration, with the word of the player they join through.
    Guest(Box<Tx>, Pass),
}
impl Eq for Part {}
impl core::ProposalPart<Ctx> for Part {
    fn is_first(&self) -> bool {
        true
    }
    fn is_last(&self) -> bool {
        true
    }
}

#[derive(Clone, Debug)]
pub struct Ctx;

impl Context for Ctx {
    type Address = ConsAddr;
    type Height = Height;
    type ProposalPart = Part;
    type Proposal = Proposal;
    type Validator = Validator;
    type ValidatorSet = ValidatorSet;
    type Timeouts = LinearTimeouts;
    type Value = BlockId;
    type Vote = Vote;
    type Extension = Bytes;
    type SigningScheme = Scheme;

    fn select_proposer<'a>(&self, set: &'a ValidatorSet, height: Height, round: Round) -> &'a Validator {
        set.proposer(height, round)
    }
    fn new_proposal(&self, height: Height, round: Round, value: BlockId, pol_round: Round, address: ConsAddr) -> Proposal {
        Proposal { height, round, value, pol_round, address }
    }
    fn new_prevote(&self, height: Height, round: Round, value: NilOrVal<BlockId>, address: ConsAddr) -> Vote {
        Vote { kind: VoteType::Prevote, height, round, value, address }
    }
    fn new_precommit(&self, height: Height, round: Round, value: NilOrVal<BlockId>, address: ConsAddr) -> Vote {
        Vote { kind: VoteType::Precommit, height, round, value, address }
    }
}

pub type SignedVote = SignedMessage<Ctx, Vote>;
pub type SignedProposal = SignedMessage<Ctx, Proposal>;

/// Proof that a validator signed two different things for the same step.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum Evidence {
    Votes(SignedVote, SignedVote),
    Proposals(SignedProposal, SignedProposal),
}

impl Evidence {
    pub fn offender(&self) -> ConsAddr {
        match self {
            Evidence::Votes(a, _) => a.message.address,
            Evidence::Proposals(a, _) => a.message.address,
        }
    }
    pub fn height(&self) -> u64 {
        match self {
            Evidence::Votes(a, _) => a.message.height.0,
            Evidence::Proposals(a, _) => a.message.height.0,
        }
    }
    /// Self-contained: needs only the offender's public key.
    pub fn proves(&self, chain: &Hash, key: &PublicKey) -> bool {
        match self {
            Evidence::Votes(a, b) => {
                let (x, y) = (&a.message, &b.message);
                (x.kind, x.height, x.round, x.address) == (y.kind, y.height, y.round, y.address)
                    && x.value != y.value
                    && check(chain, VOTE, x, &a.signature, key)
                    && check(chain, VOTE, y, &b.signature, key)
            }
            Evidence::Proposals(a, b) => {
                let (x, y) = (&a.message, &b.message);
                (x.height, x.round, x.address) == (y.height, y.round, y.address)
                    && x.value != y.value
                    && check(chain, PROPOSAL, x, &a.signature, key)
                    && check(chain, PROPOSAL, y, &b.signature, key)
            }
        }
    }
}

/// The signatures that finalised the previous block.
#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Commit {
    pub round: Round,
    pub sigs: Vec<(ConsAddr, Sig)>,
}

impl Commit {
    /// True if more than two thirds of `set` signed `id` at `height`, with no strangers or repeats.
    pub fn proves(&self, chain: &Hash, set: &ValidatorSet, height: u64, id: BlockId) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        let mut power = 0u64;
        for (who, sig) in &self.sigs {
            let vote = Ctx.new_precommit(Height(height), self.round, NilOrVal::Val(id), *who);
            match set.find(who) {
                Some(v) if seen.insert(who) && check(chain, VOTE, &vote, sig, &v.key) => power += v.power,
                _ => return false,
            }
        }
        power as u128 * 3 > set.total() as u128 * 2
    }
    /// True if more than a third of `known` signed `id`, whoever else did. At least one of them is honest,
    /// and an honest signer only signs what the realm agreed on.
    pub fn vouched_by(&self, chain: &Hash, known: &ValidatorSet, height: u64, id: BlockId) -> bool {
        let mut seen = std::collections::BTreeSet::new();
        let power: u64 = self
            .sigs
            .iter()
            .filter_map(|(who, sig)| {
                let vote = Ctx.new_precommit(Height(height), self.round, NilOrVal::Val(id), *who);
                known.find(who).filter(|v| seen.insert(*who) && check(chain, VOTE, &vote, sig, &v.key))
            })
            .map(|v| v.power)
            .sum();
        power as u128 * 3 > known.total() as u128
    }
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Block {
    pub height: u64,
    pub round: u32,
    pub time_ms: u64,
    pub prev: Hash,
    /// Commitment to the whole game state after the previous block.
    pub root: Hash,
    pub proposer: ConsAddr,
    pub vrf_out: [u8; 32],
    pub vrf_proof: [u8; 64],
    pub commit: Option<Commit>,
    pub evidence: Vec<Evidence>,
    pub txs: Vec<Tx>,
}

#[derive(Clone, Debug, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct SignedBlock {
    pub block: Block,
    pub sig: Sig,
}

impl Block {
    pub fn id(&self) -> BlockId {
        BlockId(sha(&[b"skyechain/block", &borsh::to_vec(self).unwrap()]))
    }
}

const VOTE: &str = "skyechain/vote/v1";
const PROPOSAL: &str = "skyechain/proposal/v1";
const BLOCK: &str = "skyechain/block/v1";

fn message(chain: &Hash, domain: &str, m: &impl BorshSerialize) -> Vec<u8> {
    borsh::to_vec(&(domain, chain, m)).unwrap()
}
fn check(chain: &Hash, domain: &str, m: &impl BorshSerialize, sig: &Sig, key: &PublicKey) -> bool {
    key.verify(&message(chain, domain, m), &malachite_ed25519::Signature::from_bytes(sig.0)).is_ok()
}

/// Signs and verifies consensus messages. Every signature is bound to one chain id.
#[derive(Clone)]
pub struct Keyring {
    pub chain: Hash,
    pub key: PrivateKey,
}

impl Keyring {
    fn sign(&self, domain: &str, m: &impl BorshSerialize) -> Sig {
        Sig(self.key.sign(&message(&self.chain, domain, m)).to_bytes())
    }
    pub fn sign_block(&self, block: Block) -> SignedBlock {
        SignedBlock { sig: self.sign(BLOCK, &block.id().0), block }
    }
    pub fn signed_vote(&self, v: Vote) -> SignedVote {
        SignedMessage::new(v.clone(), self.sign(VOTE, &v))
    }
}

impl SignedBlock {
    pub fn verify(&self, chain: &Hash, key: &PublicKey) -> bool {
        check(chain, BLOCK, &self.block.id().0, &self.sig, key)
    }
}

type Verdict = Result<VerificationResult, SignError>;

#[async_trait]
impl Verifier<Ctx> for Keyring {
    async fn verify_signed_vote(&self, v: &Vote, s: &Sig, k: &PublicKey) -> Verdict {
        Ok(VerificationResult::from_bool(check(&self.chain, VOTE, v, s, k)))
    }
    async fn verify_signed_proposal(&self, p: &Proposal, s: &Sig, k: &PublicKey) -> Verdict {
        Ok(VerificationResult::from_bool(check(&self.chain, PROPOSAL, p, s, k)))
    }
    async fn verify_signed_vote_extension(&self, _: &VoteExtensionScope<Ctx>, _: &Bytes, _: &Sig, _: &PublicKey) -> Verdict {
        Ok(VerificationResult::Invalid) // we do not use vote extensions
    }
    async fn verify_validator_proof(&self, p: &ValidatorProof<Ctx>) -> Verdict {
        let ok = Scheme::decode_public_key(&p.public_key)
            .is_ok_and(|k| k.verify(&p.preimage(), &malachite_ed25519::Signature::from_bytes(p.signature.0)).is_ok());
        Ok(VerificationResult::from_bool(ok))
    }
}

#[async_trait]
impl Signer<Ctx> for Keyring {
    async fn sign_vote(&self, v: Vote) -> Result<Option<SignedVote>, SignError> {
        Ok(Some(self.signed_vote(v)))
    }
    async fn sign_proposal(&self, p: Proposal) -> Result<Option<SignedProposal>, SignError> {
        let sig = self.sign(PROPOSAL, &p);
        Ok(Some(SignedMessage::new(p, sig)))
    }
    async fn sign_vote_extension(&self, _: VoteExtensionScope<Ctx>, _: Bytes) -> Result<SignedExtension<Ctx>, SignError> {
        Err(SignError::from_source("vote extensions are not used"))
    }
    async fn sign_validator_proof(&self, public_key: Vec<u8>, peer_id: Vec<u8>) -> Result<ValidatorProof<Ctx>, SignError> {
        let sig = self.key.sign(&ValidatorProof::<Ctx>::signing_bytes(&public_key, &peer_id));
        Ok(ValidatorProof::new(public_key, peer_id, Sig(sig.to_bytes())))
    }
}

/// Borsh on the wire and in the crash log.
#[derive(Clone, Copy, Debug)]
pub struct Wire;

macro_rules! wire {
    ($($t:ty),* $(,)?) => {$(
        impl Codec<$t> for Wire {
            type Error = std::io::Error;
            fn decode(&self, b: Bytes) -> std::io::Result<$t> {
                borsh::from_slice(&b)
            }
            fn encode(&self, m: &$t) -> std::io::Result<Bytes> {
                borsh::to_vec(m).map(Into::into)
            }
        }
    )*};
}
wire!(
    Part,
    StreamMessage<Part>,
    SignedConsensusMsg<Ctx>,
    LivenessMsg<Ctx>,
    ProposedValue<Ctx>,
    core::PolkaCertificate<Ctx>,
    Status<Ctx>,
    Request<Ctx>
);

impl Codec<ValidatorProof<Ctx>> for Wire {
    type Error = std::io::Error;
    fn decode(&self, b: Bytes) -> std::io::Result<ValidatorProof<Ctx>> {
        let (k, p, s): (Vec<u8>, Vec<u8>, Sig) = borsh::from_slice(&b)?;
        Ok(ValidatorProof::new(k, p, s))
    }
    fn encode(&self, m: &ValidatorProof<Ctx>) -> std::io::Result<Bytes> {
        borsh::to_vec(&(&m.public_key, &m.peer_id, &m.signature)).map(Into::into)
    }
}

type WireValue = (Vec<u8>, Height, BlockId, Commit);

pub fn commit_of(c: &ExtendedCommitCertificate<Ctx>) -> Commit {
    Commit { round: c.round, sigs: c.commit_signatures.iter().map(|s| (s.address, s.signature)).collect() }
}

pub fn certificate(height: u64, id: BlockId, c: Commit) -> ExtendedCommitCertificate<Ctx> {
    let commit_signatures = c.sigs.into_iter().map(|(a, s)| ExtendedCommitSignature::new(a, s, None)).collect();
    ExtendedCommitCertificate { height: Height(height), round: c.round, value_id: id, commit_signatures }
}

impl Codec<Response<Ctx>> for Wire {
    type Error = std::io::Error;
    fn decode(&self, b: Bytes) -> std::io::Result<Response<Ctx>> {
        let (start, values): (Height, Vec<WireValue>) = borsh::from_slice(&b)?;
        let values = values.into_iter().map(|(v, h, id, c)| RawDecidedValue::new(v.into(), certificate(h.0, id, c))).collect();
        Ok(Response::ValueResponse(malachite_sync::ValueResponse::new(start, values)))
    }
    fn encode(&self, m: &Response<Ctx>) -> std::io::Result<Bytes> {
        let Response::ValueResponse(r) = m;
        let values: Vec<WireValue> = r
            .values
            .iter()
            .map(|v| (v.value_bytes.to_vec(), v.certificate.height, v.certificate.value_id, commit_of(&v.certificate)))
            .collect();
        borsh::to_vec(&(r.start_height, values)).map(Into::into)
    }
}
impl HasEncodedLen<Response<Ctx>> for Wire {
    fn encoded_len(&self, m: &Response<Ctx>) -> std::io::Result<usize> {
        self.encode(m).map(|b| b.len())
    }
}
