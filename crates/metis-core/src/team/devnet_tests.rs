//! The team contract on a local devnet (`midnight/devnet/compose.yml`),
//! end to end through the app's Rust code: deploy, governance, members,
//! anchoring, rotation. Ignored by default:
//!
//! ```sh
//! METIS_TEAM_KEYS_DIR=midnight/team/managed/team/keys \
//!   cargo test --release --bin metis devnet_team_contract -- --ignored --nocapture
//! ```
//!
//! Uses the devnet's pre-funded wallet with seed 00…02 (override with
//! `METIS_DEVNET_SEED`), node `ws://127.0.0.1:19944` (`NODE_URL`) and
//! indexer `http://127.0.0.1:18088/api/v4/graphql` (`INDEXER_URL`).

use anyhow::Result;

use crate::native::{self, Config, Endpoints};
use crate::team::contract::{
    self, DAY_SECS, Proposal, TeamState, anon_leaf, anon_nullifier, lead_id, member_id,
    next_commitment, payer_id,
};
use crate::team::program::{Action, TeamGenesis};

fn config() -> Config {
    let seed = std::env::var("METIS_DEVNET_SEED").unwrap_or_else(|_| {
        "0000000000000000000000000000000000000000000000000000000000000002".into()
    });
    Config {
        endpoints: Endpoints {
            network_id: "undeployed".into(),
            node_url: std::env::var("NODE_URL").unwrap_or_else(|_| "ws://127.0.0.1:19944".into()),
            indexer_url: std::env::var("INDEXER_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:18088/api/v4/graphql".into()),
            indexer_ws_url: None,
        },
        contract: None,
        state_dir: None,
        seed: crate::notary::from_hex32(&seed).expect("seed hex"),
    }
}

