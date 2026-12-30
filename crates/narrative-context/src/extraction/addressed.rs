use super::{
    Error, EvidenceAddress, Packet, ProposedCandidate, build_artifact, hash, materialize, span,
};
use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_project::extraction::{
    AddressedReply, FormatVersion, RecordRejection, RejectedRecord, SceneArtifact,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::collections::HashSet;
use uuid::Uuid;

const MAX_RECORDS: usize = 64;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    schema_version: FormatVersion<2>,
    #[serde(borrow)]
    candidates: Vec<&'a RawValue>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Address {
    block: usize,
    start: usize,
    end: usize,
}

impl EvidenceAddress for Address {
    fn locate<'a>(&self, packet: &'a Packet) -> Option<(SourceRef, &'a str)> {
        let block = packet.request.blocks.get(self.block.checked_sub(1)?)?;
        span(
            block,
            ByteRange {
                start: self.start,
                end: self.end,
            },
        )
    }
}

pub(super) fn build(packet: &Packet, key: ContentHash, raw: &str) -> Result<SceneArtifact, Error> {
    let Envelope {
        schema_version: FormatVersion,
        candidates,
    } = serde_json::from_str(raw)?;
    if candidates.len() > MAX_RECORDS {
        return Err(Error::TooManyRecords(MAX_RECORDS));
    }
    let run = Uuid::new_v4();
    let mut admitted = Vec::new();
    let mut rejected = Vec::new();
    let mut retained = HashSet::new();
    for (index, record) in candidates.into_iter().enumerate() {
        let reason = match serde_json::from_str::<ProposedCandidate<Address>>(record.get()) {
            Ok(proposal) => {
                let fingerprint = hash(&proposal)?;
                if retained.contains(&fingerprint) {
                    RecordRejection::Duplicate
                } else if let Some(candidate) = materialize(packet, run, proposal) {
                    retained.insert(fingerprint);
                    admitted.push(candidate);
                    continue;
                } else {
                    RecordRejection::InvalidEvidence
                }
            }
            Err(_) => RecordRejection::InvalidSchema,
        };
        rejected.push(RejectedRecord {
            record: index + 1,
            reason,
        });
    }
    build_artifact(
        packet,
        key,
        run,
        admitted,
        Some(AddressedReply {
            raw_json: raw.into(),
            rejected,
        }),
    )
}
