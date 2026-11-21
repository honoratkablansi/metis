//! The team contract on a local devnet (`midnight/devnet/compose.yml`),
//! end to end through the app's Rust code: deploy, governance, members,
//! anchoring, rotation. Ignored by default:
//!
//! ```sh
//! METIS_TEAM_KEYS_DIR=midnight/team/managed/team/keys \
//!   cargo test --release --bin metis devnet_team_contract -- --ignored --nocapture
//! ```
//!
//! `devnet_team_anon` runs the anonymous mode the same way.
//!
//! Uses the devnet's pre-funded wallet with seed 00…03 (00…02 for
//! `devnet_team_anon`; override with `METIS_DEVNET_SEED`), node `ws://127.0.0.1:19944` (`NODE_URL`) and
//! indexer `http://127.0.0.1:18088/api/v4/graphql` (`INDEXER_URL`).

use anyhow::Result;

use crate::native::{self, Config, Endpoints};
use crate::team::contract::{
    self, DAY_SECS, Proposal, TeamState, anon_leaf, anon_nullifier, lead_id, member_id, next_commitment, payer_id,
};
use crate::team::program::{Action, TeamGenesis};

fn config() -> Config {
    config_with_seed("0000000000000000000000000000000000000000000000000000000000000003")
}

/// The config with the pre-funded wallet `default_seed` unless
/// `METIS_DEVNET_SEED` overrides it.
fn config_with_seed(default_seed: &str) -> Config {
    let seed = std::env::var("METIS_DEVNET_SEED").unwrap_or_else(|_| default_seed.into());
    Config {
        endpoints: Endpoints {
            network_id: "undeployed".into(),
            node_url: std::env::var("NODE_URL").unwrap_or_else(|_| "ws://127.0.0.1:19944".into()),
            indexer_url: std::env::var("INDEXER_URL").unwrap_or_else(|_| "http://127.0.0.1:18088/api/v4/graphql".into()),
            indexer_ws_url: None,
        },
        contract: None,
        state_dir: None,
        seed: crate::notary::from_hex32(&seed).expect("seed hex"),
    }
}

fn state(cfg: &Config, address: &str) -> Result<TeamState> {
    TeamState::decode(&native::wait_for_contract(&cfg.endpoints, address)?)
}

fn say(line: &str) {
    eprintln!("    {line}");
}

