// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Dataset execution-path probe. This is NOT a paper trading service.
//!
//! It drives canonical dataset quotes through the engine to observe the
//! execution path, and it constructs no strategy intent or decision. It refuses
//! to run unless a structurally VERIFIED NDC manifest/receipt pair, an explicit
//! ACCEPTED dataset proof and a real strategy-artifact digest are supplied and
//! checked against the dataset bytes. Missing values stay missing; nothing is
//! fabricated. An empty feature map is never reported as decision lineage.
//!
//! # Evidence caveat
//!
//! This probe checks that caller-supplied proof files declare `VERIFIED`,
//! `ADMITTED` and `ACCEPTED` states and that their digests are mutually bound
//! and bound to the dataset and artifact bytes. It does **NOT** verify NDC
//! signatures or release authenticity, and it grants no rights or dataset
//! acceptance. A positive result is an execution-path preflight only.

use std::collections::{
    BTreeMap, //
    BTreeSet,
};
use std::io::{
    BufRead, //
    BufReader,
};
use std::path::{
    Path, //
    PathBuf,
};

use anyhow::{
    Context, //
    bail,
    ensure,
};
use clap::Parser;
use cost_model::{
    ChargeBook, //
    ChargeRate,
};
use paper_engine::{
    Engine, //
    EngineConfig,
    PaperProfile,
    ReconcileInput,
};
use risk_engine::RiskPolicy;
use serde::{
    Deserialize, //
    Serialize,
    de::DeserializeOwned,
};
use sha2::{
    Digest, //
    Sha256,
};
use trading_core::{
    AccountId, //
    AlgoId,
    Continuity,
    EventTimes,
    Instrument,
    InstrumentCatalog,
    InstrumentId,
    InstrumentType,
    Isin,
    JournalRef,
    Listing,
    ListingStatus,
    LogicalNanos,
    Paise,
    PricePaise,
    Product,
    Quantity,
    QuoteSnapshot,
    RunId,
    Segment,
    SessionPhase,
    SettlementRegime,
    Side,
    StrategyId,
    TickAssignment,
    TradeDate,
    UtcNanos,
    Venue,
};

