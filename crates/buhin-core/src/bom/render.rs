//! A costed BOM as text (SPEC R24).

use std::fmt::Display;

use super::cost::CostedBom;
use crate::error::{Error, Result};
use crate::money::{Currency, Money};

const CSV_HEADER: &str = "refs,name,manufacturer,mpn,package,quantity,required,allocated,on_hand,\
shortage,supplier,sku,url,currency,unit_price,line_cost,buy_qty,buy_cost,notes\r\n";

const MARKDOWN_HEADER: &str = "\
| Refs | Part | MPN | Quantity | Shortage | Supplier | SKU | Unit price | Line cost | Buy quantity | Buy cost |
|---|---|---|---:|---:|---|---|---:|---:|---:|---:|
";

/// RFC 4180, one row per line and no totals.
pub fn to_csv(bom: &CostedBom) -> String {
    let mut csv = CSV_HEADER.to_owned();
    for line in &bom.lines {
        let cells = [
            csv_text(&line.refs),
            csv_text(&line.name),
            csv_text(or_empty(&line.manufacturer)),
            csv_text(or_empty(&line.mpn)),
            csv_text(or_empty(&line.package)),
            line.quantity.to_string(),
            line.required.to_string(),
            line.allocated.to_string(),
            line.on_hand.to_string(),
            line.shortage.to_string(),
            csv_text(or_empty(&line.supplier)),
            csv_text(or_empty(&line.sku)),
            csv_text(or_empty(&line.url)),
            csv_text(line.currency.as_ref().map_or("", Currency::as_str)),
            display(line.unit_price),
            display(line.line_cost),
            line.buy_qty.to_string(),
            display(line.buy_cost),
            csv_text(&line.notes),
        ];
        csv.push_str(&cells.join(","));
        csv.push_str("\r\n");
    }
    csv
}

