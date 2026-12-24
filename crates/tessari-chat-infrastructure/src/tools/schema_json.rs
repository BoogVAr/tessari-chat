//! Tool parameter schema serialization preserving the exact `properties` key order
//! declared by dsh (`file_path` before `content`, `description` before `command`),
//! independent of whether `serde_json` has `preserve_order` enabled.

use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Deserialize, Serialize};
use std::fmt;

/// JSON object member list kept in source order.
struct Members(Vec<(String, serde_json::Value)>);

impl<'de> Deserialize<'de> for Members {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct MembersVisitor;
        impl<'de> Visitor<'de> for MembersVisitor {
            type Value = Members;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Members, M::Error> {
                let mut items = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    items.push((key, map.next_value()?));
                }
                Ok(Members(items))
            }
        }
        deserializer.deserialize_map(MembersVisitor)
    }
}

impl Serialize for Members {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

struct MembersRef<'a>(&'a [(String, serde_json::Value)]);

impl Serialize for MembersRef<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (k, v) in self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

/// Tool parameters object serialized without alphabetizing its `properties` keys.
#[derive(Default)]
pub struct ToolSchemaParams {
    properties: Vec<(String, serde_json::Value)>,
    required: Option<Vec<String>>,
}

impl<'de> Deserialize<'de> for ToolSchemaParams {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct SchemaVisitor;
        impl<'de> Visitor<'de> for SchemaVisitor {
            type Value = ToolSchemaParams;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a tool parameters schema object")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<ToolSchemaParams, M::Error> {
                let mut properties: Option<Vec<(String, serde_json::Value)>> = None;
                let mut required: Option<Vec<String>> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "properties" => properties = Some(map.next_value::<Members>()?.0),
                        "required" => required = Some(map.next_value()?),
                        _ => {
                            let _: IgnoredAny = map.next_value()?;
                        }
                    }
                }
                Ok(ToolSchemaParams {
                    properties: properties.unwrap_or_default(),
                    required,
                })
            }
        }
        deserializer.deserialize_map(SchemaVisitor)
    }
}

impl Serialize for ToolSchemaParams {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut st = serializer.serialize_struct("ToolSchemaParams", 3)?;
        st.serialize_field("type", "object")?;
        st.serialize_field("properties", &MembersRef(&self.properties))?;
        if let Some(req) = &self.required {
            st.serialize_field("required", req)?;
        }
        st.end()
    }
}
