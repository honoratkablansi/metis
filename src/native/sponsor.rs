//! Someone else pays (`docs/TEAMS.md` §3.5, "team wallet pays"): a member
//! with no DUST builds and proves a contract call, and the team's fee payer
//! adds the fee and submits it.
//!
//! How, with `midnight-ledger-v9`: the member proves and **seals** its call
//! alone, in intent segment 1, with no DUST spend ([`prove_unpaid`]). The
//! payer proves and seals an intent of its own, in another segment, that
//! holds nothing but DUST spends, then `Transaction::merge`s the two
//! ([`sponsor`]). That holds because every check that ties parts of a
//! transaction together works across intents:
//!
//! - each intent's binding commitment is checked against that intent and its
//!   segment id only (`Intent::well_formed`, `challenge_pre_for`), so a sealed
//!   intent stays valid inside a merged transaction;
//! - `merge` sums the two transactions' binding randomness, and the Pedersen
//!   check sums every intent's binding commitment, so the sum still matches;
//! - fees are charged on the whole transaction, against the DUST balance of
//!   segment 0, which every DUST spend credits whatever its intent
//!   (`StandardTransaction::balance`).
//!
//! The payer never signs or proves anything of the member's, and the member
//! never sees the payer's DUST. The payer checks what it pays for
//! ([`check_unpaid`]): calls to one contract's allowed entry points, nothing
//! else.

use std::time::Instant;

use anyhow::{Context as _, Result, anyhow, bail};
use midnight_base_crypto::hash::HashOutput;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger_v9::dust::DustActions;
use midnight_ledger_v9::structure::{
    ContractAction, Intent, LedgerParameters, StandardTransaction, Transaction,
};
use midnight_serialize::tagged_deserialize;
use rand::SeedableRng as _;
use rand::rngs::StdRng;

use super::{Endpoints, Failure, Hooks, Landed, Progress, Snapshot, Step, Timings, prover, tx};
use crate::notary::to_hex;

/// What the payer agrees to pay for: calls to `contract`'s `entry_points`.
#[derive(Clone, Copy, Debug)]
pub struct Allowed<'a> {
    pub contract: [u8; 32],
    pub entry_points: &'a [&'a str],
}

/// Prove `stx` (a contract call with no fee payment, such as
/// [`crate::team::program::call_tx`] builds) and seal it, without paying its
/// fee: the serialized sealed transaction, to hand to a payer for
/// [`sponsor`]. Sealed, not just proven: the payer only adds an intent of its
/// own and merges, so the member's intent must be final, binding included.
pub fn prove_unpaid(stx: &tx::Stx, params: &LedgerParameters, rng: &mut StdRng) -> Result<Vec<u8>> {
    let keys = prover::Keys::new()?;
    let sealed = tx::prove(&Transaction::Standard(stx.clone()), &keys, params, rng)?;
    tx::serialize_tx(&sealed)
}

/// The tip's ledger parameters and time.
fn tip(indexer: &super::chain::Indexer) -> Result<(LedgerParameters, Timestamp)> {
    let tip = indexer.tip()?;
    let params: LedgerParameters = tagged_deserialize(&tip.ledger_parameters[..]).map_err(|e| {
        anyhow!(Failure::Network(format!(
            "can't decode the ledger parameters: {e}"
        )))
    })?;
    Ok((params, Timestamp::from_secs(tip.timestamp_ms / 1000)))
}

