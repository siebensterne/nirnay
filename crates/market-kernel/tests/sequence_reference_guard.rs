// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! TEMPORARY R0.1 boundary tests (RRP-004).
//!
//! These exercise the kernel-side fail-closed policy while the frozen Upstox
//! converter awaits an approved migration record. No real capture, dataset,
//! right or provider admission is asserted here.

use market_event::{
    ContentId, //
    OriginClass,
    SequenceScope,
    StreamState,
    capture_frame_id,
    observation_id,
};
use market_kernel::{
    KernelError,   //
    KernelSession, //
    SourceObservation,
    project_observation,
    project_session,
    projection::{
        BoundaryRefusal, //
        ContinuityKey,   //
        SequenceTrust,   //
        check_reference_claim,
        classify_sequence_trust,
    },
};

fn digest(text: &str) -> ContentId {
    capture_frame_id(text.as_bytes()).expect("content id")
}

/// The current frozen converter shape: `upstox` identity, V3 feed channel,
/// raw-wire-frame origin, a local capture counter declared as Connection, and
/// a reference snapshot id that is not a raw digest.
fn upstox_observation(
    frame: &str,
    instrument: &str,
    counter: u64,
    epoch: u64,
) -> SourceObservation {
    SourceObservation {
        raw_frame_hash: digest(frame),
        source_id: "upstox".to_owned(),
        source_session_id: "certification-session".to_owned(),
        provider_instrument_id: instrument.to_owned(),
        canonical_payload: format!("{frame}:{instrument}:{counter}").into_bytes(),
        origin_class: OriginClass::RawWireFrame,
        receive_utc_ns: 1_700_000_000_000_000_000 + counter as i64,
        receive_monotonic_ns: counter,
        source_time_ns: Some(1_699_999_999_000_000_000 + counter as i64),
        source_clock_domain: Some("provider_current_ts_ms".to_owned()),
        channel_id: Some("upstox-v3-feed".to_owned()),
        connection_epoch: epoch,
        receive_sequence: counter,
        sequence: Some(counter),
        sequence_scope: SequenceScope::Connection,
        reference_revision: Some("reference-snapshot-01".to_owned()),
        instrument_id: Some(format!("nse.cash.{instrument}")),
        evidence_token: None,
        payload: None,
    }
}

/// A source whose declared sequence really is provider-issued.
fn provider_observation(
    frame: &str,
    instrument: &str,
    sequence: u64,
    epoch: u64,
) -> SourceObservation {
    SourceObservation {
        raw_frame_hash: digest(frame),
        source_id: "venue-feed".to_owned(),
        source_session_id: "certification-session".to_owned(),
        provider_instrument_id: instrument.to_owned(),
        canonical_payload: format!("{frame}:{instrument}:{sequence}").into_bytes(),
        origin_class: OriginClass::SdkCallback,
        receive_utc_ns: 1_700_000_000_000_000_000 + sequence as i64,
        receive_monotonic_ns: sequence,
        source_time_ns: None,
        source_clock_domain: None,
        channel_id: Some("venue-channel".to_owned()),
        connection_epoch: epoch,
        receive_sequence: sequence,
        sequence: Some(sequence),
        sequence_scope: SequenceScope::Channel,
        reference_revision: Some("reference-snapshot-01".to_owned()),
        instrument_id: Some(format!("nse.cash.{instrument}")),
        evidence_token: None,
        payload: None,
    }
}

fn session(observations: Vec<SourceObservation>) -> KernelSession {
    KernelSession {
        schema_version: market_kernel::KERNEL_SESSION_SCHEMA_VERSION,
        source_scope: "NSE".to_owned(),
        session_reference_revision: None,
        observations,
    }
}

#[test]
fn upstox_connection_scope_local_counter_is_unverified() -> Result<(), Box<dyn std::error::Error>> {
    let observation = upstox_observation("frame-a", "NSE_EQ|A", 7, 1);
    assert_eq!(
        classify_sequence_trust(&observation),
        SequenceTrust::LocalCounterOnly,
        "the frozen converter provenance declares only a local counter"
    );
    assert_eq!(
        ContinuityKey::for_observation(&observation),
        None,
        "a local counter never opens a continuity tracker"
    );

    let events = project_session(&session(vec![observation]))?;
    assert_eq!(events.len(), 1, "one observation projects to one event");
    assert_eq!(
        events[0].quality,
        StreamState::Unverified,
        "Connection scope is not trusted for this provenance"
    );
    assert_eq!(
        events[0].sequence, None,
        "the local counter is never published as a source sequence"
    );
    assert_eq!(
        events[0].sequence_scope,
        SequenceScope::None,
        "no source sequence scope is claimed"
    );
    assert_eq!(
        events[0].receive_sequence, 7,
        "the local counter stays in receive sequence metadata"
    );
    assert_eq!(
        events[0].instrument_id, None,
        "an unverified event is not resolved"
    );
    assert!(
        !events[0].is_actionable(),
        "an unverified event cannot drive exposure"
    );
    Ok(())
}

