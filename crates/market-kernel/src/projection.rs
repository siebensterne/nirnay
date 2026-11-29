//! Deterministic projection from verified observations to kernel events.
//!
//! TEMPORARY R0.1 boundary control (RRP-004): the frozen Upstox converter
//! presents a local capture/receive counter as a `SequenceScope::Connection`
//! source sequence and reuses the raw capture journal digest as a reference
//! revision. This module fails closed on both claims at the kernel boundary.
//! The control does not correct the frozen source, grant any right, or admit
//! any dataset; it only stops local metadata from being promoted into a
//! stronger continuity or identity claim than the evidence supports. It is
//! removed once an approved migration record replaces the frozen converter.

use std::collections::{
    BTreeMap, //
    BTreeSet,
};

use market_event::{
    ContentId, //
    ContinuityMachine,
    KernelEvent,
    OriginClass,
    SequenceScope,
    StreamState,
    capture_frame_id,
    observation_id,
};

use crate::{
    error::KernelError, //
    input::SourceObservation,
};

/// Session input schema version.
pub const KERNEL_SESSION_SCHEMA_VERSION: u32 = 1;

/// A verified session of instrument-local observations.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KernelSession {
    pub schema_version: u32,
    /// Source scope used in observation identity (e.g. venue or feed scope).
    pub source_scope: String,
    /// Exact reference revision asserted for this session, if any.
    pub session_reference_revision: Option<String>,
    pub observations: Vec<SourceObservation>,
}

impl KernelSession {
    pub fn validate(&self) -> Result<(), KernelError> {
        if self.schema_version != KERNEL_SESSION_SCHEMA_VERSION {
            return Err(KernelError::UnsupportedSessionSchema(self.schema_version));
        }
        if self.observations.is_empty() {
            return Err(KernelError::EmptySession);
        }
        for observation in &self.observations {
            observation.validate()?;
        }
        Ok(())
    }
}

/// How much a declared source sequence is allowed to claim.
///
/// TEMPORARY boundary control while the RRP-004 converter awaits an approved
/// migration record. This classifies what the kernel may believe about the
/// *declared* sequence, not what the source intended when it declared it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SequenceTrust {
    /// Backed by a provider-issued sequence with a real scope.
    ProviderBacked,
    /// The declared "sequence" is only a local capture/receive counter. It
    /// stays in receive metadata and never becomes a source sequence or a
    /// continuity key.
    LocalCounterOnly,
}

/// One provenance shape whose declared sequence is only a local counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LocalCounterProvenance {
    source_id: &'static str,
    channel_id: &'static str,
}

/// Explicit registry of capture-local-only provenances.
///
/// TEMPORARY boundary control. The current entry names the frozen converter
/// exactly: source identity `upstox` and its V3 feed channel. Adding an entry
/// hardens the boundary only; removing one requires an approved migration
/// record for the frozen source. Provenances not listed here keep the kernel's
/// existing rule that a declared scoped sequence is provider-backed.
const LOCAL_COUNTER_PROVENANCES: &[LocalCounterProvenance] = &[LocalCounterProvenance {
    source_id: "upstox",
    channel_id: "upstox-v3-feed",
}];

/// Classify whether an observation's declared sequence is provider-backed.
///
/// A local receive act is local by definition and can never carry a provider
/// sequence, whatever scope the caller declares. The explicit registry then
/// covers the frozen capture-layer frame shape that promotes its local
/// counter to `SequenceScope::Connection`.
#[must_use]
pub fn classify_sequence_trust(observation: &SourceObservation) -> SequenceTrust {
    if observation.origin_class == OriginClass::LocalReceive {
        return SequenceTrust::LocalCounterOnly;
    }
    let known_local = LOCAL_COUNTER_PROVENANCES.iter().any(|entry| {
        observation.source_id == entry.source_id
            && observation.channel_id.as_deref() == Some(entry.channel_id)
    });
    if known_local {
        return SequenceTrust::LocalCounterOnly;
    }
    SequenceTrust::ProviderBacked
}

/// The scope in which a source sequence value orders observations.
///
/// A local receive counter is never a source sequence and is not a key here.
/// When a provider supplies no sequence scope, no continuity claim is made at
/// all and the event is marked `Unverified`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContinuityKey {
    pub source_id: String,
    pub source_session_id: String,
    pub scope: SequenceScope,
    pub channel_id: Option<String>,
    pub provider_instrument_id: Option<String>,
}