/// A member's call to a team contract, built against the contract's current
/// state and the tip's time and ledger parameters, proven and sealed by
/// [`prove_unpaid`]: needs no wallet (`build` as in
/// [`super::team_call_synced`]).
pub fn team_call_unpaid(
    endpoints: &Endpoints,
    address: [u8; 32],
    build: &dyn Fn(u64, &crate::team::contract::TeamState) -> Result<crate::team::program::Action>,
) -> Result<Vec<u8>> {
    let indexer = endpoints.indexer()?;
    let (params, now) = tip(&indexer)?;
    let hex = to_hex(&address);
    let bytes = indexer.contract_state(&hex)?.ok_or_else(|| {
        anyhow!(Failure::NoContract {
            address: hex.clone()
        })
    })?;
    let state = tx::decode_contract_state(&bytes)?;
    let team = crate::team::contract::TeamState::from_data(state.data.get_ref())?;
    let action = build(now.to_secs(), &team)?;
    let call = crate::team::program::team_call(&team, &action, now.to_secs())?;
    let mut rng = StdRng::from_entropy();
    let ttl = now + params.global_ttl;
    let stx = crate::team::program::call_tx(
        &mut rng,
        &endpoints.network_id,
        &params,
        ContractAddress(HashOutput(address)),
        &state,
        call,
        ttl,
    )?;
    prove_unpaid(&stx, &params, &mut rng)
}

/// Decode a member's sealed transaction and check it's only what the payer
/// pays for: a standard transaction on `network_id`, no shielded coins, and
/// intents that hold nothing but calls to `allowed.contract`'s
/// `allowed.entry_points` (at least one call; no NIGHT, no DUST actions, no
/// deploy or maintenance update).
pub fn check_unpaid(bytes: &[u8], network_id: &str, allowed: &Allowed<'_>) -> Result<tx::Sealed> {
    let sealed: tx::Sealed =
        tagged_deserialize(bytes).map_err(|e| anyhow!("not a sealed transaction: {e}"))?;
    let Transaction::Standard(stx) = &sealed else {
        bail!("not a standard transaction");
    };
    if stx.network_id != network_id {
        bail!(
            "a transaction for network {:?}, not {network_id:?}",
            stx.network_id
        );
    }
    if stx.guaranteed_coins.is_some() || !stx.fallible_coins.is_empty() {
        bail!("the transaction moves shielded coins");
    }
    let mut calls = 0;
    let mut intents: Vec<_> = stx.intents.iter().map(|x| (*x.0, x.1.clone())).collect();
    intents.sort_by_key(|(segment, _)| *segment);
    for (segment, intent) in intents {
        if intent.guaranteed_unshielded_offer.is_some()
            || intent.fallible_unshielded_offer.is_some()
        {
            bail!("intent {segment} moves NIGHT");
        }
        if intent.dust_actions.is_some() {
            bail!("intent {segment} has DUST actions");
        }
        for action in intent.actions.iter_deref() {
            let ContractAction::Call(call) = action else {
                bail!("intent {segment} deploys or maintains a contract");
            };
            if call.address.0.0 != allowed.contract {
                bail!(
                    "intent {segment} calls contract {}, not {}",
                    to_hex(&call.address.0.0),
                    to_hex(&allowed.contract)
                );
            }
            let entry = &call.entry_point.0[..];
            if !allowed.entry_points.iter().any(|e| e.as_bytes() == entry) {
                bail!(
                    "intent {segment} calls `{}`, which isn't paid for",
                    String::from_utf8_lossy(entry)
                );
            }
            calls += 1;
        }
    }
    if calls == 0 {
        bail!("the transaction calls nothing");
    }
    Ok(sealed)
}

/// The segment for the payer's intent: one past the member's last.
fn payer_segment(member: &tx::Sealed) -> Result<u16> {
    let Transaction::Standard(stx) = member else {
        bail!("not a standard transaction");
    };
    let last = stx.intents.iter().map(|x| *x.0).max().unwrap_or(0);
    last.checked_add(1)
        .context("no intent segment left for the fee payment")
}

/// The payer's intent alone, in `segment`: `amount` SPECK of DUST spends, at
/// `now`. Unproven and unsealed.
struct Payment {
    tx: tx::Unproven,
    spent: Vec<tx::Spent>,
    spends: usize,
}