/// Operator-owned run configuration. Every money value is an integer; no
/// decimal or floating-point conversion occurs in this probe.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunSpec {
    schema_version: u32,
    stream_id: String,
    run_id: String,
    account_id: u64,
    strategy_id: u64,
    algo_id: u64,
    trade_date: String,
    max_quote_age_ns: u64,
    instrument: InstrumentSpec,
    risk: RiskSpec,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstrumentSpec {
    instrument_id: String,
    isin: String,
    venue: String,
    venue_symbol: String,
    market_lot: u64,
    tick_paise: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RiskSpec {
    max_order_quantity: u64,
    max_order_notional_paise: i64,
    max_position_quantity: u64,
    max_gross_exposure_paise: i64,
    max_daily_loss_paise: i64,
    max_open_orders: u32,
    max_orders_per_second: u32,
    max_price_deviation_ppm: u32,
    allow_short: bool,
}

/// Minimal verified NDC release binding required before any dataset bytes are
/// touched. This probe checks structural and digest consistency; it is not an
/// NDC release verifier and grants no rights.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NdcManifestProof {
    schema_version: u32,
    contract_version: String,
    release_id: String,
    dataset_id: String,
    dataset_sha256: String,
    verification: String,
    receipt_sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NdcReceiptProof {
    schema_version: u32,
    receipt_id: String,
    manifest_sha256: String,
    dataset_sha256: String,
    verdict: String,
    rights: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AcceptedDatasetProof {
    schema_version: u32,
    dataset_id: String,
    dataset_sha256: String,
    decision: String,
    strategy_artifact_sha256: String,
    verified_by: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StrategyArtifactProof {
    schema_version: u32,
    candidate_id: String,
    status: String,
}

/// Only the fields needed for quote conversion are parsed. Unknown fields in
/// a dataset row are accepted because the dataset schema is owned by Python.
#[derive(Debug, Deserialize)]
struct DatasetEvent {
    event_id: String,
    instrument_id: String,
    venue: String,
    event_kind: String,
    received_utc_ns: u64,
    source_timestamp_ns: Option<u64>,
    local_sequence: Option<u64>,
    bids: Vec<Level>,
    asks: Vec<Level>,
}

#[derive(Debug, Deserialize)]
struct Level {
    price: String,
    quantity: i64,
}

#[derive(Debug, Serialize)]
struct ProbeReport {
    schema_version: u32,
    probe: &'static str,
    stream_id: String,
    dataset_sha256: String,
    input_rows: u64,
    quotes_accepted: u64,
    journal_records: usize,
    journal_sha256: String,
    evidence_sequence: Option<u64>,
    evidence_hash: Option<String>,
    verification: String,
    ndc_manifest_sha256: String,
    ndc_receipt_sha256: String,
    accepted_dataset_proof_sha256: String,
    strategy_artifact_sha256: String,
    decision_lineage: &'static str,
    probe_notice: &'static str,
}

#[derive(Debug, Parser)]
#[command(
    name = "dataset-execution-probe",
    about = "Fail-closed dataset execution-path probe; not a paper trading service"
)]
struct Args {
    /// Directory containing an immutable dataset (events.jsonl).
    #[arg(long)]
    dataset: PathBuf,
    /// Operator-owned run specification.
    #[arg(long)]
    spec: PathBuf,
    /// Destination directory for the account journal and probe report.
    #[arg(long)]
    output: PathBuf,
    /// Verified NDC release manifest binding.
    #[arg(long)]
    ndc_manifest: PathBuf,
    /// Verified NDC admission receipt bound to that manifest.
    #[arg(long)]
    ndc_receipt: PathBuf,
    /// Explicit accepted-dataset proof bound to the manifest and artifact.
    #[arg(long)]
    dataset_proof: PathBuf,
    /// Real frozen strategy artifact whose digest is bound by the proof.
    #[arg(long)]
    strategy_artifact: PathBuf,
    /// Reopen an existing journal and verify idempotent replay.
    #[arg(long)]
    replay: bool,
}

#[derive(Debug)]
struct ProbeProofs {
    manifest_sha256: String,
    receipt_sha256: String,
    dataset_proof_sha256: String,
    strategy_artifact_sha256: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn require_digest(value: &str, field: &str) -> anyhow::Result<()> {
    ensure!(
        value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            && value.bytes().any(|byte| byte != b'0'),
        "{field} must be a non-zero 64-character lowercase hex digest"
    );
    Ok(())
}

fn read_proof_bytes(path: &Path, label: &str) -> anyhow::Result<Vec<u8>> {
    ensure!(path.is_file(), "{label} is missing: {}", path.display());
    std::fs::read(path).with_context(|| format!("reading {label}"))
}

fn parse_proof<T: DeserializeOwned>(bytes: &[u8], label: &str) -> anyhow::Result<T> {
    serde_json::from_slice(bytes).with_context(|| format!("invalid {label}"))
}

/// Canonical digest of a proof with its reciprocal binding field removed, so
/// the two manifest/receipt bindings are not circular.
fn digest_without(bytes: &[u8], field: &str, label: &str) -> anyhow::Result<String> {
    let mut value: serde_json::Value =
        parse_proof(bytes, label).with_context(|| format!("parsing {label} for binding"))?;
    let object = value
        .as_object_mut()
        .with_context(|| format!("{label} is not a JSON object"))?;
    ensure!(
        object.remove(field).is_some(),
        "{label} lacks the binding field {field}"
    );
    let canonical = serde_json::to_vec(&value).context("serializing canonical proof")?;
    Ok(sha256_hex(&canonical))
}

/// Fail-closed proof gate. Every required input is read and validated before
/// the dataset is opened. No field is defaulted, invented or inferred.
fn validate_proofs(args: &Args, dataset_sha256: &str) -> anyhow::Result<ProbeProofs> {
    let manifest_bytes = read_proof_bytes(&args.ndc_manifest, "NDC manifest")?;
    let receipt_bytes = read_proof_bytes(&args.ndc_receipt, "NDC receipt")?;
    let proof_bytes = read_proof_bytes(&args.dataset_proof, "accepted-dataset proof")?;
    let artifact_bytes = read_proof_bytes(&args.strategy_artifact, "strategy artifact")?;
    ensure!(
        !artifact_bytes.is_empty(),
        "strategy artifact is empty; no real digest can be derived"
    );

    let manifest: NdcManifestProof = parse_proof(&manifest_bytes, "NDC manifest")?;
    let receipt: NdcReceiptProof = parse_proof(&receipt_bytes, "NDC receipt")?;
    let dataset_proof: AcceptedDatasetProof = parse_proof(&proof_bytes, "accepted-dataset proof")?;
    let artifact: StrategyArtifactProof = parse_proof(&artifact_bytes, "strategy artifact")?;

    ensure!(
        manifest.schema_version == 1,
        "unsupported NDC manifest schema"
    );
    ensure!(
        receipt.schema_version == 1,
        "unsupported NDC receipt schema"
    );
    ensure!(
        dataset_proof.schema_version == 1,
        "unsupported accepted-dataset proof schema"
    );
    ensure!(
        artifact.schema_version == 1,
        "unsupported strategy artifact schema"
    );
    ensure!(
        manifest.verification == "VERIFIED",
        "NDC manifest is not marked VERIFIED"
    );
    ensure!(
        receipt.verdict == "VERIFIED",
        "NDC receipt verdict is not VERIFIED"
    );
    ensure!(
        receipt.rights == "ADMITTED",
        "NDC receipt does not carry an ADMITTED rights decision"
    );
    ensure!(
        dataset_proof.decision == "ACCEPTED",
        "dataset proof does not carry an ACCEPTED decision"
    );
    ensure!(
        !manifest.contract_version.is_empty()
            && !manifest.release_id.is_empty()
            && !manifest.dataset_id.is_empty()
            && !receipt.receipt_id.is_empty()
            && !dataset_proof.dataset_id.is_empty()
            && !dataset_proof.verified_by.is_empty()
            && !artifact.candidate_id.is_empty(),
        "proof identities must be present"
    );
    ensure!(
        artifact.status == "validated",
        "strategy artifact must be a real validated artifact; no approval is invented"
    );

    let manifest_sha256 = digest_without(&manifest_bytes, "receipt_sha256", "NDC manifest")?;
    let receipt_sha256 = digest_without(&receipt_bytes, "manifest_sha256", "NDC receipt")?;
    let dataset_proof_sha256 = sha256_hex(&proof_bytes);
    let strategy_artifact_sha256 = sha256_hex(&artifact_bytes);

    require_digest(&manifest.dataset_sha256, "manifest dataset_sha256")?;
    require_digest(&receipt.dataset_sha256, "receipt dataset_sha256")?;
    require_digest(&dataset_proof.dataset_sha256, "proof dataset_sha256")?;
    require_digest(&manifest.receipt_sha256, "manifest receipt_sha256")?;
    require_digest(&receipt.manifest_sha256, "receipt manifest_sha256")?;
    require_digest(
        &dataset_proof.strategy_artifact_sha256,
        "proof strategy_artifact_sha256",
    )?;
    require_digest(
        &strategy_artifact_sha256,
        "computed strategy artifact digest",
    )?;

    ensure!(
        manifest.dataset_sha256 == dataset_sha256
            && receipt.dataset_sha256 == dataset_sha256
            && dataset_proof.dataset_sha256 == dataset_sha256,
        "dataset digest is not bound by all three proofs"
    );
    ensure!(
        manifest.dataset_id == dataset_proof.dataset_id,
        "dataset identity differs between the manifest and the accepted-dataset proof"
    );
    ensure!(
        manifest.receipt_sha256 == receipt_sha256,
        "NDC manifest does not bind the supplied receipt"
    );
    ensure!(
        receipt.manifest_sha256 == manifest_sha256,
        "NDC receipt does not bind the supplied manifest"
    );
    ensure!(
        dataset_proof.strategy_artifact_sha256 == strategy_artifact_sha256,
        "accepted-dataset proof does not bind the real strategy artifact digest"
    );

    Ok(ProbeProofs {
        manifest_sha256,
        receipt_sha256,
        dataset_proof_sha256,
        strategy_artifact_sha256,
    })
}

fn quantity(value: u64) -> anyhow::Result<Quantity> {
    let signed = i64::try_from(value).context("quantity outside i64 range")?;
    Quantity::new(signed).context("invalid quantity")
}

fn decimal_to_paise(text: &str, field: &str) -> anyhow::Result<Paise> {
    let value = market_types::fixed::parse_scaled(text, 2)
        .with_context(|| format!("{field} is not an exact paise decimal"))?;
    ensure!(value > 0, "{field} must be positive");
    Ok(Paise(value))
}

fn parse_venue(text: &str) -> anyhow::Result<Venue> {
    match text {
        "NSE" => Ok(Venue::Nse),
        "BSE" => Ok(Venue::Bse),
        other => bail!("unsupported venue `{other}`; expected NSE or BSE"),
    }
}

fn parse_date(text: &str) -> anyhow::Result<TradeDate> {
    let parts: Vec<&str> = text.split('-').collect();
    ensure!(parts.len() == 3, "trade_date must be YYYY-MM-DD");
    let year = parts[0].parse::<i16>().context("invalid trade_date year")?;
    let month = parts[1].parse::<i8>().context("invalid trade_date month")?;
    let day = parts[2].parse::<i8>().context("invalid trade_date day")?;
    TradeDate::new(year, month, day)
        .ok()
        .context("invalid trade_date calendar value")
}

fn level_quantity(level: Option<&Level>, field: &str) -> anyhow::Result<Quantity> {
    let raw = level
        .with_context(|| format!("{field} is missing"))?
        .quantity;
    ensure!(raw > 0, "{field} must be positive");
    Quantity::new(raw).context("invalid quantity")
}

fn level_price(level: Option<&Level>, field: &str) -> anyhow::Result<PricePaise> {
    let text = &level.with_context(|| format!("{field} is missing"))?.price;
    let paise = decimal_to_paise(text, field)?;
    PricePaise::new(paise).context("invalid price")
}

fn times_for(event: &DatasetEvent) -> anyhow::Result<EventTimes> {
    let received = i64::try_from(event.received_utc_ns).context("receive time outside i64")?;
    ensure!(received > 0, "receive time must be positive");
    let source = match event.source_timestamp_ns {
        Some(value) => {
            let nanos = i64::try_from(value).context("source timestamp outside i64")?;
            Some(UtcNanos::new(nanos))
        }
        None => None,
    };
    Ok(EventTimes {
        source_time_utc: source,
        received_time_utc: UtcNanos::new(received),
        available_time: LogicalNanos::new(event.received_utc_ns),
        recorded_time_utc: UtcNanos::new(received),
    })
}

fn event_sequence(event: &DatasetEvent) -> anyhow::Result<u64> {
    if let Some(sequence) = event.local_sequence {
        ensure!(sequence > 0, "local_sequence must be positive");
        return Ok(sequence);
    }
    let digest = Sha256::digest(event.event_id.as_bytes());
    let bytes: [u8; 8] = digest[..8]
        .try_into()
        .context("short deterministic sequence digest")?;
    Ok(u64::from_le_bytes(bytes) | 1)
}

fn quote_for(
    event: &DatasetEvent,
    instrument_id: &InstrumentId,
    venue: Venue,
) -> anyhow::Result<QuoteSnapshot> {
    let bid_price = if event.bids.is_empty() {
        None
    } else {
        Some(level_price(event.bids.first(), "bids[0].price")?)
    };
    let ask_price = if event.asks.is_empty() {
        None
    } else {
        Some(level_price(event.asks.first(), "asks[0].price")?)
    };
    let bid_quantity = if bid_price.is_some() {
        level_quantity(event.bids.first(), "bids[0].quantity")?
    } else {
        Quantity::new(0)?
    };
    let ask_quantity = if ask_price.is_some() {
        level_quantity(event.asks.first(), "asks[0].quantity")?
    } else {
        Quantity::new(0)?
    };
    let quote = QuoteSnapshot {
        instrument_id: instrument_id.clone(),
        venue,
        bid_price,
        bid_quantity,
        ask_price,
        ask_quantity,
        continuity: Continuity::Snapshot,
    };
    quote
        .validate()
        .context("dataset quote failed domain validation")?;
    Ok(quote)
}

fn engine_config(spec: &RunSpec, instrument: Instrument) -> anyhow::Result<EngineConfig> {
    let account = AccountId::new(spec.account_id).context("invalid account_id")?;
    let strategy = StrategyId::new(spec.strategy_id).context("invalid strategy_id")?;
    let algo = AlgoId::new(spec.algo_id).context("invalid algo_id")?;
    let trade_date = parse_date(&spec.trade_date)?;
    let instrument_id = InstrumentId::new(&spec.instrument.instrument_id)
        .context("invalid instrument_id in spec")?;
    let risk = RiskPolicy {
        version: "dataset-probe-v1".to_owned(),
        allowed_accounts: BTreeSet::from([account]),
        allowed_strategies: BTreeSet::from([strategy]),
        allowed_algos: BTreeSet::from([algo]),
        allowed_instruments: BTreeSet::from([instrument_id]),
        max_order_quantity: quantity(spec.risk.max_order_quantity)
            .context("invalid risk max_order_quantity")?,
        max_order_notional_paise: Paise(spec.risk.max_order_notional_paise),
        max_position_quantity: quantity(spec.risk.max_position_quantity)
            .context("invalid risk max_position_quantity")?,
        max_gross_exposure_paise: Paise(spec.risk.max_gross_exposure_paise),
        max_daily_loss_paise: Paise(spec.risk.max_daily_loss_paise),
        max_open_orders: spec.risk.max_open_orders,
        max_orders_per_second: spec.risk.max_orders_per_second,
        max_price_deviation_ppm: spec.risk.max_price_deviation_ppm,
        max_quote_age_ns: spec.max_quote_age_ns,
        allow_short: spec.risk.allow_short,
        max_strategy_exposure_paise: Paise(spec.risk.max_gross_exposure_paise),
        max_sector_exposure_paise: None,
        stress_scenario: None,
        max_stress_loss_paise: None,
        max_participation_ppm: None,
        greek_limits: None,
        max_borrow_quantity: None,
        max_financing_cost_paise: None,
    };
    let rates = [Product::Delivery, Product::Intraday]
        .into_iter()
        .flat_map(|product| [Side::Buy, Side::Sell].map(|side| (product, side)))
        .map(|(product, side)| ChargeRate {
            effective_from: trade_date,
            product,
            side,
            brokerage_ppb: 0,
            stt_ppb: 0,
            exchange_ppb: 0,
            sebi_ppb: 0,
            stamp_ppb: 0,
            gst_ppb: 0,
        })
        .collect::<Vec<_>>();
    Ok(EngineConfig {
        stream_id: spec.stream_id.clone(),
        run_id: RunId::parse(&spec.run_id).context("invalid run_id")?,
        account_id: account,
        starting_cash: Paise(0),
        trade_date,
        instruments: InstrumentCatalog::new(vec![instrument])
            .context("invalid instrument catalog")?,
        risk_policy: risk,
        charge_book: ChargeBook::new(rates).context("invalid charge book")?,
        paper_profile: PaperProfile {
            slippage_ticks: 0,
            consume_displayed_liquidity_only: true,
        },
    })
}

fn catalog_instrument(spec: &RunSpec) -> anyhow::Result<Instrument> {
    let trade_date = parse_date(&spec.trade_date)?;
    let id = InstrumentId::new(&spec.instrument.instrument_id)
        .context("invalid instrument_id in spec")?;
    let tick = TickAssignment {
        tick_paise: spec.instrument.tick_paise,
        reference_close_paise: None,
        reference_close_date: None,
        reference_source: None,
        reference_sha256_hex: None,
        effective_month: None,
        schedule_revision: "dataset-probe-v1".to_owned(),
        schedule_effective_from: None,
        schedule_sha256_hex: None,
        calendar_revision: None,
        calendar_sha256_hex: None,
    };
    Ok(Instrument {
        instrument_id: id,
        instrument_type: InstrumentType::Equity,
        isin: Some(Isin::new(&spec.instrument.isin).context("invalid ISIN in spec")?),
        name: spec.instrument.venue_symbol.clone(),
        underlying_instrument_id: None,
        expiry_date: None,
        strike_price_paise: None,
        option_kind: None,
        listings: vec![Listing {
            venue: parse_venue(&spec.instrument.venue)?,
            segment: Segment::Cash,
            venue_symbol: spec.instrument.venue_symbol.clone(),
            token: None,
            effective_from: trade_date,
            effective_to: None,
            status: ListingStatus::Active,
            settlement_regime: SettlementRegime::Standard,
            z_category: false,
            settlement_group: None,
            terms: vec![trading_core::ListingTerms {
                effective_from: trade_date,
                effective_to: None,
                tick_assignment: tick,
                market_lot: i64::try_from(spec.instrument.market_lot)
                    .context("market_lot outside i64 range")?,
                quantity_increment: i64::try_from(spec.instrument.market_lot)
                    .context("market_lot outside i64 range")?,
            }],
        }],
        corporate_actions: Vec::new(),
    })
}

fn journal_digest(path: &Path) -> anyhow::Result<String> {
    let mut hasher = Sha256::new();
    let mut paths = vec![path.to_path_buf()];
    while let Some(current) = paths.pop() {
        let mut entries = std::fs::read_dir(&current)
            .with_context(|| format!("reading account journal directory {}", current.display()))?
            .collect::<Result<Vec<_>, _>>()
            .context("listing account journal files")?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let child = entry.path();
            let kind = entry.file_type().context("reading journal entry type")?;
            if kind.is_dir() {
                paths.push(child);
            } else if kind.is_file() {
                hasher.update(child.to_string_lossy().as_bytes());
                hasher.update([0]);
                let bytes = std::fs::read(&child).context("reading account journal file")?;
                hasher.update((bytes.len() as u64).to_be_bytes());
                hasher.update(&bytes);
            }
        }
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn run(args: Args) -> anyhow::Result<()> {
    ensure!(args.spec.is_file(), "run spec does not exist");
    let events_path = args.dataset.join("events.jsonl");
    ensure!(events_path.is_file(), "dataset events.jsonl does not exist");
    let spec_bytes = std::fs::read(&args.spec).context("reading run spec")?;
    let spec: RunSpec = serde_json::from_slice(&spec_bytes).context("invalid run spec")?;
    ensure!(
        spec.schema_version == 1,
        "unsupported run spec schema_version"
    );

    let event_bytes = std::fs::read(&events_path).context("reading dataset events")?;
    let dataset_sha256 = sha256_hex(&event_bytes);
    // Fail closed before any engine state is created.
    let proofs = validate_proofs(&args, &dataset_sha256)?;

    if !args.replay {
        std::fs::create_dir(&args.output).context("creating probe output directory")?;
    }
    let journal_path = args.output.join("journal.jsonl");
    ensure!(
        args.replay || !journal_path.exists(),
        "run output identity already exists; use --replay"
    );

    let instrument_id = InstrumentId::new(&spec.instrument.instrument_id)
        .context("invalid instrument_id in spec")?;
    let venue = parse_venue(&spec.instrument.venue)?;
    let instrument = catalog_instrument(&spec)?;
    let config = engine_config(&spec, instrument)?;
    let startup = EventTimes {
        source_time_utc: None,
        received_time_utc: UtcNanos::new(1),
        available_time: LogicalNanos::new(1),
        recorded_time_utc: UtcNanos::new(1),
    };
    let report_path = args.output.join("probe-report.json");
    let replay_evidence: Option<JournalRef> = if args.replay && report_path.exists() {
        let bytes = std::fs::read(&report_path).context("reading prior probe report")?;
        let prior: serde_json::Value =
            serde_json::from_slice(&bytes).context("invalid prior probe report")?;
        match (
            prior["evidence_sequence"].as_u64(),
            prior["evidence_hash"].as_str(),
        ) {
            (Some(sequence), Some(hash_hex)) => Some(JournalRef {
                sequence,
                hash_hex: hash_hex.to_owned(),
            }),
            _ => None,
        }
    } else {
        None
    };
    let mut engine =
        Engine::open(&journal_path, config, startup).context("opening paper engine")?;
    let start_times = EventTimes {
        source_time_utc: None,
        received_time_utc: UtcNanos::new(2),
        available_time: LogicalNanos::new(2),
        recorded_time_utc: UtcNanos::new(2),
    };
    if engine.account_view().is_none() {
        engine
            .set_session_phase(
                SessionPhase::Continuous,
                "dataset-probe-v1",
                start_times.clone(),
            )
            .context("setting continuous session")?;
        engine
            .reconcile(
                ReconcileInput {
                    positions: Some(BTreeMap::new()),
                    active_orders: Some(BTreeSet::new()),
                },
                "dataset-probe-startup",
                start_times.clone(),
            )
            .context("reconciling starting account state")?;
    }

    let mut input_rows = 0_u64;
    let mut quotes_accepted = 0_u64;
    let mut last_evidence: Option<JournalRef> = replay_evidence.clone();
    for (index, line) in BufReader::new(event_bytes.as_slice()).lines().enumerate() {
        let line = line.with_context(|| format!("reading dataset row {}", index + 1))?;
        if line.trim().is_empty() {
            bail!("dataset contains a blank row at {}", index + 1);
        }
        let event: DatasetEvent = serde_json::from_str(&line)
            .with_context(|| format!("invalid dataset row {}", index + 1))?;
        ensure!(
            event.instrument_id == spec.instrument.instrument_id,
            "dataset row {} is for an instrument not in the run spec",
            index + 1
        );
        ensure!(
            event.venue == spec.instrument.venue,
            "dataset row {} is for a venue not in the run spec",
            index + 1
        );
        ensure!(
            matches!(
                event.event_kind.as_str(),
                "quote" | "depth" | "last_trade_observation"
            ),
            "dataset row {} has unsupported event_kind {}",
            index + 1,
            event.event_kind
        );
        let times = times_for(&event)?;
        let quote = quote_for(&event, &instrument_id, venue)
            .with_context(|| format!("invalid quote at dataset row {}", index + 1))?;
        let outcome = engine
            .on_quote(
                format!("dataset:{}", event.venue),
                event_sequence(&event)?,
                quote,
                times,
            )
            .with_context(|| format!("quote rejected at dataset row {}", index + 1))?;
        if outcome != paper_engine::QuoteOutcome::Late {
            quotes_accepted += 1;
            if let Some(record) = engine.records().last() {
                last_evidence = Some(JournalRef {
                    sequence: record.sequence,
                    hash_hex: record.hash.hex(),
                });
            }
        }
        input_rows += 1;
    }
    ensure!(input_rows > 0, "dataset is empty");
    ensure!(quotes_accepted > 0, "no quotes were accepted by the engine");

    if !args.replay {
        engine
            .reconcile(
                ReconcileInput {
                    positions: None,
                    active_orders: None,
                },
                "dataset-probe-final",
                EventTimes {
                    source_time_utc: None,
                    received_time_utc: UtcNanos::new(i64::MAX - 1),
                    available_time: LogicalNanos::new(u64::MAX - 1),
                    recorded_time_utc: UtcNanos::new(i64::MAX - 1),
                },
            )
            .context("final account reconciliation")?;
    }

    let report = ProbeReport {
        schema_version: 1,
        probe: "dataset-execution-probe",
        stream_id: spec.stream_id.clone(),
        dataset_sha256,
        input_rows,
        quotes_accepted,
        journal_records: engine.records().len(),
        journal_sha256: journal_digest(&journal_path)?,
        evidence_sequence: last_evidence.as_ref().map(|reference| reference.sequence),
        evidence_hash: last_evidence.map(|reference| reference.hash_hex),
        verification: format!("{:?}", engine.verification_report()),
        ndc_manifest_sha256: proofs.manifest_sha256,
        ndc_receipt_sha256: proofs.receipt_sha256,
        accepted_dataset_proof_sha256: proofs.dataset_proof_sha256,
        strategy_artifact_sha256: proofs.strategy_artifact_sha256,
        decision_lineage: "ABSENT: this probe constructs no strategy intent or decision",
        probe_notice: "execution-path probe only; no paper service, no fill model and no strategy claim",
    };
    if report_path.exists() {
        let prior_bytes = std::fs::read(&report_path).context("reading existing probe report")?;
        let prior: serde_json::Value =
            serde_json::from_slice(&prior_bytes).context("invalid existing probe report")?;
        for (field, expected) in [
            ("dataset_sha256", serde_json::json!(report.dataset_sha256)),
            ("journal_records", serde_json::json!(report.journal_records)),
            ("journal_sha256", serde_json::json!(report.journal_sha256)),
            ("verification", serde_json::json!(report.verification)),
            (
                "strategy_artifact_sha256",
                serde_json::json!(report.strategy_artifact_sha256),
            ),
        ] {
            if prior[field] != expected {
                bail!(
                    "replay changed {field}: prior={} current={}",
                    prior[field],
                    expected
                );
            }
        }
    }
    let bytes = serde_json::to_vec_pretty(&report).context("serializing probe report")?;
    std::fs::write(&report_path, bytes).context("writing probe report")?;
    eprintln!(
        "dataset_execution_probe rows={rows} quotes={quotes} records={records}",
        rows = report.input_rows,
        quotes = report.quotes_accepted,
        records = report.journal_records
    );
    Ok(())
}

fn main() -> anyhow::Result<()> {
    run(Args::parse())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    struct Fixture {
        _root: tempfile::TempDir,
        args: Args,
    }

    fn fixture() -> Fixture {
        let root = tempfile::tempdir().expect("temp dir");
        let path = |name: &str| root.path().join(name);
        let manifest_template = format!(
            r#"{{"schema_version":1,"contract_version":"ndc-v2","release_id":"REL-1","dataset_id":"DS-1","dataset_sha256":"{DIGEST}","verification":"VERIFIED","receipt_sha256":"PENDING"}}"#
        );
        let receipt_template = format!(
            r#"{{"schema_version":1,"receipt_id":"RCP-1","manifest_sha256":"PENDING","dataset_sha256":"{DIGEST}","verdict":"VERIFIED","rights":"ADMITTED"}}"#
        );
        let manifest_bytes = manifest_template.replace(
            "PENDING",
            &digest_without(
                receipt_template.as_bytes(),
                "manifest_sha256",
                "NDC receipt",
            )
            .expect("receipt binding"),
        );
        let receipt_bytes = receipt_template.replace(
            "PENDING",
            &digest_without(
                manifest_template.as_bytes(),
                "receipt_sha256",
                "NDC manifest",
            )
            .expect("manifest binding"),
        );
        let proof = format!(
            r#"{{"schema_version":1,"dataset_id":"DS-1","dataset_sha256":"{DIGEST}","decision":"ACCEPTED","strategy_artifact_sha256":"__ARTIFACT__","verified_by":"owner"}}"#
        );
        let artifact = r#"{"schema_version":1,"candidate_id":"strategy-1","status":"validated"}"#;
        let proof_bytes = proof.replace("__ARTIFACT__", &sha256_hex(artifact.as_bytes()));
        std::fs::write(path("manifest.json"), manifest_bytes).expect("write manifest");
        std::fs::write(path("receipt.json"), receipt_bytes).expect("write receipt");
        std::fs::write(path("proof.json"), proof_bytes).expect("write proof");
        std::fs::write(path("artifact.json"), artifact).expect("write artifact");
        let args = Args {
            dataset: path("dataset"),
            spec: path("spec.json"),
            output: path("out"),
            ndc_manifest: path("manifest.json"),
            ndc_receipt: path("receipt.json"),
            dataset_proof: path("proof.json"),
            strategy_artifact: path("artifact.json"),
            replay: false,
        };
        Fixture { _root: root, args }
    }

    #[test]
    fn complete_proof_bundle_is_accepted() {
        let fixture = fixture();
        let proofs = validate_proofs(&fixture.args, DIGEST).expect("valid proofs");
        assert_eq!(
            proofs.strategy_artifact_sha256,
            sha256_hex(artifact_bytes(&fixture.args).as_slice()),
            "the real artifact digest is reported"
        );
    }

    fn artifact_bytes(args: &Args) -> Vec<u8> {
        std::fs::read(&args.strategy_artifact).expect("artifact bytes")
    }

    #[test]
    fn probe_rejects_missing_ndc_manifest() {
        let fixture = fixture();
        std::fs::remove_file(&fixture.args.ndc_manifest).expect("remove manifest");
        let error = validate_proofs(&fixture.args, DIGEST).expect_err("must refuse");
        assert!(
            error.to_string().contains("NDC manifest is missing"),
            "the missing manifest is named: {error}"
        );
    }

    #[test]
    fn probe_rejects_missing_ndc_receipt() {
        let fixture = fixture();
        std::fs::remove_file(&fixture.args.ndc_receipt).expect("remove receipt");
        let error = validate_proofs(&fixture.args, DIGEST).expect_err("must refuse");
        assert!(
            error.to_string().contains("NDC receipt is missing"),
            "the missing receipt is named: {error}"
        );
    }

    #[test]
    fn probe_rejects_missing_strategy_artifact() {
        let fixture = fixture();
        std::fs::remove_file(&fixture.args.strategy_artifact).expect("remove artifact");
        let error = validate_proofs(&fixture.args, DIGEST).expect_err("must refuse");
        assert!(
            error.to_string().contains("strategy artifact is missing"),
            "the missing artifact is named: {error}"
        );
    }

    #[test]
    fn probe_rejects_empty_strategy_artifact_digest() {
        let fixture = fixture();
        std::fs::write(&fixture.args.strategy_artifact, b"").expect("empty artifact");
        let error = validate_proofs(&fixture.args, DIGEST).expect_err("must refuse");
        assert!(
            error.to_string().contains("strategy artifact is empty"),
            "an empty artifact has no usable digest: {error}"
        );
    }

    #[test]
    fn probe_rejects_unbound_dataset_digest() {
        let fixture = fixture();
        let other = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
        let error = validate_proofs(&fixture.args, other).expect_err("must refuse");
        assert!(
            error.to_string().contains("dataset digest is not bound"),
            "dataset digest mismatch is named: {error}"
        );
    }
}
