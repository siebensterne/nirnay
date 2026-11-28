#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! M2.6 broker-neutral adapter contract and deterministic simulator.
//!
//! The adapter binds the complete typed order request from the authoritative
//! OMS. Strategies and the risk engine never see this interface. No broker
//! SDK, network endpoint, live routing or order submission to a real venue
//! exists here.
//!
//! # Simulation boundary and feature-unification caveat
//!
//! `SimulatedBroker` is simulation-only infrastructure. The module and its
//! re-exports are gated behind `#[cfg(any(test, feature = "market-shaped-tests"))]`,
//! so a **DEFAULT standalone production build** of a crate that depends on
//! broker-adapter with default features does not compile the simulator and
//! cannot import it.
//!
//! Caveat: Cargo unifies features across a workspace build. The quarantined
//! `simulation/paper-runner` crate opts into `market-shaped-tests`, so in a
//! workspace-wide build that feature can be enabled for broker-adapter and the
//! simulator module may be compiled. This gate is therefore a default-build
//! boundary, not a workspace-wide prohibition, and no claim is made that every
//! possible workspace build excludes the simulator. Contract tests enable the
//! feature explicitly; no gate command enables it by default.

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