fn payment(
    s: &Snapshot,
    network_id: &str,
    segment: u16,
    amount: u128,
    rng: &mut StdRng,
) -> Result<Payment> {
    let (spends, spent) = s.dust.spends(amount, s.now).map_err(|e| {
        match (&s.dust_unavailable, super::failure(&e)) {
            (Some(why), Some(Failure::NoDust { .. })) => anyhow!(Failure::DustHistory(format!(
                "paying needs DUST, and the wallet's DUST can't be rebuilt: {why}"
            ))),
            _ => e,
        }
    })?;
    let n = spends.len();
    let intent = Intent::new(
        rng,
        None,
        None,
        vec![],
        vec![],
        vec![],
        Some(DustActions {
            spends: spends.into(),
            registrations: vec![].into(),
            ctime: s.now,
        }),
        s.now + s.params.global_ttl,
    );
    let stx = StandardTransaction::new(network_id, Default::default(), None, Default::default())
        .set_intent(segment, intent);
    Ok(Payment {
        tx: Transaction::Standard(stx),
        spent,
        spends: n,
    })
}

/// A payment that covers its own fee plus `owed` (all with the ledger's
/// margin), sized on the unproven payment (the ledger estimates its proofs).
fn sized_payment(
    s: &Snapshot,
    network_id: &str,
    segment: u16,
    owed: u128,
    rng: &mut StdRng,
) -> Result<(Payment, u128)> {
    let mut amount = owed;
    for _ in 0..10 {
        let p = payment(s, network_id, segment, amount, rng)?;
        let (own_fee, _) = tx::missing_dust(&p.tx, &s.params)?;
        if amount >= owed + own_fee {
            return Ok((p, amount));
        }
        amount = owed + own_fee;
    }
    bail!("couldn't size the fee payment")
}

/// Pay for a member's call and submit it: check it's only calls `allowed`
/// pays for ([`check_unpaid`]), add an intent of DUST spends from the wallet
/// (`s`) in a segment of its own, sized for the merged transaction's fee,
/// prove and seal it, merge, check the merged fee is covered (paying more
/// and proving again if it isn't, like [`super::send`]), submit, book the
/// DUST spent (`hooks.on_submit`), and wait for the block. A transaction
/// that lands without succeeding is returned too ([`Landed::status`]).
pub fn sponsor(
    s: &Snapshot,
    endpoints: &Endpoints,
    member_tx: &[u8],
    allowed: &Allowed<'_>,
    hooks: &mut Hooks<'_>,
) -> Result<Landed> {
    let t = Instant::now();
    let member = check_unpaid(member_tx, &endpoints.network_id, allowed)?;
    let segment = payer_segment(&member)?;
    // The member's part is proven: its fee (with margin) is exact.
    let (member_fee, _) = tx::missing_dust(&member, &s.params)?;
    let mut rng = StdRng::from_entropy();
    // What the payment must leave over its own fee for the call's. The
    // merged fee came out 0.08% of the call's fee above the call's fee plus
    // the unproven payment's estimate (devnet, 2026-11-21), which cost a
    // second proof: leave 0.5% of the call's fee more up front.
    let mut owed = member_fee + member_fee * 5 / 1000;
    let (mut pay, mut amount) = sized_payment(s, &endpoints.network_id, segment, owed, &mut rng)?;
    let mut timings = Timings {
        build_ms: t.elapsed().as_millis(),
        ..Timings::default()
    };
    (hooks.report)(Progress {
        step: Some(Step::Proving),
        line: &format!(
            "paying for a call to {}: its fee is {member_fee} SPECK; paying {amount} SPECK in {} \
             DUST spend(s) in segment {segment}; proving the payment",
            to_hex(&allowed.contract),
            pay.spends
        ),
    });

    let t = Instant::now();
    let keys = prover::Keys::new()?;
    keys.prefetch()?;
    let mut fee;
    let mut merged;
    let mut attempt = 0;
    loop {
        let sealed = tx::prove(&pay.tx, &keys, &s.params, &mut rng)?;
        merged = member
            .merge(&sealed)
            .map_err(|e| anyhow!("merging the fee payment into the call: {e:?}"))?;
        let missing;
        (fee, missing) = tx::check_sealed(&merged, &s.params)?;
        if missing == 0 {
            break;
        }
        if attempt == 3 {
            bail!("the merged transaction still owes {missing} SPECK of fees after 3 retries");
        }
        attempt += 1;
        (hooks.report)(Progress {
            step: None,
            line: &format!(
                "the merged fee is {missing} SPECK short; paying more and proving again"
            ),
        });
        // What's missing, with its own margin.
        owed += missing * 2;
        (pay, amount) = sized_payment(s, &endpoints.network_id, segment, owed, &mut rng)?;
    }
    timings.prove_ms = t.elapsed().as_millis();
    (hooks.report)(Progress {
        step: None,
        line: &format!(
            "payment proven and merged in {} ms: fee {fee} SPECK (the call's alone {member_fee}), \
             paid {amount}",
            timings.prove_ms
        ),
    });
    super::submit_and_wait(&merged, &pay.spent, fee, s, endpoints, timings, hooks)
}

