#![cfg(test)]

//! Minimal reproductions of formatter bugs found by formatting the files in
//! `VHDL/` (see `examples/corpus_check.rs`).  `assert_format` also checks
//! that the output formats to itself.

mod common;
use common::{assert_format, fmt};

/// A comment in front of `end if` used to be dropped.
#[test]
fn comment_before_end_if_is_kept() {
    assert_format(
        r"architecture a of e is
begin
process begin
if x then
y <= '1';
-- before end if
end if;
end process;
end a;",
        r"architecture a of e is
begin
    process
    begin
        if x then
            y <= '1';
            -- before end if
        end if;
    end process;
end architecture a;",
    );
}

/// A comment after `:=` in an aligned group used to move to the end of the file.
#[test]
fn comment_after_default_operator() {
    assert_format(
        r"package p is
constant a : integer := -- why
5;
constant bb : integer := 6;
end p;",
        r"package p is
    constant a  : integer := -- why
        5;
    constant bb : integer := 6;
end package p;",
    );
}

/// Literals are printed as written (`10.0` used to become `10`).
#[test]
fn literals_keep_their_spelling() {
    assert_format(
        r#"package p is
constant a : real := 10.0;
constant b : std_logic_vector := X"0F";
constant c : integer := 16#FF#;
constant d : integer := 1_000;
end p;"#,
        r#"package p is
    constant a : real             := 10.0;
    constant b : std_logic_vector := X"0F";
    constant c : integer          := 16#FF#;
    constant d : integer          := 1_000;
end package p;"#,
    );
}

#[test]
fn impure_function_keeps_impure() {
    assert_format(
        r"package p is
impure function f return integer;
end p;",
        r"package p is
    impure function f return integer;
end package p;",
    );
}

#[test]
fn matching_selected_assignment() {
    assert_format(
        r#"architecture a of e is
begin
with sel select? y <= a when "1-", b when others;
end a;"#,
        r#"architecture a of e is
begin
    with sel select? y <=
        a when "1-",
        b when others;
end architecture a;"#,
    );
}

#[test]
fn end_postponed_process() {
    assert_format(
        r"architecture a of e is
begin
p : postponed process begin wait; end postponed process p;
end a;",
        r"architecture a of e is
begin
    p: postponed process
    begin
        wait;
    end postponed process p;
end architecture a;",
    );
}

/// The context clause of a package instantiation used to be dropped.
#[test]
fn package_instantiation_keeps_context_clause() {
    assert_format(
        r"library ieee;
use ieee.std_logic_1164.all;
package p is new work.g generic map (n => 4);",
        r"library ieee;
use ieee.std_logic_1164.all;
package p is new work.g generic map (n => 4);",
    );
}

/// Each binding aspect used to get its own `;`.
#[test]
fn binding_indication_single_semicolon() {
    assert_format(
        r"architecture a of e is
for all : c use entity work.d(rtl) generic map (n => 1) port map (x => y);
begin
end a;",
        r"architecture a of e is
    for all: c
        use entity work.d(rtl)
            generic map (n => 1)
            port map (x => y);
begin
end architecture a;",
    );
}

#[test]
fn carriage_return_line_endings() {
    assert_format(
        "entity e is\r  port (a : in bit);\rend e;\r",
        r"entity e is
    port (
        a : in bit
    );
end entity e;",
    );
}

#[test]
fn open_constraint() {
    assert_format(
        r"package p is
subtype t is bv(open)(1 downto 0);
end p;",
        r"package p is
    subtype t is bv(open)(1 downto 0);
end package p;",
    );
}

#[test]
fn extended_identifier_keeps_escape() {
    assert_format(
        r"package p is
signal \My\\Sig\ : bit;
end p;",
        r"package p is
    signal \My\\Sig\ : bit;
end package p;",
    );
}

/// The comment must not swallow the `) return ...` after it.
#[test]
fn comment_before_closing_paren_of_parameters() {
    assert_format(
        r"package p is
function f(a : integer -- the a
) return integer;
end p;",
        r"package p is
    function f (
        a : integer -- the a
    ) return integer;
end package p;",
    );
}