#[test]
fn local_counter_is_never_clean_on_public_paths() -> Result<(), Box<dyn std::error::Error>> {
    // A named snapshot and a mapped instrument would otherwise resolve to a
    // Clean, actionable event from the public single-observation path.
    let observation = upstox_observation("direct-frame", "NSE_EQ|A", 3, 1);
    let s = session(vec![observation.clone()]);
    let direct = project_observation(&s, &observation)?;
    assert_eq!(
        direct.quality,
        StreamState::Unverified,
        "project_observation demotes a capture-local counter"
    );
    assert_eq!(
        direct.instrument_id, None,
        "no canonical identity is published for a local counter"
    );
    assert_eq!(direct.sequence, None, "no source sequence is published");
    assert!(
        !direct.is_actionable(),
        "the direct public path cannot return an actionable event"
    );

    let via_session = project_session(&s)?;
    assert_eq!(via_session.len(), 1, "one observation projects once");
    assert_eq!(
        via_session[0].quality,
        StreamState::Unverified,
        "project_session demotes the same observation"
    );
    assert!(
        !via_session[0].is_actionable(),
        "the session public path cannot return an actionable event"
    );
    Ok(())
}

#[test]
fn local_receive_origin_is_demoted_without_continuity() -> Result<(), Box<dyn std::error::Error>> {
    let mut observation = provider_observation("local-receive", "NSE_EQ|A", 5, 1);
    observation.origin_class = OriginClass::LocalReceive;
    observation.source_id = "unlisted-source".to_owned();
    observation.channel_id = Some("unlisted-channel".to_owned());
    observation.sequence_scope = SequenceScope::Connection;
    assert_eq!(
        classify_sequence_trust(&observation),
        SequenceTrust::LocalCounterOnly,
        "a local receive act is local by definition, outside the registry"
    );
    assert_eq!(
        ContinuityKey::for_observation(&observation),
        None,
        "a local receive origin never opens a continuity tracker"
    );

    let s = session(vec![observation.clone()]);
    let direct = project_observation(&s, &observation)?;
    assert_eq!(
        direct.quality,
        StreamState::Unverified,
        "the direct public path demotes a local receive origin"
    );
    assert_eq!(direct.sequence, None, "no source sequence is claimed");
    assert!(
        !direct.is_actionable(),
        "a local receive origin cannot drive exposure"
    );
    let via_session = project_session(&s)?;
    assert_eq!(
        via_session[0].quality,
        StreamState::Unverified,
        "the session public path demotes a local receive origin"
    );
    Ok(())
}

#[test]
fn provider_sequenced_source_still_gets_continuity() -> Result<(), Box<dyn std::error::Error>> {
    let s = session(vec![
        provider_observation("f1", "NSE_EQ|A", 1, 1),
        provider_observation("f2", "NSE_EQ|A", 4, 1),
    ]);
    assert_eq!(
        classify_sequence_trust(&s.observations[0]),
        SequenceTrust::ProviderBacked,
        "a real provider sequence remains trusted"
    );
    assert!(
        ContinuityKey::for_observation(&s.observations[0]).is_some(),
        "a trusted source with scope still has a continuity key"
    );
    let events = project_session(&s)?;
    assert_eq!(
        events[0].quality,
        StreamState::Clean,
        "first provider tick is clean"
    );
    assert_eq!(
        events[1].quality,
        StreamState::Gap,
        "a provider gap is explicit"
    );
    assert_eq!(
        events[0].sequence,
        Some(1),
        "the provider sequence is published as a source sequence"
    );
    Ok(())
}

#[test]
fn raw_frame_digest_as_reference_is_rejected() {
    let mut observation = upstox_observation("frame-b", "NSE_EQ|A", 1, 1);
    let raw = observation.raw_frame_hash.to_string();
    observation.reference_revision = Some(raw);
    assert_eq!(
        check_reference_claim(&observation, &session(vec![observation.clone()])),
        Err(BoundaryRefusal::RawDigestAsReference),
        "a raw frame digest is not a reference snapshot"
    );
    assert_eq!(
        project_session(&session(vec![observation])),
        Err(KernelError::MissingReferenceRevision),
        "the session is rejected before publication"
    );
}

#[test]
fn raw_journal_digest_as_reference_is_rejected() {
    let mut observation = upstox_observation("frame-c", "NSE_EQ|A", 1, 1);
    let journal_digest = digest("raw-capture-journal").to_string();
    observation.reference_revision = Some(journal_digest.clone());
    let mut s = session(vec![observation]);
    s.session_reference_revision = Some(journal_digest);
    assert_eq!(
        check_reference_claim(&s.observations[0], &s),
        Err(BoundaryRefusal::RawDigestAsReference),
        "a bare journal digest is not a reference snapshot id"
    );
    assert_eq!(
        project_session(&s),
        Err(KernelError::MissingReferenceRevision),
        "the frozen converter reference shape fails closed"
    );
}

