//! Strongly-typed static asset loaders for D2R Trade Scan.
//! Uses `IndexMap` everywhere to preserve deterministic insertion order matching Python dicts.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DataError {
    #[error("I/O error reading {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("JSON parse error in {path}: {source}")]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("CSV parse error in {path}: {source}")]
    Csv {
        path: String,
        #[source]
        source: csv::Error,
    },
    #[error("Unsupported schema version {found} in {path}")]
    Schema { path: String, found: u32 },
}

pub type Result<T> = std::result::Result<T, DataError>;

pub mod d2data_audit;
pub mod item_rolls;

// ---------------- items.csv ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemCsvRow {
    pub kind: String,
    pub ko: String,
    pub en: String,
    #[serde(default)]
    pub aliases: String,
    #[serde(default)]
    pub tier: String,
}

impl ItemCsvRow {
    pub fn alias_list(&self) -> Vec<String> {
        self.aliases
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    }
}

pub fn load_items_csv(path: impl AsRef<Path>) -> Result<Vec<ItemCsvRow>> {
    let p = path.as_ref();
    let content = fs::read_to_string(p).map_err(|source| DataError::Io {
        path: p.display().to_string(),
        source,
    })?;
    let trimmed = content.strip_prefix('\u{feff}').unwrap_or(&content);
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_reader(trimmed.as_bytes());
    let mut rows = Vec::new();
    for rec in rdr.deserialize() {
        let row: ItemCsvRow = rec.map_err(|source| DataError::Csv {
            path: p.display().to_string(),
            source,
        })?;
        rows.push(row);
    }
    Ok(rows)
}