impl ContinuityKey {
    /// Build the key declared by the observation's sequence scope.
    /// Instrument identity is included only for provider-per-instrument
    /// sequences; a channel sequence is shared by all instruments in a frame.
    pub fn for_observation(observation: &SourceObservation) -> Option<Self> {
        // TEMPORARY boundary control: a capture-local counter never opens a
        // continuity tracker, even when the caller declares Connection scope.
        if classify_sequence_trust(observation) == SequenceTrust::LocalCounterOnly {
            return None;
        }
        if observation.sequence.is_none() || observation.sequence_scope == SequenceScope::None {
            return None;
        }
        let instrument = if observation.sequence_scope == SequenceScope::ProviderInstrument {
            Some(observation.provider_instrument_id.clone())
        } else {
            None
        };
        Some(Self {
            source_id: observation.source_id.clone(),
            source_session_id: observation.source_session_id.clone(),
            scope: observation.sequence_scope,
            channel_id: observation.channel_id.clone(),
            provider_instrument_id: instrument,
        })
    }
}

/// Explicit, typed reasons a reference or identity claim is refused at the
/// boundary. Each refusal is observable by the caller; none is silently
/// upgraded to a resolved instrument or a reference snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundaryRefusal {
    /// The declared "reference revision" is a raw capture/journal digest.
    RawDigestAsReference,
    /// The canonical id is the provider id verbatim, with no validated map.
    UnmappedProviderInstrument,
    /// A resolved instrument was claimed without any reference snapshot id.
    MissingReferenceSnapshot,
}

/// Validate the reference and identity claims of one observation.
///
/// TEMPORARY boundary control while the RRP-004 converter awaits an approved
/// migration record. A raw frame digest is capture evidence, never a reference
/// snapshot; a provider instrument id is not a canonical id without a
/// validated mapping. The raw-frame-digest check is global: a capture frame
/// digest is never a reference snapshot for any provenance. Only the
/// bare-digest and verbatim-id checks are scoped to the capture-local
/// provenance registry, so an unrelated source is not silently reclassified by
/// this temporary control.
pub fn check_reference_claim(
    observation: &SourceObservation,
    session: &KernelSession,
) -> Result<(), BoundaryRefusal> {
    let revision = observation
        .reference_revision
        .as_deref()
        .or(session.session_reference_revision.as_deref());
    let snapshot = revision.filter(|value| !value.is_empty());

    if snapshot == Some(observation.raw_frame_hash.as_str()) {
        return Err(BoundaryRefusal::RawDigestAsReference);
    }
    let local_counter_only =
        classify_sequence_trust(observation) == SequenceTrust::LocalCounterOnly;
    if local_counter_only && snapshot.is_some_and(|value| ContentId::parse(value).is_ok()) {
        // The frozen converter's revision is the raw capture journal digest:
        // a bare content digest with no reference snapshot identity.
        return Err(BoundaryRefusal::RawDigestAsReference);
    }
    if local_counter_only
        && observation.instrument_id.as_deref() == Some(observation.provider_instrument_id.as_str())
    {
        return Err(BoundaryRefusal::UnmappedProviderInstrument);
    }
    if observation.instrument_id.is_some() && snapshot.is_none() {
        return Err(BoundaryRefusal::MissingReferenceSnapshot);
    }
    Ok(())
}