#[test]
fn bus_signal_kind() {
    assert_format(
        r"entity e is
port (q : out resolved_byte bus);
end e;",
        r"entity e is
    port (
        q : out resolved_byte bus
    );
end entity e;",
    );
}

/// `vhdl_lang` splits it into one specification per name.
#[test]
fn attribute_specification_with_several_names() {
    assert_format(
        r"architecture a of e is
attribute d of c1, c2 : signal is 100 ps;
begin
end a;",
        r"architecture a of e is
    attribute d of c1, c2: signal is 100 ps;
begin
end architecture a;",
    );
}

#[test]
fn comments_around_case_choices() {
    assert_format(
        r#"architecture a of e is
begin
process begin
case s is
-- first
when "00" => x <= '1';
when "01" | -- after bar
"10" -- before bar
| "11" => x <= '0';
-- last
when others => null;
end case;
end process;
end a;"#,
        r#"architecture a of e is
begin
    process
    begin
        case s is
            -- first
            when "00" => x <= '1';
            when "01" | -- after bar
                 "10" | -- before bar
                 "11" =>
                x <= '0';
            -- last
            when others => null;
        end case;
    end process;
end architecture a;"#,
    );
}

#[test]
fn long_choice_list_breaks() {
    assert_format(
        r"architecture a of e is
begin
process begin
case s is
when csr_pmpaddr0_c | csr_pmpaddr1_c | csr_pmpaddr2_c | csr_pmpaddr3_c | csr_pmpaddr4_c => x <= '1';
when others => null;
end case;
end process;
end a;",
        r"architecture a of e is
begin
    process
    begin
        case s is
            when csr_pmpaddr0_c |
                 csr_pmpaddr1_c |
                 csr_pmpaddr2_c |
                 csr_pmpaddr3_c |
                 csr_pmpaddr4_c =>
                x <= '1';
            when others => null;
        end case;
    end process;
end architecture a;",
    );
}

/// `vhdl_lang` never reads a `/* */` comment as trailing.
#[test]
fn block_comment_after_label() {
    assert_format(
        r"architecture a of e is
begin
u : /* configuration */ c port map (a => b);
end a;",
        r"architecture a of e is
begin
    /* configuration */
    u: component c
        port map (a => b);
end architecture a;",
    );
}

#[test]
fn comments_between_operands() {
    assert_format(
        r"architecture a of e is
begin
process begin
if a or -- after op
b -- after operand
or
-- own line
c then
null;
end if;
end process;
end a;",
        r"architecture a of e is
begin
    process
    begin
        if a or -- after op
           b or -- after operand
           -- own line
           c
        then
            null;
        end if;
    end process;
end architecture a;",
    );
}

#[test]
fn comment_after_assignment_operator() {
    assert_format(
        r"architecture a of e is
begin
x <=
-- before value
y when c else z;
end a;",
        r"architecture a of e is
begin
    x <=
        -- before value
        y when c else z;
end architecture a;",
    );
}

#[test]
fn comments_before_port_map_and_its_paren() {
    assert_format(
        r"architecture a of e is
begin
u : c
-- before map
port map
-- before paren
(a => b, c => d);
end a;",
        r"architecture a of e is
begin
    u: component c
        -- before map
        port map (
            -- before paren
            a => b,
            c => d
        );
end architecture a;",
    );
}

#[test]
fn comment_after_type_is() {
    assert_format(
        r"package p is
type t is -- comment
range 0 to 7;
end p;",
        r"package p is
    type t is -- comment
        range 0 to 7;
end package p;",
    );
}

#[test]
fn comment_after_select() {
    assert_format(
        r"architecture a of e is
begin
with s select -- comment
y <= a when '0', b when others;
end a;",
        r"architecture a of e is
begin
    with s select y <= -- comment
        a when '0',
        b when others;
end architecture a;",
    );
}

#[test]
fn comment_before_then() {
    assert_format(
        r"architecture a of e is
begin
process begin
if a = b -- why
then
null;
end if;
end process;
end a;",
        r"architecture a of e is
begin
    process
    begin
        if a = b then -- why
            null;
        end if;
    end process;
end architecture a;",
    );
}

