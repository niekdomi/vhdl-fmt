// `config::FormatConfig` and friends are part of the public API: keep the
// established names.
#![expect(clippy::module_name_repetitions, reason = "public API names")]

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FormatConfig {
    pub line_length: usize,
    pub indentation: IndentConfig,
    pub casing: CasingConfig,
}

impl Default for FormatConfig {
    fn default() -> Self {
        Self {
            line_length: 100,
            indentation: IndentConfig::default(),
            casing: CasingConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IndentConfig {
    pub size: usize,
}

impl Default for IndentConfig {
    fn default() -> Self {
        Self { size: 4 }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CasingConfig {
    pub keywords: CasingMode,
    pub identifiers: CasingMode,
    /// Casing of constant names; `None` follows `identifiers`.  Applies to
    /// names declared with `constant` in the same file, wherever they occur.
    pub constants: Option<CasingMode>,
}

impl Default for CasingConfig {
    fn default() -> Self {
        Self {
            keywords: CasingMode::Preserve,
            identifiers: CasingMode::Preserve,
            constants: None,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CasingMode {
    #[default]
    Preserve,
    LowerCase,
    UpperCase,
}

impl CasingMode {
    #[must_use]
    pub fn apply(&self, s: &str) -> String {
        match self {
            Self::Preserve => s.to_string(),
            Self::LowerCase => s.to_lowercase(),
            Self::UpperCase => s.to_uppercase(),
        }
    }
}