#[test]
fn unmapped_provider_instrument_is_not_promoted() {
    let mut observation = upstox_observation("frame-d", "NSE_EQ|A", 1, 1);
    observation.instrument_id = Some(observation.provider_instrument_id.clone());
    assert_eq!(
        check_reference_claim(&observation, &session(vec![observation.clone()])),
        Err(BoundaryRefusal::UnmappedProviderInstrument),
        "a provider id copied into the canonical field is not a mapping"
    );
    assert_eq!(
        project_session(&session(vec![observation])),
        Err(KernelError::MissingReferenceRevision),
        "no canonical identity is accepted without a validated mapping"
    );
}

#[test]
fn missing_reference_snapshot_is_refused() {
    let mut observation = upstox_observation("frame-e", "NSE_EQ|A", 1, 1);
    observation.reference_revision = None;
    assert_eq!(
        check_reference_claim(&observation, &session(vec![observation.clone()])),
        Err(BoundaryRefusal::MissingReferenceSnapshot),
        "a resolved claim without a snapshot id is refused"
    );
}

#[test]
fn reconnect_epoch_never_clears_gap_or_verifies_local_counter()
-> Result<(), Box<dyn std::error::Error>> {
    let trusted = session(vec![
        provider_observation("g1", "NSE_EQ|A", 1, 1),
        provider_observation("g2", "NSE_EQ|A", 4, 1),
        provider_observation("g3", "NSE_EQ|A", 1, 2),
    ]);
    let events = project_session(&trusted)?;
    assert_eq!(
        events[1].quality,
        StreamState::Gap,
        "the provider stream has a gap"
    );
    assert_eq!(
        events[2].quality,
        StreamState::Recovering,
        "a reconnect never clears a gap without recovery evidence"
    );
    assert!(
        !events[2].is_actionable(),
        "the reconnected provider event stays non-actionable"
    );

    let local = session(vec![
        upstox_observation("l1", "NSE_EQ|A", 1, 1),
        upstox_observation("l2", "NSE_EQ|A", 4, 1),
        upstox_observation("l3", "NSE_EQ|A", 1, 2),
    ]);
    let events = project_session(&local)?;
    assert!(
        events
            .iter()
            .all(|event| event.quality == StreamState::Unverified),
        "epoch changes never verify a capture-local counter"
    );
    assert!(
        events.iter().all(|event| event.sequence.is_none()),
        "no reconnect publishes the local counter as a source sequence"
    );
    Ok(())
}

#[test]
fn mutating_raw_frame_keeps_the_guard_and_changes_identity() {
    let first = upstox_observation("mutation-a", "NSE_EQ|A", 1, 1);
    let mut second = first.clone();
    second.raw_frame_hash = digest("mutation-a-frame-changed");
    assert_ne!(
        first.raw_frame_hash, second.raw_frame_hash,
        "the raw frame digest mutation is observable"
    );

    for observation in [&first, &second] {
        let mut claimed = observation.clone();
        claimed.reference_revision = Some(observation.raw_frame_hash.to_string());
        assert_eq!(
            check_reference_claim(&claimed, &session(vec![claimed.clone()])),
            Err(BoundaryRefusal::RawDigestAsReference),
            "a mutated raw digest is still refused as a reference"
        );
    }

    let mut mutated_payload = first.clone();
    mutated_payload.canonical_payload.push(b'!');
    let before = observation_id(
        &first.source_id,
        "NSE",
        &first.provider_instrument_id,
        &first.canonical_payload,
    )
    .expect("before id");
    let after = observation_id(
        &mutated_payload.source_id,
        "NSE",
        &mutated_payload.provider_instrument_id,
        &mutated_payload.canonical_payload,
    )
    .expect("after id");
    assert_ne!(
        before, after,
        "a raw frame byte mutation changes observation identity"
    );
}

#[test]
fn mutating_reference_revision_flips_the_boundary_claim() {
    let mut observation = upstox_observation("mutation-b", "NSE_EQ|A", 1, 1);
    assert_eq!(
        check_reference_claim(&observation, &session(vec![observation.clone()])),
        Ok(()),
        "a named snapshot reference is accepted"
    );
    observation.reference_revision = Some(observation.raw_frame_hash.to_string());
    assert_eq!(
        check_reference_claim(&observation, &session(vec![observation.clone()])),
        Err(BoundaryRefusal::RawDigestAsReference),
        "changing the reference to the raw digest is refused"
    );
}

#[test]
fn mutating_provenance_channel_narrows_the_temporary_policy() {
    let mut observation = upstox_observation("mutation-c", "NSE_EQ|A", 1, 1);
    assert_eq!(
        classify_sequence_trust(&observation),
        SequenceTrust::LocalCounterOnly,
        "the explicit V3 feed entry is active"
    );
    observation.channel_id = Some("other-feed".to_owned());
    assert_eq!(
        classify_sequence_trust(&observation),
        SequenceTrust::ProviderBacked,
        "the temporary policy is narrow: only the named shape is demoted"
    );
    assert!(
        ContinuityKey::for_observation(&observation).is_some(),
        "an unlisted provenance keeps the existing continuity rule"
    );
}