/// Comments the layout has no place for go after the declaration.
#[test]
fn comments_inside_a_declaration_are_kept() {
    assert_format(
        r"package p is
signal s : -- one
-- two
bit;
signal tt : bit;
end p;",
        r"package p is
    signal s : bit; -- one
    -- two
    signal tt : bit;
end package p;",
    );
}

/// Used to be laid out differently on a second pass.
#[test]
fn leading_separator_style_list() {
    assert_format(
        r"entity e is
port
( clk : in    bit
; rst : in    bit

; q :   out bit
);
end e;",
        r"entity e is
    port (
        clk : in bit;
        rst : in bit;

        q : out bit
    );
end entity e;",
    );
}

/// Used to be lost on a second pass.
#[test]
fn comment_before_end_protected_body() {
    assert_format(
        r"package body p is
type t is protected body
procedure f is begin end procedure;
-- dangling
end protected body t;
end p;",
        r"package body p is
    type t is protected body
        procedure f is
        begin
        end procedure f;
        -- dangling
    end protected body t;
end package body p;",
    );
}

#[test]
fn non_ascii_comment() {
    assert_format(
        r"package p is
signal s : bit; -- könnte später ändern
end p;",
        r"package p is
    signal s : bit; -- könnte später ändern
end package p;",
    );
}

#[test]
fn comments_in_identifier_list() {
    assert_format(
        r"entity e is
generic (a, -- first
b : time; -- second
c : time);
end e;",
        r"entity e is
    generic (
        a, b : time; -- first
        -- second
        c : time
    );
end entity e;",
    );
}

#[test]
fn signature_without_parameters() {
    assert_format(
        r"package p is
alias a is f [return integer];
alias b is g [integer, bit return bit];
end p;",
        r"package p is
    alias a is f[return integer];
    alias b is g[integer, bit return bit];
end package p;",
    );
}

/// The comment in front of the aggregate used to be claimed by the
/// aggregate itself, leaving a lone `(` line that changed on a second pass.
#[test]
fn comment_between_default_operator_and_aggregate() {
    assert_format(
        r"package p is
constant t : table :=
-- header
( ('X', '0'),  -- row X
('0', '1') );
end p;",
        r"package p is
    constant t : table :=
        -- header
        (
            ('X', '0'), -- row X
            ('0', '1')
        );
end package p;",
    );
}

/// The last value of `a when c else b` stays on the `else` line when it fits.
#[test]
fn else_value_stays_on_else_line() {
    assert_format(
        r#"architecture a of e is
begin
sgnj <= '1' when (ctrl_i.ir_funct12(11 downto 7) = "00100") and (ctrl_i.ir_funct3(2) = '0') and (x = y) else '0';
end a;"#,
        r#"architecture a of e is
begin
    sgnj <= '1' when (ctrl_i.ir_funct12(11 downto 7) = "00100") and
                     (ctrl_i.ir_funct3(2) = '0') and
                     (x = y) else '0';
end architecture a;"#,
    );
}

/// Output ends with exactly one newline.
#[test]
fn output_ends_with_one_newline() {
    assert_eq!(fmt("entity e is\nend e;"), "entity e is\nend entity e;\n");
    assert_eq!(fmt("entity e is\nend e;\n\n\n"), "entity e is\nend entity e;\n");
}

/// CRLF line endings are kept.
#[test]
fn crlf_line_endings_are_kept() {
    assert_eq!(
        fmt("-- c\r\nentity e is\r\nend e;\r\n"),
        "-- c\r\nentity e is\r\nend entity e;\r\n"
    );
}

/// With two operands, the right one stays on the operator's line when it
/// fits, even if the left one is broken.
#[test]
fn short_right_operand_stays_on_operator_line() {
    assert_format(
        r"architecture a of e is
begin
process begin
if ((ops.rs1_class(fp_class_pos_inf_c) or ops.rs2_class(fp_class_pos_inf_c) or ops.rs1_class(fp_class_neg_inf_c)) = '0') then
null;
end if;
end process;
end a;",
        r"architecture a of e is
begin
    process
    begin
        if ((ops.rs1_class(fp_class_pos_inf_c) or
             ops.rs2_class(fp_class_pos_inf_c) or
             ops.rs1_class(fp_class_neg_inf_c)) = '0')
        then
            null;
        end if;
    end process;
end architecture a;",
    );
}
