#![cfg(test)]

use vhdl_fmt::config::{CasingMode, FormatConfig};
use vhdl_lang::VHDLStandard;

fn fmt_with_config(input: &str, config: &FormatConfig) -> String {
    vhdl_fmt::format_source(input, config, VHDLStandard::VHDL2008)
        .unwrap_or_else(|e| panic!("parse failed: {e}"))
}

fn assert_format_config(input: &str, expected: &str, config: &FormatConfig) {
    let result = fmt_with_config(input, config);
    // Formatted files end with a newline; expectations are written without.
    let expected = format!("{expected}\n");
    if result != expected {
        eprintln!(
            r"
ASSERT_FORMAT_CONFIG FAILED

--- input ---
{input}

--- expected ---
{expected}

--- got ---
{result}

--- config ---
{config:?}
"
        );
        panic!("ASSERT_FORMAT_CONFIG FAILED");
    }
    assert_eq!(fmt_with_config(&result, config), result, "formatting is not idempotent");
}

#[test]
fn line_length_wrapping() {
    let config = FormatConfig {
        line_length: 50,
        ..Default::default()
    };

    let input = r"architecture rtl of e is begin u : entity work.long_component_name generic map(param1 => value1, param2 => value2) port map(a => b, c => d); end rtl;";
    let expected = r"architecture rtl of e is
begin
    u: entity work.long_component_name
        generic map (
            param1 => value1,
            param2 => value2
        )
        port map (
            a => b,
            c => d
        );
end architecture rtl;";

    assert_format_config(input, expected, &config);
}

#[test]
fn indentation_size() {
    let mut config = FormatConfig::default();
    config.indentation.size = 2;

    let input = r"architecture rtl of e is begin process begin if cond then v := 1; end if; end process; end rtl;";
    let expected = r"architecture rtl of e is
begin
  process
  begin
    if cond then
      v := 1;
    end if;
  end process;
end architecture rtl;";

    assert_format_config(input, expected, &config);
}

#[test]
fn casing_keywords_uppercase() {
    let mut config = FormatConfig::default();
    config.casing.keywords = CasingMode::UpperCase;

    let input = r"architecture rtl of e is begin process begin if cond then v := 1; end if; end process; end rtl;";
    let expected = r"ARCHITECTURE rtl OF e IS
BEGIN
    PROCESS
    BEGIN
        IF cond THEN
            v := 1;
        END IF;
    END PROCESS;
END ARCHITECTURE rtl;";

    assert_format_config(input, expected, &config);
}

#[test]
fn casing_keywords_lowercase() {
    let mut config = FormatConfig::default();
    config.casing.keywords = CasingMode::LowerCase;

    let input = "ENTITY e IS END ENTITY e;";
    let expected = "entity e is\nend entity e;";

    assert_format_config(input, expected, &config);
}

#[test]
fn casing_keywords_preserve_keeps_each_spelling() {
    // The default: every keyword is written as in the source.
    let input = r"Library IEEE;
USE IEEE.std_logic_1164.ALL;
ARCHITECTURE rtl OF e IS BEGIN
Process (clk) begin IF clk = '1' then v <= x AND y; End If; END PROCESS;
end ARCHITECTURE rtl;";
    let expected = r"Library IEEE;
USE IEEE.std_logic_1164.ALL;
ARCHITECTURE rtl OF e IS
BEGIN
    Process(clk)
    begin
        IF clk = '1' then
            v <= x AND y;
        End If;
    END PROCESS;
end ARCHITECTURE rtl;";

    assert_format_config(input, expected, &FormatConfig::default());
}

#[test]
fn casing_keywords_preserve_styles_added_keywords() {
    // Keywords the formatter adds follow the keyword in front of them.
    assert_format_config(
        "ENTITY a IS END;",
        "ENTITY a IS\nEND ENTITY a;",
        &FormatConfig::default(),
    );
    assert_format_config(
        "Entity b Is End;",
        "Entity b Is\nEnd Entity b;",
        &FormatConfig::default(),
    );
}