/// Wait until the indexer's state satisfies `ok` (it trails the block a little).
fn settle(cfg: &Config, address: &str, ok: impl Fn(&TeamState) -> bool) -> Result<TeamState> {
    for _ in 0..40 {
        let s = state(cfg, address)?;
        if ok(&s) {
            return Ok(s);
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    anyhow::bail!("the contract state didn't change as expected")
}

#[test]
#[ignore]
fn devnet_team_contract() -> Result<()> {
    let cfg = config();
    let (sa, sa_next, sa_next2) = ([0xa1u8; 32], [0xa2u8; 32], [0xa3u8; 32]);
    let (sb, sb_next) = ([0xb1u8; 32], [0xb2u8; 32]);
    let payer_secret = [0xc1u8; 32];
    let (a, b) = (lead_id(&sa), lead_id(&sb));
    let genesis = TeamGenesis {
        policy: [0x11; 32],
        first_lead: a,
        first_next: next_commitment(&sa_next),
        first_identity: [0xaa; 32],
        payer: payer_id(&payer_secret),
        inactive_secs: contract::MIN_INACTIVE_SECS,
        notice_secs: contract::MIN_NOTICE_SECS,
        anon_daily_limit: 0,
    };

    eprintln!("1. deploy");
    let deployed = native::team_deploy(&cfg, &genesis, say)?;
    let address = deployed.address.clone();
    let addr = crate::notary::from_hex32(&address)?;
    let s = state(&cfg, &address)?;
    assert_eq!(s.policy, [0x11; 32]);
    assert!(s.is_lead(&a) && s.lead_count() == 1);
    eprintln!("   deployed at {address} (block {})", deployed.landed.block_height);

    eprintln!("2. A proposes B as a co-lead and adopts");
    let add_b = Proposal::add_lead(b, next_commitment(&sb_next), [0xbb; 32], [1; 32]);
    let p = add_b;
    native::team_call(&cfg, addr, &move |now, _| Ok(Action::Propose { proposal: p, now, lead_secret: sa }), say)?;
    settle(&cfg, &address, |s| s.approvals.contains_key(&add_b.hash()))?;
    native::team_call(&cfg, addr, &move |_, _| Ok(Action::Adopt { proposal: add_b }), say)?;
    let s = settle(&cfg, &address, |s| s.is_lead(&b))?;
    assert_eq!(s.lead_count(), 2);
    assert_eq!(s.lead_identity.get(&b), Some(&[0xbb; 32]));

    eprintln!("3. a policy change needs both leads");
    let change = Proposal::set_policy([0x22; 32], payer_id(&payer_secret), contract::MIN_INACTIVE_SECS * 2, contract::MIN_NOTICE_SECS, [2; 32]);
    native::team_call(&cfg, addr, &move |now, _| Ok(Action::Propose { proposal: change, now, lead_secret: sa }), say)?;
    settle(&cfg, &address, |s| s.approvals.contains_key(&change.hash()))?;
    // Adopting with one approval is refused before anything is sent.
    let early = native::team_call(&cfg, addr, &move |_, _| Ok(Action::Adopt { proposal: change }), say);
    assert!(early.is_err(), "adopt with a missing approval must fail");
    eprintln!("   refused early: {:#}", early.unwrap_err());
    native::team_call(&cfg, addr, &move |now, _| Ok(Action::Approve { proposal: change, now, lead_secret: sb }), say)?;
    settle(&cfg, &address, |s| s.approvals.get(&change.hash()).is_some_and(|a| a.len() == 2))?;
    native::team_call(&cfg, addr, &move |_, _| Ok(Action::Adopt { proposal: change }), say)?;
    let s = settle(&cfg, &address, |s| s.policy == [0x22; 32])?;
    assert_eq!(s.inactive_secs, contract::MIN_INACTIVE_SECS * 2);

    eprintln!("4. the payer anchors a batch");
    let root = crate::team::anchor::root(&[[1; 32], [2; 32], [3; 32]])?;
    native::team_call(&cfg, addr, &move |_, _| Ok(Action::AnchorBatch { root, payer_secret }), say)?;
    settle(&cfg, &address, |s| s.anchors.contains(&root))?;
    let wrong = native::team_call(&cfg, addr, &move |_, _| Ok(Action::AnchorBatch { root: [9; 32], payer_secret: sa }), say);
    assert!(wrong.is_err(), "only the payer anchors");

    eprintln!("5. B adds and removes a member");
    let m = member_id(&[0xd1; 32]);
    native::team_call(&cfg, addr, &move |_, _| Ok(Action::AddMember { id: m, next: next_commitment(&[0xd2; 32]), identity: [0xdd; 32], lead_secret: sb }), say)?;
    settle(&cfg, &address, |s| s.members.contains_key(&m))?;
    native::team_call(&cfg, addr, &move |_, _| Ok(Action::RemoveMember { id: m, lead_secret: sb }), say)?;
    let s = settle(&cfg, &address, |s| !s.members.contains_key(&m))?;
    assert!(s.epoch >= 1);

    eprintln!("6. A rotates with the next secret; a thief with the current one can't");
    let thief = native::team_call(
        &cfg,
        addr,
        &move |_, _| Ok(Action::RotateLead { old_id: a, new_id: lead_id(&sa), new_next: next_commitment(&[0xee; 32]), next_secret: sa }),
        say,
    );
    assert!(thief.is_err(), "the current secret can't rotate");
    let new_a = lead_id(&sa_next);
    native::team_call(
        &cfg,
        addr,
        &move |_, _| Ok(Action::RotateLead { old_id: a, new_id: new_a, new_next: next_commitment(&sa_next2), next_secret: sa_next }),
        say,
    )?;
    let s = settle(&cfg, &address, |s| s.is_lead(&new_a))?;
    assert!(!s.is_lead(&a));
    assert_eq!(s.lead_identity.get(&new_a), Some(&[0xaa; 32]), "identity carried over");
    // The old secret has lost its rights.
    let stale = native::team_call(&cfg, addr, &move |now, _| Ok(Action::CheckIn { now, lead_secret: sa }), say);
    assert!(stale.is_err());
    native::team_call(&cfg, addr, &move |now, _| Ok(Action::CheckIn { now, lead_secret: sa_next }), say)?;
    eprintln!("   done: {address}");
    Ok(())
}

/// Anonymous mode on the chain: a lead adds two members' leaves, member 1
/// anchors an event id without saying who it is, a second post with the same
/// (day, k) is refused, and a removed member can't post any more.
#[test]
#[ignore]
fn devnet_team_anon() -> Result<()> {
    let cfg = config_with_seed("0000000000000000000000000000000000000000000000000000000000000002");
    let sa = [0x51u8; 32];
    let payer_secret = [0x52u8; 32];
    let (n1, n2) = ([0x5au8; 32], [0x5bu8; 32]);
    let a = lead_id(&sa);
    let genesis = TeamGenesis {
        policy: [0x50; 32],
        first_lead: a,
        first_next: next_commitment(&[0x53; 32]),
        first_identity: [0x54; 32],
        payer: payer_id(&payer_secret),
        inactive_secs: contract::MIN_INACTIVE_SECS,
        notice_secs: contract::MIN_NOTICE_SECS,
        anon_daily_limit: 2,
    };

    eprintln!("1. deploy with an anonymous daily limit of 2");
    let deployed = native::team_deploy(&cfg, &genesis, say)?;
    let address = deployed.address.clone();
    let addr = crate::notary::from_hex32(&address)?;
    let s = state(&cfg, &address)?;
    assert_eq!(s.anon_limit, 2);
    assert_eq!(s.anon_size, 0);
    eprintln!("   deployed at {address} (block {})", deployed.landed.block_height);

    eprintln!("2. the lead adds two anonymous members");
    for leaf in [anon_leaf(&n1), anon_leaf(&n2)] {
        native::team_call(&cfg, addr, &move |_, _| Ok(Action::AddAnonMember { leaf, lead_secret: sa }), say)?;
        settle(&cfg, &address, |s| s.anon_slot(&leaf).is_some())?;
    }
    let s = state(&cfg, &address)?;
    assert_eq!((s.anon_size, s.anon_member_count()), (2, 2));
    assert_eq!(s.anon_slot(&anon_leaf(&n2)), Some(1));

    eprintln!("3. member 1 anchors an event id anonymously");
    let event_id = [0x5e; 32];
    let posted = std::sync::Mutex::new(None);
    native::team_call(
        &cfg,
        addr,
        &|now, st| {
            let day = u32::try_from(now / DAY_SECS)?;
            *posted.lock().map_err(|_| anyhow::anyhow!("poisoned"))? = Some(day);
            Ok(Action::AnchorAnon { event_id, day, k: 0, anon_secret: n1, path: st.anon_path(&anon_leaf(&n1))? })
        },
        say,
    )?;
    let day = posted.lock().map_err(|_| anyhow::anyhow!("poisoned"))?.ok_or_else(|| anyhow::anyhow!("no post"))?;
    let s = settle(&cfg, &address, |s| s.anon_anchors.contains(&event_id))?;
    assert!(s.anon_nullifiers.contains(&anon_nullifier(&n1, day, 0)));

    eprintln!("4. the same (day, k) again is refused");
    let again = native::team_call(
        &cfg,
        addr,
        &move |_, st| Ok(Action::AnchorAnon { event_id: [0x5f; 32], day, k: 0, anon_secret: n1, path: st.anon_path(&anon_leaf(&n1))? }),
        say,
    );
    assert!(again.is_err(), "a reused (day, k) must be refused");
    eprintln!("   refused: {:#}", again.unwrap_err());

    eprintln!("5. member 2 is removed and can't post, even with its old path");
    let old_path = state(&cfg, &address)?.anon_path(&anon_leaf(&n2))?;
    native::team_call(&cfg, addr, &move |_, _| Ok(Action::RemoveAnonMember { index: 1, lead_secret: sa }), say)?;
    let s = settle(&cfg, &address, |s| s.anon_slot(&anon_leaf(&n2)).is_none())?;
    assert_eq!(s.anon_member_count(), 1);
    assert!(s.anon_path(&anon_leaf(&n2)).is_err());
    let removed = native::team_call(
        &cfg,
        addr,
        &move |now, _| {
            let day = u32::try_from(now / DAY_SECS)?;
            Ok(Action::AnchorAnon { event_id: [0x60; 32], day, k: 1, anon_secret: n2, path: old_path.clone() })
        },
        say,
    );
    assert!(removed.is_err(), "a removed member must be refused");
    eprintln!("   refused: {:#}", removed.unwrap_err());
    // Member 1 still can (a new path, k = 1).
    native::team_call(
        &cfg,
        addr,
        &move |now, st| {
            let day = u32::try_from(now / DAY_SECS)?;
            Ok(Action::AnchorAnon { event_id: [0x61; 32], day, k: 1, anon_secret: n1, path: st.anon_path(&anon_leaf(&n1))? })
        },
        say,
    )?;
    settle(&cfg, &address, |s| s.anon_anchors.contains(&[0x61; 32]))?;
    eprintln!("   done: {address}");
    Ok(())
}
