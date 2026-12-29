//! The player's wallet key and this machine's node keys.
use std::io::Write;
use std::path::Path;

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use eyre::{bail, eyre, Result};
use malachite_ed25519::PrivateKey;
use schnorrkel::vrf::{VRFPreOut, VRFProof};
use schnorrkel::{ExpansionMode, Keypair, MiniSecretKey};

use crate::state::{address, sha, Addr, Hash};
use crate::types::{bond_message, Action, ValidatorKeys};

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("the operating system has no randomness");
    b
}

/// Write a secret so only this user can read it, never leaving a half-written file behind.
fn write_secret(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

const PLAIN: &[u8] = b"skyechain-key-1\n";
const LOCKED: &[u8] = b"skyechain-locked-1\n";

fn stretch(passphrase: &str, salt: &[u8]) -> [u8; 32] {
    let mut k = [0; 32];
    let params = Params::new(64 * 1024, 3, 1, Some(32)).unwrap();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(passphrase.as_bytes(), salt, &mut k).unwrap();
    k
}

#[derive(Clone)]
pub struct Wallet {
    seed: [u8; 32],
    pub key: PrivateKey,
    pub addr: Addr,
}

impl Wallet {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        let key = PrivateKey::from(seed);
        Wallet { seed, addr: address(key.public_key().as_bytes()), key }
    }
    pub fn random() -> Self {
        Self::from_seed(random())
    }
    pub fn is_locked(path: &Path) -> bool {
        std::fs::read(path).is_ok_and(|b| b.starts_with(LOCKED))
    }
    /// Open the wallet, creating it on first run.
    pub fn open(path: &Path, passphrase: &str) -> Result<Self> {
        if !path.exists() {
            let w = Self::random();
            w.save(path, passphrase)?;
            return Ok(w);
        }
        let b = std::fs::read(path)?;
        if let Some(seed) = b.strip_prefix(PLAIN) {
            return Ok(Self::from_seed(seed.try_into().map_err(|_| eyre!("the wallet file is damaged"))?));
        }
        let Some(b) = b.strip_prefix(LOCKED).filter(|b| b.len() > 40) else { bail!("the wallet file is damaged") };
        let cipher = XChaCha20Poly1305::new(&stretch(passphrase, &b[..16]).into());
        let seed = cipher.decrypt(XNonce::from_slice(&b[16..40]), &b[40..]).map_err(|_| eyre!("wrong passphrase"))?;
        Ok(Self::from_seed(seed.try_into().map_err(|_| eyre!("the wallet file is damaged"))?))
    }
    /// An empty passphrase stores the key unencrypted, protected only by file permissions.
    pub fn save(&self, path: &Path, passphrase: &str) -> Result<()> {
        if passphrase.is_empty() {
            return write_secret(path, &[PLAIN, &self.seed].concat());
        }
        let (salt, nonce) = (random::<16>(), random::<24>());
        let cipher = XChaCha20Poly1305::new(&stretch(passphrase, &salt).into());
        let sealed = cipher.encrypt(XNonce::from_slice(&nonce), &self.seed[..]).map_err(|_| eyre!("encryption failed"))?;
        write_secret(path, &[LOCKED, &salt, &nonce, &sealed].concat())
    }
}

/// Random per data folder and never derived from the wallet: running one wallet on two PCs
/// must not make two copies of a validator, which would get it slashed.
#[derive(Clone)]
pub struct NodeKeys {
    pub consensus: PrivateKey,
    pub network: [u8; 32],
    vrf: Keypair,
}

impl NodeKeys {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        NodeKeys {
            consensus: PrivateKey::from(sha(&[b"consensus", &seed])),
            network: sha(&[b"network", &seed]),
            vrf: MiniSecretKey::from_bytes(&sha(&[b"vrf", &seed])).unwrap().expand_to_keypair(ExpansionMode::Ed25519),
        }
    }
    pub fn random() -> Self {
        Self::from_seed(random())
    }
    pub fn open(path: &Path) -> Result<Self> {
        if !path.exists() {
            write_secret(path, &random::<32>())?;
        }
        Ok(Self::from_seed(std::fs::read(path)?.try_into().map_err(|_| eyre!("the node key file is damaged"))?))
    }
    pub fn public(&self) -> ValidatorKeys {
        ValidatorKeys { consensus: *self.consensus.public_key().as_bytes(), vrf: self.vrf.public.to_bytes() }
    }
    pub fn address(&self) -> Addr {
        address(&self.public().consensus)
    }
    pub fn bond(&self, chain: &Hash, owner: &Addr, gold: u64) -> Action {
        let keys = self.public();
        Action::Bond { gold, keys, proof: self.consensus.sign(&bond_message(chain, owner, &keys)).to_bytes() }
    }
    /// The one and only random value this validator can contribute at this height.
    pub fn beacon(&self, chain: &Hash, height: u64, prev: &Hash) -> ([u8; 32], [u8; 64]) {
        let (io, proof, _) = self.vrf.vrf_sign(schnorrkel::signing_context(b"skyechain/beacon").bytes(&beacon_input(chain, height, prev)));
        (io.to_preout().to_bytes(), proof.to_bytes())
    }
}

fn beacon_input(chain: &Hash, height: u64, prev: &Hash) -> Vec<u8> {
    [&chain[..], &height.to_be_bytes(), prev].concat()
}

/// Check a proposer's VRF and return the next beacon.
pub fn next_beacon(chain: &Hash, height: u64, prev: &Hash, vrf: &[u8; 32], out: &[u8; 32], proof: &[u8; 64]) -> Option<Hash> {
    let t = schnorrkel::signing_context(b"skyechain/beacon").bytes(&beacon_input(chain, height, prev));
    let key = schnorrkel::PublicKey::from_bytes(vrf).ok()?;
    let (io, _) = key.vrf_verify(t, &VRFPreOut::from_bytes(out).ok()?, &VRFProof::from_bytes(proof).ok()?).ok()?;
    Some(sha(&[prev, &io.make_bytes::<[u8; 32]>(b"skyechain/beacon/out")]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallet_survives_saving_and_rejects_a_wrong_passphrase() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wallet.key");
        let w = Wallet::open(&path, "").unwrap();
        assert_eq!(Wallet::open(&path, "").unwrap().addr, w.addr);
        w.save(&path, "correct horse").unwrap();
        assert!(Wallet::is_locked(&path));
        assert!(!std::fs::read(&path).unwrap().windows(32).any(|x| x == w.seed));
        assert_eq!(Wallet::open(&path, "correct horse").unwrap().addr, w.addr);
        assert!(Wallet::open(&path, "wrong").is_err());
    }

    #[test]
    fn beacon_is_unique_and_verifiable() {
        let k = NodeKeys::random();
        let (chain, prev) = ([1; 32], [2; 32]);
        let (out, proof) = k.beacon(&chain, 5, &prev);
        // The proof is randomised, the value is not: a proposer cannot re-roll it.
        assert_eq!(out, k.beacon(&chain, 5, &prev).0);
        let vrf = k.public().vrf;
        assert!(next_beacon(&chain, 5, &prev, &vrf, &out, &proof).is_some());
        assert!(next_beacon(&chain, 6, &prev, &vrf, &out, &proof).is_none());
        assert!(next_beacon(&chain, 5, &prev, &NodeKeys::random().public().vrf, &out, &proof).is_none());
        let mut forged = out;
        forged[0] ^= 1;
        assert!(next_beacon(&chain, 5, &prev, &vrf, &forged, &proof).is_none());
    }
}
