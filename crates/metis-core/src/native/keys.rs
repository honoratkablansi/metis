//! Wallet keys from a 32-byte master seed, derived the way the TypeScript
//! wallet SDK does it (`@midnightntwrk/wallet-sdk-hd` 4.0.0,
//! `WalletSeeds.fromMasterSeed`): BIP32 over secp256k1, path
//! `m/44'/2400'/<account>'/<role>/<index>`, account 0 and index 0, and the
//! 32-byte private key at each leaf used as that wallet's seed.
//!
//! Roles used here: 0 NIGHT (unshielded, external) and 2 DUST (3 is Zswap,
//! shielded, which a notarization doesn't need). The same
//! paths are used by midnight-node's toolkit (`ledger/helpers/.../wallet/hd.rs`).

use anyhow::{Context as _, Result, anyhow};
use bech32::{Bech32m, Hrp};
use bip32::{DerivationPath, XPrv};
use midnight_base_crypto::schnorr::SigningKey;
use midnight_coin_structure::coin::UserAddress;
use midnight_ledger_v9::dust::{DustPublicKey, DustSecretKey};
use midnight_ledger_v9::structure::{SignatureVerifyingKey, SigningKey as LedgerSigningKey};

/// BIP32 roles, as `Roles` in the wallet SDK.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    NightExternal = 0,
    Dust = 2,
}

/// The per-role seed at `m/44'/2400'/0'/<role>/0`.
pub fn role_seed(master: &[u8; 32], role: Role) -> Result<[u8; 32]> {
    let path: DerivationPath = format!("m/44'/2400'/0'/{}/0", role as u32)
        .parse()
        .map_err(|e| anyhow!("BIP32 path: {e}"))?;
    let key = XPrv::derive_from_path(master, &path).map_err(|e| anyhow!("BIP32: {e}"))?;
    Ok(key.private_key().to_bytes().into())
}

/// The wallet's keys: the NIGHT address, the NIGHT signing key (to spend
/// NIGHT and to sign a DUST registration) and the DUST secret key (to pay
/// fees). `Debug` shows the address only.
pub struct Keys {
    pub address: UserAddress,
    pub night_signing: SigningKey,
    pub dust_secret: DustSecretKey,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keys")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Keys {
    pub fn derive(master: &[u8; 32]) -> Result<Self> {
        let night = role_seed(master, Role::NightExternal)?;
        // The TS keystore (`createKeystore({kind: 'schnorr', secret})`) takes
        // the role seed as the Schnorr secret key bytes, as here.
        let signing = SigningKey::from_bytes(&night)
            .map_err(|e| anyhow!("NIGHT signing key from the derived seed: {e}"))?;
        let address = UserAddress::from(signing.verifying_key());
        let dust_secret = DustSecretKey::derive_secret_key(&role_seed(master, Role::Dust)?);
        Ok(Self {
            address,
            night_signing: signing,
            dust_secret,
        })
    }

    /// The NIGHT key as the ledger names owners and registrants.
    pub fn night_verifying(&self) -> SignatureVerifyingKey {
        SignatureVerifyingKey::Schnorr(self.night_signing.verifying_key())
    }

    /// The NIGHT signing key as the ledger's `Intent::sign` takes it.
    pub fn ledger_signing(&self) -> LedgerSigningKey {
        LedgerSigningKey::Schnorr(self.night_signing.clone())
    }

    pub fn dust_public(&self) -> DustPublicKey {
        DustPublicKey::from(self.dust_secret.clone())
    }

    /// The bech32m NIGHT address, `mn_addr_<network>1…` (no suffix on mainnet).
    pub fn night_address(&self, network_id: &str) -> Result<String> {
        bech32_address("addr", network_id, &self.address.0.0)
    }
}

/// `mn_<credential>[_<network>]` and the payload, bech32m-encoded, as the
/// wallet SDK's address format (`@midnightntwrk/wallet-sdk-address-format`).
pub fn bech32_address(credential: &str, network_id: &str, data: &[u8]) -> Result<String> {
    let suffix = if network_id == "mainnet" {
        String::new()
    } else {
        format!("_{network_id}")
    };
    let hrp = Hrp::parse(&format!("mn_{credential}{suffix}")).context("address prefix")?;
    bech32::encode::<Bech32m>(hrp, data).context("bech32m encoding")
}

/// The 32-byte payload of a `mn_addr_<network>1…` address. Refuses another
/// network's address.
pub fn parse_address(address: &str, network_id: &str) -> Result<UserAddress> {
    let (hrp, data) = bech32::decode(address.trim()).context("not a bech32m Midnight address")?;
    let suffix = if network_id == "mainnet" {
        String::new()
    } else {
        format!("_{network_id}")
    };
    let want = format!("mn_addr{suffix}");
    if hrp.as_str() != want {
        anyhow::bail!("not a {network_id} NIGHT address (it starts with {hrp}, expected {want})");
    }
    let bytes: [u8; 32] = data
        .try_into()
        .map_err(|_| anyhow!("a NIGHT address holds 32 bytes"))?;
    Ok(UserAddress(midnight_base_crypto::hash::HashOutput(bytes)))
}

/// Parse a 32-byte hex seed (64 hex digits, optional `0x`).
pub fn parse_seed(hex: &str) -> Result<[u8; 32]> {
    let hex = hex.trim().trim_start_matches("0x");
    crate::notary::from_hex32(hex).context("the seed is not 32 bytes of hex")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BIP32 test vector 1 (seed 000102…0f), chain m/0'/1/2'/2/1000000000:
    /// checks the crate walks hardened and normal steps the standard way.
    #[test]
    fn bip32_vector() {
        let seed: Vec<u8> = (0u8..16).collect();
        let path: DerivationPath = "m/0'/1/2'/2/1000000000".parse().unwrap();
        let key = XPrv::derive_from_path(&seed, &path).unwrap();
        assert_eq!(
            crate::notary::to_hex(&key.private_key().to_bytes()),
            "471b76e389e528d6de6d816857e012c5455051cad6660850e58372a6c3e6e7c8"
        );
    }

    #[test]
    fn roles_differ_and_are_stable() {
        let master = [7u8; 32];
        let a = role_seed(&master, Role::NightExternal).unwrap();
        let b = role_seed(&master, Role::Dust).unwrap();
        assert_ne!(a, b);
        assert_eq!(a, role_seed(&master, Role::NightExternal).unwrap());
    }

    #[test]
    fn address_prefixes() {
        let k = Keys::derive(&[1u8; 32]).unwrap();
        assert!(
            k.night_address("undeployed")
                .unwrap()
                .starts_with("mn_addr_undeployed1")
        );
        assert!(k.night_address("mainnet").unwrap().starts_with("mn_addr1"));
        assert!(!format!("{k:?}").contains("dust_secret"));
    }

    #[test]
    fn addresses_round_trip_and_name_their_network() {
        let k = Keys::derive(&[1u8; 32]).unwrap();
        let a = k.night_address("undeployed").unwrap();
        assert_eq!(parse_address(&a, "undeployed").unwrap(), k.address);
        assert_eq!(UserAddress::from(k.night_verifying()), k.address);
        let err = parse_address(&a, "preview").unwrap_err().to_string();
        assert!(err.contains("mn_addr_preview"), "{err}");
        assert!(parse_address("mn_addr_undeployed1xyz", "undeployed").is_err());
    }

    #[test]
    fn seeds() {
        assert_eq!(parse_seed(&"ab".repeat(32)).unwrap(), [0xab; 32]);
        assert!(parse_seed("abcd").is_err());
        assert!(parse_seed(&"zz".repeat(32)).is_err());
    }
}
