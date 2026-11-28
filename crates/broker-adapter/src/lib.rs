#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! M2.6 broker-neutral adapter contract and deterministic simulator.
//!
//! The adapter binds the complete typed order request from the authoritative
//! OMS. Strategies and the risk engine never see this interface. No broker
//! SDK, network endpoint, live routing or order submission to a real venue
//! exists here.
//!
//! # Simulation boundary
//!
//! `SimulatedBroker` is simulation-only infrastructure. It is not compiled into
//! any production application by default: the module and its re-exports are
//! gated behind `#[cfg(any(test, feature = "market-shaped-tests"))]`. The
//! explicit `market-shaped-tests` opt-in is reserved for contract tests and the
//! quarantined simulation crate; no gate command enables it workspace-wide.
//! A production binary that imports `SimulatedBroker` therefore fails to build.

pub mod contract;
pub mod error;

#[cfg(any(test, feature = "market-shaped-tests"))]
pub mod simulator;

pub use contract::{
    BrokerAdapter, //
    BrokerEvent,
    BrokerOrderRequest,
    BrokerOrderStatus,
    CancelRequest,
    SubmissionAck,
    SubmissionOutcome,
};
pub use error::AdapterError;

#[cfg(any(test, feature = "market-shaped-tests"))]
pub use simulator::{
    CancelBehavior, //
    SimulatedBroker,
    SimulatorConfig,
    SubmitBehavior,
};
