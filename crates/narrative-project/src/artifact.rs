use narrative_core::ContentHash;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct FormatVersion<const VERSION: u32>;

impl<const VERSION: u32> TryFrom<u32> for FormatVersion<VERSION> {
    type Error = String;

    fn try_from(found: u32) -> Result<Self, Self::Error> {
        if found == VERSION {
            Ok(Self)
        } else {
            Err(format!("expected schema version {VERSION}, found {found}"))
        }
    }
}

impl<const VERSION: u32> From<FormatVersion<VERSION>> for u32 {
    fn from(_: FormatVersion<VERSION>) -> Self {
        VERSION
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRef {
    pub id: Uuid,
    pub sha256: ContentHash,
}
