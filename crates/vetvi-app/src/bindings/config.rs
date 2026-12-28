//! The on-disk format is stricter than an untyped JSON object. Repeating
//! "workspace", for example, must not silently drop earlier customizations.
use serde::Deserialize;
use serde::de::{Error, MapAccess, Visitor, value::MapAccessDeserializer};
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Config {
    pub version: u32,
    #[serde(deserialize_with = "object")]
    pub hints: Hints,
    #[serde(deserialize_with = "unique")]
    pub keys: BTreeMap<String, Group>,
}

pub(super) fn parse(text: &str) -> serde_json::Result<Config> {
    let mut json = serde_json::Deserializer::from_str(text.trim_start_matches('\u{feff}'));
    let config = object(&mut json)?;
    json.end()?;
    Ok(config)
}

// A derived struct also accepts a positional array. Reject [] instead of
// treating a malformed config or hints block as a request to reset defaults.
fn object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(de: D) -> Result<T, D::Error> {
    struct Fields<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Fields<T> {
        type Value = T;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a JSON object")
        }
        fn visit_map<A: MapAccess<'de>>(self, input: A) -> Result<T, A::Error> {
            T::deserialize(MapAccessDeserializer::new(input))
        }
    }
    de.deserialize_map(Fields(PhantomData))
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            hints: Hints::default(),
            keys: BTreeMap::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Hints {
    pub enabled: bool,
    pub delay_ms: u64,
}

impl Default for Hints {
    fn default() -> Self {
        Self {
            enabled: true,
            delay_ms: 450,
        }
    }
}

#[derive(Deserialize)]
#[serde(transparent)]
pub(super) struct Group(
    #[serde(deserialize_with = "unique")] pub BTreeMap<String, serde_json::Value>,
);

fn unique<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    struct Object<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
        type Value = BTreeMap<String, T>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a shortcut object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
            let mut entries = BTreeMap::new();
            while let Some(name) = input.next_key::<String>()? {
                if entries.contains_key(&name) {
                    return Err(A::Error::custom(format!("Duplicate key {name:?}")));
                }
                entries.insert(name, input.next_value()?);
            }
            Ok(entries)
        }
    }

    deserializer.deserialize_map(Object(PhantomData))
}