/// [`sponsor`] from a dev config's wallet.
pub fn sponsor_with(
    config: &super::Config,
    member_tx: &[u8],
    allowed: &Allowed<'_>,
    say: impl FnMut(&str),
) -> Result<Landed> {
    super::config_send(config, say, |s, hooks| {
        sponsor(s, &config.endpoints, member_tx, allowed, hooks)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes that aren't a sealed transaction are refused before any check.
    #[test]
    fn refuses_garbage() {
        let allowed = Allowed {
            contract: [1; 32],
            entry_points: &["anchor_batch"],
        };
        let err = check_unpaid(b"not a transaction", "undeployed", &allowed).unwrap_err();
        assert!(
            format!("{err:#}").contains("not a sealed transaction"),
            "{err:#}"
        );
    }
}

/// The team wallet pays on a local devnet (`midnight/devnet/compose.yml`).
/// Ignored by default:
///
/// ```sh
/// METIS_TEAM_KEYS_DIR=midnight/team/managed/team/keys \
///   cargo test --release --bin metis devnet_sponsored_call -- --ignored --nocapture
/// ```
///
/// The payer is the devnet's pre-funded wallet with seed 00…04 (override
/// with `METIS_PAYER_SEED`); the member is a wallet with no funds at all.
/// Node `ws://127.0.0.1:19944` (`NODE_URL`), indexer
/// `http://127.0.0.1:18088/api/v4/graphql` (`INDEXER_URL`).
#[cfg(test)]
mod devnet {
    use super::*;
    use crate::native::{self, Config};
    use crate::team::contract::{self, TeamState, lead_id, next_commitment, payer_id};
    use crate::team::program::{Action, TeamGenesis};

    fn endpoints() -> Endpoints {
        Endpoints {
            network_id: "undeployed".into(),
            node_url: std::env::var("NODE_URL").unwrap_or_else(|_| "ws://127.0.0.1:19944".into()),
            indexer_url: std::env::var("INDEXER_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:18088/api/v4/graphql".into()),
            indexer_ws_url: None,
        }
    }

    fn config(seed: [u8; 32]) -> Config {
        Config {
            endpoints: endpoints(),
            contract: None,
            state_dir: None,
            seed,
        }
    }

    fn say(line: &str) {
        eprintln!("    {line}");
    }

    #[test]
    #[ignore]
    fn devnet_sponsored_call() -> Result<()> {
        let payer_seed = std::env::var("METIS_PAYER_SEED").unwrap_or_else(|_| {
            "0000000000000000000000000000000000000000000000000000000000000004".into()
        });
        let payer = config(crate::notary::from_hex32(&payer_seed)?);
        // A member wallet that has never held anything.
        let member = config([0x5e; 32]);
        let member_payer_secret = [0xc4u8; 32];
        let lead_secret = [0xa4u8; 32];

        eprintln!("0. the member has no NIGHT and no DUST");
        let view = native::wallet(&member)?;
        eprintln!(
            "   member {}: {} STAR, {} SPECK",
            view.address, view.night_balance, view.dust_balance
        );
        assert_eq!(
            (view.night_balance, view.dust_balance, view.night_utxos),
            (0, 0, 0)
        );

        eprintln!("1. the payer deploys a team contract whose payer id is the member's secret");
        let genesis = TeamGenesis {
            policy: [0x44; 32],
            first_lead: lead_id(&lead_secret),
            first_next: next_commitment(&[0xa5; 32]),
            first_identity: [0xaa; 32],
            payer: payer_id(&member_payer_secret),
            inactive_secs: contract::MIN_INACTIVE_SECS,
            notice_secs: contract::MIN_NOTICE_SECS,
            anon_daily_limit: 0,
        };
        let deployed = native::team_deploy(&payer, &genesis, say)?;
        let address = deployed.address.clone();
        let addr = crate::notary::from_hex32(&address)?;
        for landed in &deployed.stages {
            eprintln!(
                "   deployed at {address}: tx {}, block {}",
                landed.tx_hash, landed.block_height
            );
        }

        eprintln!("2. the member builds and proves anchor_batch(root), unpaid");
        let root = crate::team::anchor::root(&[[4; 32], [5; 32], [6; 32]])?;
        let t = Instant::now();
        let unpaid = team_call_unpaid(&member.endpoints, addr, &move |_, _| {
            Ok(Action::AnchorBatch {
                root,
                payer_secret: member_payer_secret,
            })
        })?;
        eprintln!(
            "   {} bytes, proven in {} ms",
            unpaid.len(),
            t.elapsed().as_millis()
        );
        // Alone, it doesn't pay its fee: the node would refuse it.
        let alone = check_unpaid(
            &unpaid,
            "undeployed",
            &Allowed {
                contract: addr,
                entry_points: &["anchor_batch"],
            },
        )?;
        let (alone_fee, alone_missing) =
            tx::check_sealed(&alone, &tip(&member.endpoints.indexer()?)?.0)?;
        eprintln!("   its fee alone: {alone_fee} SPECK, unpaid: {alone_missing}");
        assert_eq!(alone_fee, alone_missing, "the member pays nothing");

        eprintln!("3. the payer refuses to pay for anything else");
        let mut other = addr;
        other[0] ^= 1;
        let wrong_contract = sponsor_with(
            &payer,
            &unpaid,
            &Allowed {
                contract: other,
                entry_points: &["anchor_batch"],
            },
            say,
        );
        let e = format!(
            "{:#}",
            wrong_contract.expect_err("another contract must be refused")
        );
        eprintln!("   refused: {e}");
        assert!(e.contains("calls contract"), "{e}");
        let wrong_entry = check_unpaid(
            &unpaid,
            "undeployed",
            &Allowed {
                contract: addr,
                entry_points: &["add_member"],
            },
        );
        let e = format!(
            "{:#}",
            wrong_entry.expect_err("another entry point must be refused")
        );
        eprintln!("   refused: {e}");
        assert!(e.contains("isn't paid for"), "{e}");

        eprintln!("4. the payer pays and submits");
        let landed = sponsor_with(
            &payer,
            &unpaid,
            &Allowed {
                contract: addr,
                entry_points: &["anchor_batch"],
            },
            say,
        )?;
        eprintln!(
            "   tx {} in block {}: {} (fee {} SPECK, indexer says {:?})",
            landed.tx_hash, landed.block_height, landed.status, landed.fee, landed.fee_reported
        );
        assert_eq!(landed.status, "SUCCESS");
        let mut anchored = false;
        for _ in 0..40 {
            let s = TeamState::decode(&native::wait_for_contract(&payer.endpoints, &address)?)?;
            if s.anchors.contains(&root) {
                anchored = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        assert!(anchored, "the root is in the contract's state");

        eprintln!("5. the member still has nothing");
        let view = native::wallet(&member)?;
        assert_eq!((view.night_balance, view.dust_balance), (0, 0));
        eprintln!("   done: {address}");
        Ok(())
    }
}
