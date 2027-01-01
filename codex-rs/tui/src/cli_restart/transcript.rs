use super::Find;
use super::ReadingPosition;
use super::Transcript;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Record<Position, Search> {
    #[serde(default)]
    version: u32,
    detailed: bool,
    position: Position,
    search: Search,
}

impl Serialize for Transcript {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(unreadable) = &self.unreadable {
            return unreadable.serialize(serializer);
        }
        Record {
            version: VERSION,
            detailed: self.detailed,
            position: &self.position,
            search: &self.search,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Transcript {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = serde_json::Value::deserialize(deserializer)?;
        match Record::<Option<ReadingPosition>, Option<Find>>::deserialize(&data) {
            Ok(record) if record.version <= VERSION => Ok(Self {
                detailed: record.detailed,
                position: record.position,
                search: record.search,
                unreadable: None,
            }),
            _ => Ok(Self {
                unreadable: Some(data),
                ..Self::default()
            }),
        }
    }
}