/// A title, the lines as a table, then the totals.
pub fn to_markdown(bom: &CostedBom, project_name: &str, project_slug: &str) -> String {
    let mut markdown = format!(
        "# BOM: {} ({})\n\n{MARKDOWN_HEADER}",
        markdown_text(project_name),
        markdown_text(project_slug)
    );
    for line in &bom.lines {
        let price = |amount: Option<Money>| match (amount, &line.currency) {
            (Some(amount), Some(currency)) => format!("{amount} {currency}"),
            _ => String::new(),
        };
        let cells = [
            markdown_text(&line.refs),
            markdown_text(&line.name),
            markdown_text(or_empty(&line.mpn)),
            line.quantity.to_string(),
            line.shortage.to_string(),
            markdown_text(or_empty(&line.supplier)),
            markdown_text(or_empty(&line.sku)),
            price(line.unit_price),
            price(line.line_cost),
            line.buy_qty.to_string(),
            price(line.buy_cost),
        ];
        markdown.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    markdown.push('\n');
    for (label, totals) in [
        ("Material cost", &bom.material_cost),
        ("Buy cost", &bom.buy_cost),
    ] {
        for (currency, amount) in totals {
            markdown.push_str(&format!("- {label}: {amount} {currency}\n"));
        }
    }
    markdown.push_str(&format!(
        "- Unpriced lines: {}\n- Short lines: {}\n",
        bom.unpriced_lines, bom.short_lines
    ));
    markdown
}

/// Indented JSON of the whole costed BOM.
pub fn to_json(bom: &CostedBom) -> Result<String> {
    serde_json::to_string_pretty(bom)
        .map_err(|error| Error::internal(format!("the BOM could not be written as JSON: {error}")))
}

fn or_empty(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or_default()
}

fn display(value: Option<impl Display>) -> String {
    value.map_or_else(String::new, |value| value.to_string())
}

fn csv_text(text: &str) -> String {
    let mut cell = String::with_capacity(text.len() + 1);
    if text.starts_with(['\t', '\r']) {
        cell.push('\'');
    }
    // A spreadsheet would run a cell that starts like a formula, and many split a cell at more
    // than the comma. The quotes that then lead a piece do not make it text.
    let mut leading = true;
    for c in text.chars() {
        match c {
            ';' | '\t' | '\r' | '\n' => leading = true,
            ' ' | '"' => {}
            '=' | '+' | '-' | '@' if leading => {
                cell.push('\'');
                leading = false;
            }
            _ => leading = false,
        }
        cell.push(c);
    }
    if cell.contains(['"', ',', '\r', '\n']) {
        return format!("\"{}\"", cell.replace('"', "\"\""));
    }
    cell
}

fn markdown_text(text: &str) -> String {
    text.replace("\r\n", " ")
        .replace(['\r', '\n'], " ")
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('<', "\\<")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::{Value, json};

    use super::*;

    const ID: &str = "0193f1c0-0000-7000-8000-000000000001";

    fn bom() -> CostedBom {
        serde_json::from_value(full()).unwrap()
    }

    fn full() -> Value {
        json!({
            "currency": "USD",
            "lines": [
                {
                    "part_id": ID, "name": "Resistor 10k, \"thick\"", "manufacturer": "@maker",
                    "mpn": "-RC|0805", "package": "0805", "stock_unit": "pcs", "quantity": 2,
                    "refs": "R1, R2", "notes": "=1+1\r\nsecond, line", "required": 6,
                    "allocated": 1, "on_hand": 2, "shortage": 3, "offer_id": ID, "pinned_offer_id": ID,
                    "supplier": "LCSC", "sku": "C17414", "url": "https://example.com/C17414",
                    "currency": "USD", "unit_price": "0.0021", "line_cost": "0.0126",
                    "buy_qty": 100, "buy_cost": "0.21",
                    "alternatives": [{
                        "offer_id": ID, "supplier": "Other", "sku": "1", "url": "https://example.com",
                        "currency": "EUR", "unit_price": "1", "line_cost": "6", "buy_qty": 3,
                        "buy_cost": "3",
                    }],
                    "warnings": ["w"],
                },
                {
                    "part_id": ID, "name": "<b>a\\b</b>", "stock_unit": "pcs", "quantity": 1,
                    "required": 3, "allocated": 0, "on_hand": 0, "shortage": 3, "buy_qty": 3,
                    "unpriced": true,
                },
            ],
            "material_cost": {"EUR": "1.5", "USD": "0.0126"},
            "buy_cost": {"EUR": "0", "USD": "0.21"},
            "unpriced_lines": 1, "short_lines": 2, "warnings": ["a: w"],
        })
    }

    /// Splits RFC 4180 text; a bare line feed or carriage return outside quotes fails.
    fn split_csv(text: &str) -> Vec<Vec<String>> {
        let (mut rows, mut row, mut cell) = (Vec::new(), Vec::new(), String::new());
        let mut chars = text.chars().peekable();
        let mut quoted = false;
        while let Some(c) = chars.next() {
            match c {
                '"' if quoted && chars.peek() == Some(&'"') => cell.push(chars.next().unwrap()),
                '"' => quoted = !quoted,
                _ if quoted => cell.push(c),
                ',' => row.push(std::mem::take(&mut cell)),
                '\r' => {
                    assert_eq!(chars.next(), Some('\n'));
                    row.push(std::mem::take(&mut cell));
                    rows.push(std::mem::take(&mut row));
                }
                '\n' => panic!("bare line feed"),
                _ => cell.push(c),
            }
        }
        assert!(!quoted && cell.is_empty() && row.is_empty());
        rows
    }

    #[test]
    fn csv_reads_back_as_the_same_cells() {
        let rows = split_csv(&to_csv(&bom()));
        assert_eq!(
            rows,
            [
                vec![
                    "refs",
                    "name",
                    "manufacturer",
                    "mpn",
                    "package",
                    "quantity",
                    "required",
                    "allocated",
                    "on_hand",
                    "shortage",
                    "supplier",
                    "sku",
                    "url",
                    "currency",
                    "unit_price",
                    "line_cost",
                    "buy_qty",
                    "buy_cost",
                    "notes",
                ],
                vec![
                    "R1, R2",
                    "Resistor 10k, \"thick\"",
                    "'@maker",
                    "'-RC|0805",
                    "0805",
                    "2",
                    "6",
                    "1",
                    "2",
                    "3",
                    "LCSC",
                    "C17414",
                    "https://example.com/C17414",
                    "USD",
                    "0.0021",
                    "0.0126",
                    "100",
                    "0.21",
                    "'=1+1\r\nsecond, line",
                ],
                vec![
                    "",
                    "<b>a\\b</b>",
                    "",
                    "",
                    "",
                    "1",
                    "3",
                    "0",
                    "0",
                    "3",
                    "",
                    "",
                    "",
                    "",
                    "",
                    "",
                    "3",
                    "",
                    "",
                ],
            ]
        );
    }

    #[test]
    fn every_csv_text_cell_is_guarded() {
        let mut bom = bom();
        bom.lines.truncate(1);
        let line = &mut bom.lines[0];
        let evil = || "=A1".to_owned();
        line.refs = evil();
        line.name = evil();
        line.manufacturer = Some(evil());
        line.mpn = Some(evil());
        line.package = Some(evil());
        line.supplier = Some(evil());
        line.sku = Some(evil());
        line.url = Some(evil());
        line.notes = evil();
        // A number is a number, even one that starts with a sign.
        line.on_hand = -1;
        let row = split_csv(&to_csv(&bom)).remove(1);
        assert_eq!(row.iter().filter(|cell| *cell == "'=A1").count(), 9);
        assert_eq!(row[8], "-1");
    }

    #[test]
    fn csv_escapes() {
        for (text, cell) in [
            ("", ""),
            ("plain text", "plain text"),
            ("a=b", "a=b"),
            ("=1", "'=1"),
            ("+1", "'+1"),
            ("-1", "'-1"),
            ("@x", "'@x"),
            ("\tx", "'\tx"),
            ("\rx", "\"'\rx\""),
            ("=\"a\",b", "\"'=\"\"a\"\",b\""),
            ("a,b", "\"a,b\""),
            ("say \"hi\"", "\"say \"\"hi\"\"\""),
            ("a\nb", "\"a\nb\""),
            ("a;=1+2", "a;'=1+2"),
            ("a; =1", "a; '=1"),
            (" =1", " '=1"),
            ("a\t@x", "a\t'@x"),
            ("\t=1", "'\t'=1"),
            ("a\n+1", "\"a\n'+1\""),
            ("a\r-1", "\"a\r'-1\""),
            ("a;=1;-2", "a;'=1;'-2"),
            ("a;=-1", "a;'=-1"),
            ("a;\"=1;b", "\"a;\"\"'=1;b\""),
            ("a;b", "a;b"),
            ("a-b", "a-b"),
            ("'=1", "'=1"),
        ] {
            assert_eq!(csv_text(text), cell);
        }
    }

    proptest! {
        #[test]
        fn no_piece_of_a_cell_starts_a_formula(text in "[-=+@;\t\r\n \"',a]{0,12}") {
            let cell = csv_text(&text);
            for piece in cell.split([';', '\t', '\r', '\n']) {
                let start = piece.trim_start_matches([' ', '"']);
                prop_assert!(!start.starts_with(['=', '+', '-', '@']), "{:?}", cell);
            }
        }
    }

    #[test]
    fn markdown_escapes() {
        for (text, cell) in [
            ("a|b", "a\\|b"),
            ("a\\b", "a\\\\b"),
            ("a\\|b", "a\\\\\\|b"),
            ("<script>", "\\<script>"),
            ("a\r\nb\nc\rd", "a b c d"),
        ] {
            assert_eq!(markdown_text(text), cell);
        }
    }

    #[test]
    fn markdown_has_the_table_and_the_totals() {
        assert_eq!(
            to_markdown(&bom(), "Lamp | <new>", "lamp"),
            r#"# BOM: Lamp \| \<new> (lamp)

| Refs | Part | MPN | Quantity | Shortage | Supplier | SKU | Unit price | Line cost | Buy quantity | Buy cost |
|---|---|---|---:|---:|---|---|---:|---:|---:|---:|
| R1, R2 | Resistor 10k, "thick" | -RC\|0805 | 2 | 3 | LCSC | C17414 | 0.0021 USD | 0.0126 USD | 100 | 0.21 USD |
|  | \<b>a\\b\</b> |  | 1 | 3 |  |  |  |  | 3 |  |

- Material cost: 1.5 EUR
- Material cost: 0.0126 USD
- Buy cost: 0 EUR
- Buy cost: 0.21 USD
- Unpriced lines: 1
- Short lines: 2
"#
        );
    }

    #[test]
    fn json_is_the_costed_bom() {
        let text = to_json(&bom()).unwrap();
        assert!(text.starts_with("{\n  \"currency\": \"USD\""));
        // Every documented field is read and written under its name.
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), full());
    }
}