fn config_with_seed(default_seed: &str) -> Config {
    let seed = std::env::var("METIS_DEVNET_SEED").unwrap_or_else(|_| default_seed.into());
    Config {
        endpoints: Endpoints {
            network_id: "undeployed".into(),
            node_url: std::env::var("NODE_URL").unwrap_or_else(|_| "ws://127.0.0.1:19944".into()),
            indexer_url: std::env::var("INDEXER_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:18088/api/v4/graphql".into()),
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

/// The staged deploy (`program::first_stage`), checked on the chain: every
/// stage landed, the contract ends final (all 15 compiled operations, an
/// empty maintenance committee with threshold 1), and a maintenance update
/// after the end, signed with the deploy's maintenance key, is refused.
fn deploy_final(cfg: &Config, genesis: &TeamGenesis) -> Result<(String, [u8; 32])> {
    use crate::team::program::{self, Circuit, TeamContractStatus};
    let deployed = native::team_deploy(cfg, genesis, say)?;
    let address = deployed.address.clone();
    for (i, l) in deployed.stages.iter().enumerate() {
        eprintln!(
            "   stage {i}: tx {} in block {}, {}, fee {} SPECK (indexer: {})",
            l.tx_hash,
            l.block_height,
            l.status,
            l.fee,
            l.fee_reported.as_deref().unwrap_or("?")
        );
    }
    assert!(deployed.stages.iter().all(|l| l.status == "SUCCESS"));
    let cs = crate::native::tx::decode_contract_state(&native::wait_for_contract(
        &cfg.endpoints,
        &address,
    )?)?;
    let auth = &cs.maintenance_authority;
    assert!(
        auth.committee.is_empty(),
        "the maintenance committee is empty"
    );
    assert_eq!(auth.threshold, 1, "and an update needs a signature from it");
    assert_eq!(
        auth.counter as usize,
        deployed.stages.len() - 1,
        "one counter step per maintenance update"
    );
    assert_eq!(
        program::team_contract_status(&cs)?,
        TeamContractStatus::Final
    );
    assert_eq!(cs.operations.iter().count(), Circuit::ALL.len());
    for c in Circuit::ALL {
        program::team_operation(&cs, c)?;
    }
    eprintln!(
        "   final: committee {:?}, threshold {}, counter {}, {} operations",
        auth.committee,
        auth.threshold,
        auth.counter,
        cs.operations.iter().count()
    );
    let after = native::team_maintenance_after_end(cfg, genesis, &address, say);
    let refused = format!(
        "{:#}",
        after.expect_err("a maintenance update after the end must be refused")
    );
    eprintln!("   a maintenance update after the end is refused: {refused}");
    // midnight-node's code for `MalformedTransaction::KeyNotInCommittee`
    // (`ledger/src/ledger_9/types.rs`): the old key is in no committee.
    assert!(
        refused.contains("Custom error: 134"),
        "refused by the node as KeyNotInCommittee"
    );
    let again = crate::native::tx::decode_contract_state(&native::wait_for_contract(
        &cfg.endpoints,
        &address,
    )?)?;
    assert!(
        again.maintenance_authority == cs.maintenance_authority,
        "and changed nothing"
    );
    let addr = crate::notary::from_hex32(&address)?;
    Ok((address, addr))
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
    let (address, addr) = deploy_final(&cfg, &genesis)?;
    let s = state(&cfg, &address)?;
    assert_eq!(s.policy, [0x11; 32]);
    assert!(s.is_lead(&a) && s.lead_count() == 1);
    eprintln!("   deployed at {address}");

    eprintln!("2. A proposes B as a co-lead and adopts");
    let add_b = Proposal::add_lead(b, next_commitment(&sb_next), [0xbb; 32], [1; 32]);
    let p = add_b;
    native::team_call(
        &cfg,
        addr,
        &move |now, _| {
            Ok(Action::Propose {
                proposal: p,
                now,
                lead_secret: sa,
            })
        },
        say,
    )?;
    settle(&cfg, &address, |s| s.approvals.contains_key(&add_b.hash()))?;
    native::team_call(
        &cfg,
        addr,
        &move |_, _| Ok(Action::Adopt { proposal: add_b }),
        say,
    )?;
    let s = settle(&cfg, &address, |s| s.is_lead(&b))?;
    assert_eq!(s.lead_count(), 2);
    assert_eq!(s.lead_identity.get(&b), Some(&[0xbb; 32]));

    eprintln!("3. a policy change needs both leads");
    let change = Proposal::set_policy(
        [0x22; 32],
        payer_id(&payer_secret),
        contract::MIN_INACTIVE_SECS * 2,
        contract::MIN_NOTICE_SECS,
        [2; 32],
    );
    native::team_call(
        &cfg,
        addr,
        &move |now, _| {
            Ok(Action::Propose {
                proposal: change,
                now,
                lead_secret: sa,
            })
        },
        say,
    )?;
    settle(&cfg, &address, |s| s.approvals.contains_key(&change.hash()))?;
    // Adopting with one approval is refused before anything is sent.
    let early = native::team_call(
        &cfg,
        addr,
        &move |_, _| Ok(Action::Adopt { proposal: change }),
        say,
    );
    assert!(early.is_err(), "adopt with a missing approval must fail");
    eprintln!("   refused early: {:#}", early.unwrap_err());
    native::team_call(
        &cfg,
        addr,
        &move |now, _| {
            Ok(Action::Approve {
                proposal: change,
                now,
                lead_secret: sb,
            })
        },
        say,
    )?;
    settle(&cfg, &address, |s| {
        s.approvals
            .get(&change.hash())
            .is_some_and(|a| a.len() == 2)
    })?;
    native::team_call(
        &cfg,
        addr,
        &move |_, _| Ok(Action::Adopt { proposal: change }),
        say,
    )?;
    let s = settle(&cfg, &address, |s| s.policy == [0x22; 32])?;
    assert_eq!(s.inactive_secs, contract::MIN_INACTIVE_SECS * 2);

    eprintln!("4. the payer anchors a batch");
    let root = crate::team::anchor::root(&[[1; 32], [2; 32], [3; 32]])?;
    native::team_call(
        &cfg,
        addr,
        &move |_, _| Ok(Action::AnchorBatch { root, payer_secret }),
        say,
    )?;
    settle(&cfg, &address, |s| s.anchors.contains(&root))?;
    let wrong = native::team_call(
        &cfg,
        addr,
        &move |_, _| {
            Ok(Action::AnchorBatch {
                root: [9; 32],
                payer_secret: sa,
            })
        },
        say,
    );
    assert!(wrong.is_err(), "only the payer anchors");

    eprintln!("5. B adds and removes a member");
    let m = member_id(&[0xd1; 32]);
    native::team_call(
        &cfg,
        addr,
        &move |_, _| {
            Ok(Action::AddMember {
                id: m,
                next: next_commitment(&[0xd2; 32]),
                identity: [0xdd; 32],
                lead_secret: sb,
            })
        },
        say,
    )?;
    settle(&cfg, &address, |s| s.members.contains_key(&m))?;
    native::team_call(
        &cfg,
        addr,
        &move |_, _| {
            Ok(Action::RemoveMember {
                id: m,
                lead_secret: sb,
            })
        },
        say,
    )?;
    let s = settle(&cfg, &address, |s| !s.members.contains_key(&m))?;
    assert!(s.epoch >= 1);

    eprintln!("6. A rotates with the next secret; a thief with the current one can't");
    let thief = native::team_call(
        &cfg,
        addr,
        &move |_, _| {
            Ok(Action::RotateLead {
                old_id: a,
                new_id: lead_id(&sa),
                new_next: next_commitment(&[0xee; 32]),
                next_secret: sa,
            })
        },
        say,
    );
    assert!(thief.is_err(), "the current secret can't rotate");
    let new_a = lead_id(&sa_next);
    native::team_call(
        &cfg,
        addr,
        &move |_, _| {
            Ok(Action::RotateLead {
                old_id: a,
                new_id: new_a,
                new_next: next_commitment(&sa_next2),
                next_secret: sa_next,
            })
        },
        say,
    )?;
    let s = settle(&cfg, &address, |s| s.is_lead(&new_a))?;
    assert!(!s.is_lead(&a));
    assert_eq!(
        s.lead_identity.get(&new_a),
        Some(&[0xaa; 32]),
        "identity carried over"
    );
    // The old secret has lost its rights.
    let stale = native::team_call(
        &cfg,
        addr,
        &move |now, _| {
            Ok(Action::CheckIn {
                now,
                lead_secret: sa,
            })
        },
        say,
    );
    assert!(stale.is_err());
    native::team_call(
        &cfg,
        addr,
        &move |now, _| {
            Ok(Action::CheckIn {
                now,
                lead_secret: sa_next,
            })
        },
        say,
    )?;
    eprintln!("   done: {address}");
    Ok(())
}

/// The app's layer on the chain: identities, per-team ids, facts from the
/// contract, a chain-mode member, anchoring with receipts.
#[test]
#[ignore]
fn devnet_team_session() -> Result<()> {
    use std::collections::BTreeSet;

    use crate::store::NewItem;
    use crate::team::Identity;
    use crate::team::carrier::FolderCarrier;
    use crate::team::chain::{self, ChainRole};
    use crate::team::event::{Body, ChainIds};
    use crate::team::identity::IdentityRoot;
    use crate::team::keystore::MemoryKeyStore;
    use crate::team::session::{self, Session};
    use crate::team::verify::{Membership, Role};
    use serde_json::json;

    let cfg = config();
    let shared = std::env::temp_dir().join(format!("metis-devnet-team-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&shared)?;
    let lead_root = IdentityRoot::generate()?;
    let lead = Identity::restore(&lead_root.phrase(), 0, &MemoryKeyStore::default())?;
    let member_root = IdentityRoot::generate()?;
    let member = Identity::restore(&member_root.phrase(), 0, &MemoryKeyStore::default())?;

    let mut ls = crate::store::tests::store();
    let project = ls.add_project("Launch", "", "blue")?;
    let carrier = json!({"folder": shared.display().to_string()});
    let team = session::create_team(&mut ls, &lead, "Lea", project, "Launch", carrier.clone())?;
    let uuid_s = ls.team(team)?.unwrap().uuid;
    let uuid = uuid::Uuid::parse_str(&uuid_s)?;
    let mut config = ls.team_config(team)?;
    config["membership"] = json!("chain");
    ls.set_team_config(team, &config)?;

    eprintln!("1. deploy with the lead's per-team ids");
    let mut policy = crate::team::policy::Policy::new(
        &uuid_s,
        "Launch",
        &lead.id,
        crate::team::policy::Transport {
            carrier: "folder".into(),
            folder: Some(shared.display().to_string()),
            relay: None,
        },
    );
    policy.membership = crate::team::policy::MembershipMode::Chain;
    let ids = chain::ids_from_root(&lead_root, 0, &uuid, ChainRole::Lead);
    let payer_secret = chain::payer_secret(&lead, &uuid)?;
    let genesis = TeamGenesis {
        policy: policy.hash(),
        first_lead: ids.id,
        first_next: ids.next,
        first_identity: lead.id,
        payer: payer_id(&payer_secret),
        inactive_secs: policy.inactive_secs(),
        notice_secs: policy.notice_secs(),
        anon_daily_limit: 0,
    };
    let (address, addr) = deploy_final(&cfg, &genesis)?;
    ls.set_team_chain(team, "undeployed", &address)?;
    ls.set_team_policy(team, &policy.to_bytes(), &policy.hash())?;
    let st = state(&cfg, &address)?;
    let facts = chain::facts(&uuid_s, Membership::Chain, &st);
    assert_eq!(
        facts.leads,
        BTreeSet::from([lead.id]),
        "leads come from the chain"
    );
    assert_eq!(
        chain::my_generation(&lead, &uuid, &st, ChainRole::Lead),
        Some(0)
    );

    eprintln!("2. a member joins with their member ids");
    ls.add_item(NewItem {
        project_id: project,
        section_id: None,
        parent_id: None,
        content: "Spec",
        priority: 4,
        due: None,
        due_time: None,
        labels: &[],
        at_start: false,
    })?;
    let mut lc = FolderCarrier::new(&shared, &uuid_s)?;
    Session::open(&mut ls, team, &lead)?.sync(&mut lc, &facts)?;
    let inv = session::invite(&mut ls, team, carrier)?;
    assert_eq!(inv.membership, "chain");
    let mut ms = crate::store::tests::store();
    let mids = chain::ids_from_root(&member_root, 0, &uuid, ChainRole::Member);
    let mteam = session::join_with(
        &mut ms,
        &member,
        "Max",
        &inv,
        Some(ChainIds {
            id: crate::team::crypto::to_hex(&mids.id),
            next: crate::team::crypto::to_hex(&mids.next),
        }),
    )?;
    let mut mc = FolderCarrier::new(&shared, &uuid_s)?;
    Session::open(&mut ms, mteam, &member)?.sync(&mut mc, &facts)?;
    let out = Session::open(&mut ls, team, &lead)?.sync(&mut lc, &facts)?;
    let got = out
        .join_chain_ids
        .get(&member.id)
        .expect("ids in the join request")
        .clone();
    assert_eq!(got.id, crate::team::crypto::to_hex(&mids.id));

    eprintln!("3. the lead accepts: certify + key, and add_member on-chain");
    Session::open(&mut ls, team, &lead)?.accept(&facts, &member.id, "Max")?;
    let lead_secret = chain::secret_of(&lead, 0, &uuid).unwrap();
    let (mid, mnext) = (mids.id, mids.next);
    let member_identity = member.id;
    native::team_call(
        &cfg,
        addr,
        &move |_, _| {
            Ok(Action::AddMember {
                id: mid,
                next: mnext,
                identity: member_identity,
                lead_secret,
            })
        },
        say,
    )?;
    let st = settle(&cfg, &address, |s| s.members.contains_key(&mids.id))?;
    let facts = chain::facts(&uuid_s, Membership::Chain, &st);
    assert!(facts.chain_members.contains(&member.id));
    Session::open(&mut ls, team, &lead)?.sync(&mut lc, &facts)?;
    let out = Session::open(&mut ms, mteam, &member)?.sync(&mut mc, &facts)?;
    let task = out
        .view
        .tasks
        .keys()
        .next()
        .expect("the task reached the member")
        .clone();
    {
        let mut s = Session::open(&mut ms, mteam, &member)?;
        s.commit(&task)?;
        s.sync(&mut mc, &facts)?;
    }
    let out = Session::open(&mut ls, team, &lead)?.sync(&mut lc, &facts)?;
    assert_eq!(out.view.tasks[&task].committed, Some(member.id));
    assert_eq!(out.view.people[&member.id].role, Role::Member);

    eprintln!("4. the payer anchors the batch and posts receipts");
    let pending = crate::team::anchor::unanchored(&out.view, &st, &policy);
    assert!(
        !pending.is_empty(),
        "governance and commitments are anchored"
    );
    let batch: Vec<_> = pending.iter().map(|(id, _)| *id).collect();
    let root = crate::team::anchor::root(&batch)?;
    let landed = native::team_call(
        &cfg,
        addr,
        &move |_, _| Ok(Action::AnchorBatch { root, payer_secret }),
        say,
    )?;
    let st = settle(&cfg, &address, |s| s.anchors.contains(&root))?;
    Session::open(&mut ls, team, &lead)?.append(
        &Body::AnchorReceipts {
            tx_hash: landed.tx_hash,
            block_height: landed.block_height,
            block_time_ms: landed.block_time_ms,
            receipts: crate::team::anchor::receipts(&batch)?,
        },
        None,
    )?;
    Session::open(&mut ls, team, &lead)?.sync(&mut lc, &facts)?;
    let out = Session::open(&mut ms, mteam, &member)?.sync(&mut mc, &facts)?;
    let anchored = crate::team::anchor::verified(&out.view, &st, &policy);
    assert_eq!(
        anchored.len(),
        batch.len(),
        "the member verifies every receipt against the chain"
    );
    assert!(crate::team::anchor::unanchored(&out.view, &st, &policy).is_empty());

    eprintln!("5. removal: remove_member on-chain; the member's new events stop counting");
    native::team_call(
        &cfg,
        addr,
        &move |_, _| {
            Ok(Action::RemoveMember {
                id: mid,
                lead_secret,
            })
        },
        say,
    )?;
    let st = settle(&cfg, &address, |s| !s.members.contains_key(&mids.id))?;
    let facts = chain::facts(&uuid_s, Membership::Chain, &st);
    {
        let mut s = Session::open(&mut ms, mteam, &member)?;
        s.comment(&task, "still here?", None)?;
        s.sync(&mut mc, &facts)?;
    }
    let out = Session::open(&mut ls, team, &lead)?.sync(&mut lc, &facts)?;
    assert!(
        out.view.pending + out.view.rejected >= 1,
        "not a member on-chain any more"
    );
    std::fs::remove_dir_all(&shared)?;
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
    let (address, addr) = deploy_final(&cfg, &genesis)?;
    let s = state(&cfg, &address)?;
    assert_eq!(s.anon_limit, 2);
    assert_eq!(s.anon_size, 0);
    eprintln!("   deployed at {address}");

    eprintln!("2. the lead adds two anonymous members");
    for leaf in [anon_leaf(&n1), anon_leaf(&n2)] {
        native::team_call(
            &cfg,
            addr,
            &move |_, _| {
                Ok(Action::AddAnonMember {
                    leaf,
                    lead_secret: sa,
                })
            },
            say,
        )?;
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
            Ok(Action::AnchorAnon {
                event_id,
                day,
                k: 0,
                anon_secret: n1,
                path: st.anon_path(&anon_leaf(&n1))?,
            })
        },
        say,
    )?;
    let day = posted
        .lock()
        .map_err(|_| anyhow::anyhow!("poisoned"))?
        .ok_or_else(|| anyhow::anyhow!("no post"))?;
    let s = settle(&cfg, &address, |s| s.anon_anchors.contains(&event_id))?;
    assert!(s.anon_nullifiers.contains(&anon_nullifier(&n1, day, 0)));

    eprintln!("4. the same (day, k) again is refused");
    let again = native::team_call(
        &cfg,
        addr,
        &move |_, st| {
            Ok(Action::AnchorAnon {
                event_id: [0x5f; 32],
                day,
                k: 0,
                anon_secret: n1,
                path: st.anon_path(&anon_leaf(&n1))?,
            })
        },
        say,
    );
    assert!(again.is_err(), "a reused (day, k) must be refused");
    eprintln!("   refused: {:#}", again.unwrap_err());

    eprintln!("5. member 2 is removed and can't post, even with its old path");
    let old_path = state(&cfg, &address)?.anon_path(&anon_leaf(&n2))?;
    native::team_call(
        &cfg,
        addr,
        &move |_, _| {
            Ok(Action::RemoveAnonMember {
                index: 1,
                lead_secret: sa,
            })
        },
        say,
    )?;
    let s = settle(&cfg, &address, |s| s.anon_slot(&anon_leaf(&n2)).is_none())?;
    assert_eq!(s.anon_member_count(), 1);
    assert!(s.anon_path(&anon_leaf(&n2)).is_err());
    let removed = native::team_call(
        &cfg,
        addr,
        &move |now, _| {
            let day = u32::try_from(now / DAY_SECS)?;
            Ok(Action::AnchorAnon {
                event_id: [0x60; 32],
                day,
                k: 1,
                anon_secret: n2,
                path: old_path.clone(),
            })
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
            Ok(Action::AnchorAnon {
                event_id: [0x61; 32],
                day,
                k: 1,
                anon_secret: n1,
                path: st.anon_path(&anon_leaf(&n1))?,
            })
        },
        say,
    )?;
    settle(&cfg, &address, |s| s.anon_anchors.contains(&[0x61; 32]))?;
    eprintln!("   done: {address}");
    Ok(())
}
