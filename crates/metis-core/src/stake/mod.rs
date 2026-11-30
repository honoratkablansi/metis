//! Stakes on a habit (`docs/HABITS.md` §9.4, phase H7): NIGHT locked in the
//! habit stake contract (`midnight/stake/habit_stake.compact`) and paid back
//! week by week, to the staker when a referee says the week was met (or
//! nobody settles it in time), to a forfeit address or nowhere (lock) when
//! it was missed.
//!
//! - [`contract`]: the contract's two builds, circuits, hashes and ledger.
//! - [`program`]: its calls (Impact programs ported from the compiled
//!   JavaScript, with drift tests), deploy, and the pre-stake check.
//! - [`keys`]: its prover keys.
//! - [`cli`]: `metis stake …` on a local devnet.
//!
//! The wallet side (sync, fees, NIGHT inputs, proving, submitting) is in
//! [`crate::native::stake`].

pub mod cli;
pub mod contract;
pub mod keys;
pub mod program;