// ---------------- game_dictionary.json ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameModSpec(
    pub String, // key
    pub i32,    // low
    pub i32,    // high
    pub String, // ko template
    pub String, // en template
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameBaseEntry(
    pub String,      // kind ("base")
    pub String,      // ko
    pub String,      // en
    pub Vec<String>, // aliases
    pub String,      // tier
    pub Vec<String>, // item types
    pub i32,         // max sockets or level flag
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameNamedEntry(
    pub String,           // kind ("unique" | "set" | "runeword")
    pub String,           // ko
    pub String,           // en
    pub Vec<String>,      // aliases
    pub String,           // base code ("" for runeword)
    pub i32,              // level
    pub Vec<String>,      // runes
    pub Vec<GameModSpec>, // mods
    pub Vec<String>,      // extra keys
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameAffixEntry(
    pub String,      // ko
    pub String,      // en
    pub Vec<String>, // include item types
    pub Vec<String>, // exclude item types
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameDictionaryLayer {
    pub affixes: IndexMap<String, Vec<GameAffixEntry>>,
    pub bases: IndexMap<String, GameBaseEntry>,
    pub named: Vec<GameNamedEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameDictionaryFile {
    pub schema: u32,
    pub formats: IndexMap<String, Vec<String>>,
    pub level_template: Vec<String>,
    pub sockets_template: Vec<String>,
    pub source_manifest_sha256: String,
    pub layers: IndexMap<String, GameDictionaryLayer>,
    /// Magic-affix, automod and staff-mod roll ranges (see `item_rolls`); empty in older files.
    #[serde(default)]
    pub rolls: item_rolls::ItemRolls,
}

pub fn load_game_dictionary(path: impl AsRef<Path>) -> Result<GameDictionaryFile> {
    let p = path.as_ref();
    let text = fs::read_to_string(p).map_err(|source| DataError::Io {
        path: p.display().to_string(),
        source,
    })?;
    let parsed: GameDictionaryFile = serde_json::from_str(&text).map_err(|source| DataError::Json {
        path: p.display().to_string(),
        source,
    })?;
    if parsed.schema != 1 {
        return Err(DataError::Schema {
            path: p.display().to_string(),
            found: parsed.schema,
        });
    }
    Ok(parsed)
}

// ---------------- roll_templates.json ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollTemplateMod(
    pub String, // key
    pub String, // mode ("scalar" | "flag" | "pair" | ...)
    pub i32,    // low
    pub i32,    // high
    pub String, // ko template
    pub String, // en template
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollTemplateRecord {
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub level: i32,
    #[serde(default)]
    pub season: Vec<Option<i32>>,
    #[serde(default)]
    pub conditional: Vec<String>,
    #[serde(default)]
    pub mods: Vec<RollTemplateMod>,
    #[serde(default)]
    pub runes: i32,
    #[serde(default)]
    pub allowed: IndexMap<String, String>,
    #[serde(default)]
    pub rune_mods: IndexMap<String, Vec<RollTemplateMod>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollTemplatesFile {
    pub schema: u32,
    pub build: String,
    pub license_scope: String,
    pub layers: IndexMap<String, IndexMap<String, IndexMap<String, RollTemplateRecord>>>,
}

pub fn load_roll_templates(path: impl AsRef<Path>) -> Result<RollTemplatesFile> {
    let p = path.as_ref();
    let text = fs::read_to_string(p).map_err(|source| DataError::Io {
        path: p.display().to_string(),
        source,
    })?;
    let parsed: RollTemplatesFile = serde_json::from_str(&text).map_err(|source| DataError::Json {
        path: p.display().to_string(),
        source,
    })?;
    Ok(parsed)
}

// ---------------- tooltip_grammar.json ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TooltipGrammarEntry(pub String, pub Vec<String>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TooltipGrammarFile {
    pub schema: u32,
    pub source_manifest_sha256: String,
    pub templates: Vec<TooltipGrammarEntry>,
}

pub fn load_tooltip_grammar(path: impl AsRef<Path>) -> Result<TooltipGrammarFile> {
    let p = path.as_ref();
    let text = fs::read_to_string(p).map_err(|source| DataError::Io {
        path: p.display().to_string(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|source| DataError::Json {
        path: p.display().to_string(),
        source,
    })
}

// ---------------- tooltips.json ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TooltipSpec(
    pub String, // label
    pub String, // priority ("MUST" | "SHOULD" | ...)
    pub String, // help text
);

pub fn load_tooltips(path: impl AsRef<Path>) -> Result<IndexMap<String, TooltipSpec>> {
    let p = path.as_ref();
    let text = fs::read_to_string(p).map_err(|source| DataError::Io {
        path: p.display().to_string(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|source| DataError::Json {
        path: p.display().to_string(),
        source,
    })
}

// ---------------- Unified DataBundle ----------------

#[derive(Debug, Clone)]
pub struct DataBundle {
    pub items_csv: Vec<ItemCsvRow>,
    pub game_dictionary: GameDictionaryFile,
    pub roll_templates: RollTemplatesFile,
    pub tooltip_grammar: TooltipGrammarFile,
    pub tooltips: IndexMap<String, TooltipSpec>,
}

impl DataBundle {
    pub fn load_from_dir(dir: impl AsRef<Path>) -> Result<Self> {
        let d = dir.as_ref();
        Ok(Self {
            items_csv: load_items_csv(d.join("items.csv"))?,
            game_dictionary: load_game_dictionary(d.join("game_dictionary.json"))?,
            roll_templates: load_roll_templates(d.join("roll_templates.json"))?,
            tooltip_grammar: load_tooltip_grammar(d.join("tooltip_grammar.json"))?,
            tooltips: load_tooltips(d.join("tooltips.json"))?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn workspace_data_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("data")
    }

    #[test]
    fn loads_all_v15_static_assets_losslessly() {
        let bundle = DataBundle::load_from_dir(workspace_data_dir()).expect("load all data assets");
        assert!(bundle.items_csv.len() >= 110);
        assert_eq!(bundle.game_dictionary.schema, 1);
        assert!(bundle.game_dictionary.layers.contains_key("base"));
        assert!(bundle.game_dictionary.layers.contains_key("rotw"));
        let rotw = &bundle.game_dictionary.layers["rotw"];
        assert_eq!(rotw.bases.len(), 554);
        assert_eq!(rotw.named.len(), 649);
        assert_eq!(bundle.roll_templates.layers["rotw"].len(), 641);
        assert_eq!(bundle.tooltip_grammar.templates.len(), 353);
        assert_eq!(bundle.tooltips.len(), 110);
    }
}