#[test]
fn casing_keywords_preserve_keeps_spelling_around_dropped_keywords() {
    // `signal` is implicit in a port and dropped; the keywords after it
    // still keep their own spelling.
    let input = "ENTITY e IS PORT (SIGNAL a : IN bit; b : out bit); end ENTITY;";
    let expected = r"ENTITY e IS
    PORT (
        a : IN  bit;
        b : out bit
    );
end ENTITY e;";

    assert_format_config(input, expected, &FormatConfig::default());
}

#[test]
fn casing_identifiers_lowercase() {
    let mut config = FormatConfig::default();
    config.casing.identifiers = CasingMode::LowerCase;

    let input = r"architecture RTL of E is signal CLK : std_logic; begin end RTL;";
    let expected = r"architecture rtl of e is
    signal clk : std_logic;
begin
end architecture rtl;";

    assert_format_config(input, expected, &config);
}

#[test]
fn casing_identifiers_uppercase() {
    let mut config = FormatConfig::default();
    config.casing.identifiers = CasingMode::UpperCase;

    let input = r"package p is constant my_const : integer := 42; end p;";
    let expected = r"package P is
    constant MY_CONST : INTEGER := 42;
end package P;";

    assert_format_config(input, expected, &config);
}

#[test]
fn combined_config() {
    let mut config = FormatConfig {
        line_length: 60,
        ..Default::default()
    };
    config.indentation.size = 2;
    config.casing.keywords = CasingMode::UpperCase;
    config.casing.identifiers = CasingMode::LowerCase;

    let input = r"architecture RTL of E is signal CLK : std_logic; begin PROCESS begin if COND then CLK <= '1'; end if; end PROCESS; end RTL;";
    let expected = r"ARCHITECTURE rtl OF e IS
  SIGNAL clk : std_logic;
BEGIN
  PROCESS
  BEGIN
    IF cond THEN
      clk <= '1';
    END IF;
  END PROCESS;
END ARCHITECTURE rtl;";

    assert_format_config(input, expected, &config);
}

#[test]
fn casing_constants() {
    let mut config = FormatConfig::default();
    config.casing.identifiers = CasingMode::LowerCase;
    config.casing.constants = Some(CasingMode::UpperCase);

    let input = r"package P is
constant Max_Val, Min_Val : Integer := 8;
signal S : Integer := Max_Val;
end P;";
    let expected = r"package p is
    constant MAX_VAL, MIN_VAL : integer := 8;
    signal s                  : integer := MAX_VAL;
end package p;";

    assert_format_config(input, expected, &config);
}

#[test]
fn casing_constants_follows_identifiers_by_default() {
    let mut config = FormatConfig::default();
    config.casing.identifiers = CasingMode::LowerCase;

    let input = r"package P is
constant Max_Val : Integer := 8;
end P;";
    let expected = r"package p is
    constant max_val : integer := 8;
end package p;";

    assert_format_config(input, expected, &config);
}

#[test]
fn attribute_names_use_identifier_casing() {
    let mut config = FormatConfig::default();
    config.casing.keywords = CasingMode::UpperCase;
    config.casing.identifiers = CasingMode::LowerCase;

    let input = r"package P is
constant N : Integer := V'Length + V'Range'High;
end P;";
    let expected = r"PACKAGE p IS
    CONSTANT n : integer := v'length + v'RANGE'high;
END PACKAGE p;";

    assert_format_config(input, expected, &config);
}

#[test]
fn unknown_config_keys_are_rejected() {
    let parse = toml::from_str::<FormatConfig>;
    let err = parse("line_lenght = 40").unwrap_err();
    assert!(err.to_string().contains("line_lenght"));
    let err = parse("[casing]\nkeyword = \"upper_case\"").unwrap_err();
    assert!(err.to_string().contains("keyword"));
    assert_eq!(parse("line_length = 40").map(|c| c.line_length), Ok(40));
}