/// Project one verified observation into a kernel event.
///
/// Fail closed for any provenance classified `LocalCounterOnly`: such an
/// observation is demoted to `Unverified` with no canonical identity here, so
/// neither this public path nor `project_session` can return a clean event for
/// a local capture/receive counter.
pub fn project_observation(
    session: &KernelSession,
    observation: &SourceObservation,
) -> Result<KernelEvent, KernelError> {
    observation.validate()?;
    // TEMPORARY boundary control: reject raw-digest-as-reference, a missing
    // snapshot identity, and an unvalidated provider-id promotion before any
    // identity or instrument resolution is published. The precise reason is
    // available from `check_reference_claim`; the projection fails closed.
    check_reference_claim(observation, session)
        .map_err(|_| KernelError::MissingReferenceRevision)?;
    let frame = capture_frame_id(&observation.canonical_payload)?;
    let obs = observation_id(
        &observation.source_id,
        &session.source_scope,
        &observation.provider_instrument_id,
        &observation.canonical_payload,
    )
    .map_err(|_| KernelError::EmptyFrame)?;

    let mut event = KernelEvent::observation_only(
        frame,
        obs,
        observation.raw_frame_hash.clone(),
        observation.origin_class,
        observation.source_id.clone(),
        observation.source_session_id.clone(),
        observation.provider_instrument_id.clone(),
        observation.receive_utc_ns,
        observation.receive_monotonic_ns,
    )
    .map_err(|_| KernelError::InvalidReceiveTime)?;

    event = event
        .with_receive_fence(observation.connection_epoch, observation.receive_sequence)
        .map_err(|_| KernelError::InvalidReceiveTime)?;
    if classify_sequence_trust(observation) == SequenceTrust::ProviderBacked {
        event.sequence = observation.sequence;
        event.sequence_scope = observation.sequence_scope;
    } else {
        // The local counter remains only in the receive fence set above
        // (`receive_sequence`); it is never published as a source sequence.
        event.sequence = None;
        event.sequence_scope = SequenceScope::None;
    }
    if let Some(source_time) = observation.source_time_ns {
        let domain = observation
            .source_clock_domain
            .clone()
            .unwrap_or_else(|| "provider_unspecified".to_owned());
        event = event
            .with_source_time(source_time, domain)
            .map_err(|_| KernelError::InvalidReceiveTime)?;
    }
    if let Some(instrument) = &observation.instrument_id {
        let revision = observation
            .reference_revision
            .as_deref()
            .or(session.session_reference_revision.as_deref())
            .ok_or(KernelError::MissingReferenceRevision)?;
        event = event
            .clone()
            .resolve_instrument(instrument.clone(), None, revision)
            .map_err(|_| KernelError::MissingReferenceRevision)?;
    }
    event.evidence_token = observation.evidence_token.clone();
    event.payload = observation.payload.clone();
    if classify_sequence_trust(observation) == SequenceTrust::LocalCounterOnly {
        // TEMPORARY boundary control: `observation_only` defaults to Clean, so
        // direct callers of this public function must be demoted here too.
        // A named snapshot and a mapped instrument do not make a capture-local
        // counter a source sequence or an actionable event.
        event.quality = StreamState::Unverified;
        event.instrument_id = None;
    }
    Ok(event)
}

/// Project a whole verified session deterministically.
///
/// Continuity is keyed by the declared sequence scope: source session,
/// channel and scope, plus instrument only when the provider sequence is
/// per-instrument. Connection epochs stay inside the tracker so a reconnect
/// cannot silently clear a gap. A source with no sequence scope produces
/// `Unverified` events, never clean ones. The same is true of any provenance
/// classified `LocalCounterOnly` by the temporary sequence-trust policy,
/// whatever `SequenceScope` the caller declared.
pub fn project_session(session: &KernelSession) -> Result<Vec<KernelEvent>, KernelError> {
    session.validate()?;
    let mut machines: BTreeMap<ContinuityKey, ContinuityMachine> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut events = Vec::with_capacity(session.observations.len());

    for observation in &session.observations {
        let mut event = project_observation(session, observation)?;
        if !seen.insert(event.observation_id.clone()) {
            return Err(KernelError::DuplicateObservation);
        }
        if classify_sequence_trust(observation) == SequenceTrust::LocalCounterOnly {
            // TEMPORARY boundary control: an epoch change or a rising local
            // counter never clears this state or produces verified continuity.
            event.quality = StreamState::Unverified;
            event.instrument_id = None;
            events.push(event);
            continue;
        }
        match ContinuityKey::for_observation(observation) {
            None => {
                event.quality = StreamState::Unverified;
                event.instrument_id = None;
            }
            Some(key) => {
                let sequence = observation.sequence.ok_or(KernelError::MissingSequence)?;
                let machine = machines.entry(key).or_default();
                machine
                    .observe(observation.connection_epoch, sequence)
                    .map_err(|_| KernelError::InvalidReceiveTime)?;
                event.quality = machine.state();
                if matches!(
                    event.quality,
                    StreamState::Gap | StreamState::Recovering | StreamState::Unverified
                ) {
                    event.instrument_id = None;
                }
            }
        }
        events.push(event);
    }
    Ok(events)
}
