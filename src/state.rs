//! Key/value state, its layered write buffers, and the incremental state commitment.
use std::collections::BTreeMap;

use borsh::{BorshDeserialize, BorshSerialize};
use sha2::{Digest, Sha256};
use sha3::digest::{ExtendableOutput, Update, XofReader};
use sha3::Shake256;

pub type Addr = [u8; 20];
pub type Hash = [u8; 32];
pub type Kv = (Vec<u8>, Vec<u8>);
pub type Writes = BTreeMap<Vec<u8>, Option<Vec<u8>>>;

pub fn sha(parts: &[&[u8]]) -> Hash {
    let mut h = Sha256::new();
    for p in parts {
        Digest::update(&mut h, p);
    }
    h.finalize().into()
}

pub fn address(public_key: &[u8; 32]) -> Addr {
    sha(&[public_key])[..20].try_into().unwrap()
}

pub trait Read {
    fn get_raw(&self, k: &[u8]) -> Option<Vec<u8>>;
    /// Entries with `from <= key < to`, in key order.
    fn range(&self, from: &[u8], to: &[u8]) -> Vec<Kv>;

    fn get<T: BorshDeserialize>(&self, k: impl AsRef<[u8]>) -> Option<T> {
        // Undecodable state means a corrupt disk: stop rather than vote on garbage.
        self.get_raw(k.as_ref()).map(|v| borsh::from_slice(&v).expect("corrupt chain state"))
    }
    fn prefix<T: BorshDeserialize>(&self, p: &[u8]) -> Vec<T> {
        let mut end = p.to_vec();
        *end.last_mut().unwrap() += 1;
        self.range(p, &end).into_iter().map(|(_, v)| borsh::from_slice(&v).expect("corrupt chain state")).collect()
    }
}

/// A key, and the buffered write it had before, if any.
type Undo = (Vec<u8>, Option<Option<Vec<u8>>>);

/// Buffered writes on top of another reader. `None` is a deletion.
pub struct Overlay<'a, R: Read> {
    pub base: &'a R,
    pub writes: Writes,
    /// What each write since the last `clear` replaced, so a failed transaction can be undone.
    pub undo: Vec<Undo>,
}

impl<'a, R: Read> Overlay<'a, R> {
    pub fn new(base: &'a R) -> Self {
        Overlay { base, writes: Writes::new(), undo: vec![] }
    }
    pub fn put(&mut self, k: impl AsRef<[u8]>, v: &impl BorshSerialize) {
        self.write(k.as_ref(), Some(borsh::to_vec(v).unwrap()));
    }
    pub fn del(&mut self, k: impl AsRef<[u8]>) {
        self.write(k.as_ref(), None);
    }
    fn write(&mut self, k: &[u8], v: Option<Vec<u8>>) {
        let old = self.writes.insert(k.to_vec(), v);
        self.undo.push((k.to_vec(), old));
    }
    pub fn rollback(&mut self) {
        while let Some((k, old)) = self.undo.pop() {
            match old {
                Some(v) => self.writes.insert(k, v),
                None => self.writes.remove(&k),
            };
        }
    }
}

impl<R: Read> Read for Overlay<'_, R> {
    fn get_raw(&self, k: &[u8]) -> Option<Vec<u8>> {
        match self.writes.get(k) {
            Some(v) => v.clone(),
            None => self.base.get_raw(k),
        }
    }
    fn range(&self, from: &[u8], to: &[u8]) -> Vec<Kv> {
        let mut all: BTreeMap<_, _> = self.base.range(from, to).into_iter().collect();
        for (k, v) in self.writes.range(from.to_vec()..to.to_vec()) {
            match v {
                Some(v) => all.insert(k.clone(), v.clone()),
                None => all.remove(k),
            };
        }
        all.into_iter().collect()
    }
}

/// LtHash16: a set hash that updates in O(writes) per block, while a downloaded snapshot can
/// still be checked against the root that two thirds of the validators signed.
#[derive(Clone, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct LtHash(Vec<u16>);

impl Default for LtHash {
    fn default() -> Self {
        LtHash(vec![0; 1024])
    }
}

impl LtHash {
    pub fn of(kvs: &[Kv]) -> Self {
        let mut h = Self::default();
        kvs.iter().for_each(|(k, v)| h.mix(k, v, true));
        h
    }
    pub fn mix(&mut self, k: &[u8], v: &[u8], add: bool) {
        let mut h = Shake256::default();
        h.update(&(k.len() as u32).to_be_bytes());
        h.update(k);
        h.update(v);
        let mut buf = [0u8; 2048];
        h.finalize_xof().read(&mut buf);
        for (lane, b) in self.0.iter_mut().zip(buf.as_chunks::<2>().0) {
            let d = u16::from_le_bytes(*b);
            *lane = if add { lane.wrapping_add(d) } else { lane.wrapping_sub(d) };
        }
    }
    pub fn apply(&mut self, base: &impl Read, writes: &Writes) {
        for (k, v) in writes {
            if let Some(old) = base.get_raw(k) {
                self.mix(k, &old, false);
            }
            if let Some(new) = v {
                self.mix(k, new, true);
            }
        }
    }
    pub fn root(&self) -> Hash {
        sha(&[&borsh::to_vec(&self.0).unwrap()])
    }
}
