//! The only place where keys and safe names are computed (ARCHITECTURE section 4).
//!
//! Every function is total and idempotent: applied to its own result it changes nothing.

const PLACEHOLDERS: [&str; 7] = ["-", "?", "n/a", "na", "none", "unknown", "generic"];

/// Query parameters that identify a product, as opposed to tracking the visitor.
const IDENTITY_PARAMS: [&str; 12] = [
    "id",
    "pid",
    "item",
    "itemid",
    "item_id",
    "product",
    "productid",
    "product_id",
    "sku",
    "p",
    "v",
    "variant",
];

const MAX_SLUG: usize = 64;
const MAX_FILENAME_BYTES: usize = 120;
/// What follows the last dot of a longer text is not an extension worth keeping whole.
const MAX_EXTENSION_BYTES: usize = 32;

/// The key two names share when they differ in letter case or spacing only.
pub fn name_key(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// Whether a search term is too short for the index, which holds sequences of three characters.
pub(crate) fn is_short_term(term: &str) -> bool {
    term.chars().count() < 3
}

/// The key two search terms share when they find the same: `LIKE`, which finds the short ones,
/// folds ASCII letters only.
pub(crate) fn term_key(term: &str) -> String {
    if is_short_term(term) {
        term.to_ascii_lowercase()
    } else {
        name_key(term)
    }
}

/// The key of a manufacturer; empty when it is not known.
pub fn mfr_key(text: &str) -> String {
    Some(name_key(text))
        .filter(|key| !is_placeholder(key))
        .unwrap_or_default()
}

/// The key of a manufacturer part number; `None` when it is not known.
pub fn mpn_key(text: &str) -> Option<String> {
    code_key(text)
}

/// The key of a supplier's SKU; `None` when it is not known.
pub fn sku_key(text: &str) -> Option<String> {
    code_key(text)
}

/// The key of a package name: `SOT-23` and `sot23` are the same package.
pub fn package_key(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_'))
        .collect();
    kept.to_uppercase()
}

/// The key of a listing URL: its host, path and the query parameters that identify the product.
pub fn url_key(url: &str) -> String {
    // Repeated, because the key has to be its own key.
    let mut rest = url;
    while let Some(shorter) = strip_http(rest).or_else(|| strip_host_label(rest)) {
        rest = shorter;
    }
    let (rest, _fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (location, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = split_authority(location);

    let mut params: Vec<(String, &str)> = query
        .split('&')
        .map(|param| param.split_at(param.find('=').unwrap_or(param.len())))
        .map(|(name, value)| (name.to_ascii_lowercase(), value))
        .filter(|(name, _)| IDENTITY_PARAMS.contains(&name.as_str()))
        .collect();
    params.sort_by(|(a, _), (b, _)| a.cmp(b));
    let params: Vec<String> = params
        .into_iter()
        .map(|(name, value)| name + value)
        .collect();

    let mut key = host.to_lowercase() + path.trim_end_matches('/');
    if !params.is_empty() {
        key.push('?');
        key.push_str(&params.join("&"));
    }
    key
}

/// What identifies an offer among the offers of one supplier for one part (SPEC R13).
pub fn offer_key(sku: Option<&str>, url: Option<&str>) -> String {
    sku.and_then(sku_key)
        .map(|key| format!("s:{key}"))
        .or_else(|| url.map(|url| format!("u:{}", url_key(url))))
        .unwrap_or_default()
}

/// The slug of a project name.
pub fn slug(text: &str) -> String {
    let words: Vec<&str> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let slug = words.join("-").to_ascii_lowercase();
    // The cut can fall right after a separator.
    let slug = truncate(&slug, MAX_SLUG).trim_end_matches('-');
    if slug.is_empty() { "project" } else { slug }.to_owned()
}

/// A file name that is safe to create in any directory on any platform.
pub fn safe_filename(text: &str) -> String {
    let last = text.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .filter(|c| !c.is_control() && !is_format(*c))
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect();
    let mut name = clean.trim_matches([' ', '.']).to_owned();
    if is_device_name(&name) {
        name.insert(0, '_');
    }
    if name.len() > MAX_FILENAME_BYTES {
        let (stem, extension) = name
            .rfind('.')
            .map(|dot| name.split_at(dot))
            .filter(|(_, extension)| extension.len() <= MAX_EXTENSION_BYTES)
            .unwrap_or((&name, ""));
        let stem = truncate(stem, MAX_FILENAME_BYTES - extension.len());
        // Without an extension the cut can expose a space or a dot at the end.
        name = format!("{stem}{extension}")
            .trim_end_matches([' ', '.'])
            .to_owned();
        // What is left of a name padded with spaces can be a device name.
        if is_device_name(&name) {
            name.insert(0, '_');
        }
    }
    if name.is_empty() {
        name.push_str("file");
    }
    name
}

/// What follows `http://` or `https://`.
pub(crate) fn strip_http(url: &str) -> Option<&str> {
    strip_prefix_ignore_case(url, "https://").or_else(|| strip_prefix_ignore_case(url, "http://"))
}

/// Splits a URL without its scheme into the authority and the rest.
pub(crate) fn split_authority(url: &str) -> (&str, &str) {
    url.split_at(url.find(['/', '?', '#']).unwrap_or(url.len()))
}

/// What follows a leading `www.` or `m.`, unless that label is part of the domain itself (`m.com`).
fn strip_host_label(url: &str) -> Option<&str> {
    strip_prefix_ignore_case(url, "www.")
        .or_else(|| strip_prefix_ignore_case(url, "m."))
        .filter(|rest| split_authority(rest).0.contains('.'))
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let (head, tail) = text.split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(tail)
}

fn code_key(text: &str) -> Option<String> {
    let kept: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    Some(kept.to_uppercase()).filter(|key| !key.is_empty() && !is_placeholder(key))
}

fn is_placeholder(key: &str) -> bool {
    PLACEHOLDERS
        .iter()
        .any(|placeholder| key.eq_ignore_ascii_case(placeholder))
}

/// The longest start of `text` that fits `max_bytes` without splitting a character.
fn truncate(text: &str, max_bytes: usize) -> &str {
    text.split_at(text.floor_char_boundary(max_bytes)).0
}

/// Whether Windows opens a device instead of a file of this name.
fn is_device_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or_default();
    if ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|device| base.eq_ignore_ascii_case(device))
    {
        return true;
    }
    strip_prefix_ignore_case(base, "COM")
        .or_else(|| strip_prefix_ignore_case(base, "LPT"))
        .is_some_and(|number| {
            // Windows reads the superscript digits of Latin-1 as digits here.
            let mut chars = number.chars();
            matches!(
                chars.next(),
                Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}')
            ) && chars.next().is_none()
        })
}

/// Unicode general category Cf (Unicode 15.1), which the standard library does not expose.
fn is_format(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn name_keys() {
        for (text, key) in [
            ("  Desk\tLamp \n LED ", "desk lamp led"),
            ("ÅNGSTRÖM", "ångström"),
            ("a\u{a0}b", "a b"),
            ("n/a", "n/a"),
            ("", ""),
        ] {
            assert_eq!(name_key(text), key);
        }
    }

    #[test]
    fn term_keys() {
        for (term, key, is_short) in [
            ("AB", "ab", true),
            ("Ω", "Ω", true),
            ("KΩ", "kΩ", true),
            ("10KΩ", "10kω", false),
            ("STÄNDE", "stände", false),
        ] {
            assert_eq!(term_key(term), key);
            assert_eq!(is_short_term(term), is_short, "{term}");
        }
    }

    #[test]
    fn mfr_keys() {
        for (text, key) in [
            (" Texas  Instruments", "texas instruments"),
            ("Generic", ""),
            (" UNKNOWN ", ""),
            ("N/A", ""),
            ("Na", ""),
            ("none", ""),
            ("-", ""),
            ("?", ""),
            ("  ", ""),
            ("Generic Parts Inc", "generic parts inc"),
        ] {
            assert_eq!(mfr_key(text), key, "{text}");
        }
    }

    #[test]
    fn mpn_and_sku_keys() {
        for (text, key) in [
            ("rc0805fr-07 10kl", Some("RC0805FR-0710KL")),
            (" lm358\t", Some("LM358")),
            ("7805", Some("7805")),
            ("", None),
            (" \t", None),
            ("n / a", None),
            ("NA", None),
            ("None", None),
            ("unknown", None),
            ("GENERIC", None),
            ("-", None),
            ("?", None),
        ] {
            assert_eq!(mpn_key(text).as_deref(), key, "{text}");
            assert_eq!(sku_key(text).as_deref(), key, "{text}");
        }
    }

    #[test]
    fn package_keys() {
        for text in ["SOT-23", "sot23", "SOT_23", " Sot - 23 "] {
            assert_eq!(package_key(text), "SOT23");
        }
    }

    #[test]
    fn url_keys() {
        for (url, key) in [
            ("https://www.Example.com/Item/42/", "example.com/Item/42"),
            ("http://m.example.com/Item/42", "example.com/Item/42"),
            ("HTTPS://WWW.EXAMPLE.COM", "example.com"),
            ("https://example.com/", "example.com"),
            ("https://example.com/a//", "example.com/a"),
            (
                "https://example.com/p/42?utm_source=x&gclid=1#reviews",
                "example.com/p/42",
            ),
            (
                "https://example.com/view/?utm_source=x&variant=red&id=7",
                "example.com/view?id=7&variant=red",
            ),
            (
                "https://example.com/view?id=2&id=1",
                "example.com/view?id=2&id=1",
            ),
            ("https://example.com?sku=A%26B", "example.com?sku=A%26B"),
            ("https://example.com/v?idx=1&ids=2", "example.com/v"),
            ("https://example.com/#/a?id=1", "example.com"),
            ("https://example.com:8443/a", "example.com:8443/a"),
            ("https://mouser.example/a", "mouser.example/a"),
            ("https://www.m.example.com/a", "example.com/a"),
            ("https://m.com/a.html", "m.com/a.html"),
            ("https://www.m.com", "m.com"),
            ("https://WWW.com:80", "www.com:80"),
            (
                "https://example.com/view?itemId=1",
                "example.com/view?itemid=1",
            ),
            (
                "https://example.com/view?itemId=2",
                "example.com/view?itemid=2",
            ),
            (
                "https://example.com/view?ItemID=aB",
                "example.com/view?itemid=aB",
            ),
            (
                "https://example.com/view?SKU=X&ID=7",
                "example.com/view?id=7&sku=X",
            ),
        ] {
            assert_eq!(url_key(url), key, "{url}");
        }
        // Written out: a loop over the constant would not notice a missing name.
        for param in [
            "id",
            "pid",
            "item",
            "itemid",
            "item_id",
            "product",
            "productid",
            "product_id",
            "sku",
            "p",
            "v",
            "variant",
        ] {
            let key = format!("example.com/a?{param}=1");
            assert_eq!(url_key(&format!("https://{key}&ref=2")), key);
        }
    }

    #[test]
    fn offer_keys() {
        let url = Some("https://www.example.com/item/42/?utm_source=x");
        for (sku, url, key) in [
            (Some("c 17414"), None, "s:C17414"),
            (Some("C17414"), url, "s:C17414"),
            (None, url, "u:example.com/item/42"),
            // A placeholder is not a SKU.
            (Some("n/a"), url, "u:example.com/item/42"),
            (Some(" "), None, ""),
            (None, None, ""),
        ] {
            assert_eq!(offer_key(sku, url), key, "{sku:?} {url:?}");
        }
    }

    #[test]
    fn slugs() {
        for (text, slug_text) in [
            ("Desk Lamp (v2)", "desk-lamp-v2"),
            ("--a__b--", "a-b"),
            ("Lämpchen", "l-mpchen"),
            ("部品", "project"),
            ("", "project"),
        ] {
            assert_eq!(slug(text), slug_text);
        }
        assert_eq!(slug(&"a".repeat(70)), "a".repeat(64));
        let cut_at_separator = format!("{} tail", "a".repeat(63));
        assert_eq!(slug(&cut_at_separator), "a".repeat(63));
    }

    #[test]
    fn safe_filenames() {
        for (text, name) in [
            ("R_0805.step", "R_0805.step"),
            ("../../etc/passwd", "passwd"),
            ("C:\\temp\\lamp.stl", "lamp.stl"),
            ("a\\b/c.txt", "c.txt"),
            ("dir/", "file"),
            ("", "file"),
            ("..", "file"),
            (" . . ", "file"),
            ("\u{202e}\u{0}", "file"),
            ("a.txt:hidden", "a.txt_hidden"),
            ("a<b>c:d\"e|f?g*h", "a_b_c_d_e_f_g_h"),
            ("name. . ", "name"),
            (" .hidden", "hidden"),
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("Aux.tar.gz", "_Aux.tar.gz"),
            ("prn. ", "_prn"),
            ("com0", "_com0"),
            ("COM9.log", "_COM9.log"),
            ("Lpt1", "_Lpt1"),
            ("C\u{200b}ON", "_CON"),
            ("COM\u{b9}", "_COM\u{b9}"),
            ("com\u{b2}.txt", "_com\u{b2}.txt"),
            ("Com\u{b3}", "_Com\u{b3}"),
            ("lpt\u{b9}.a.b", "_lpt\u{b9}.a.b"),
            ("LPT\u{b2}", "_LPT\u{b2}"),
            ("lPt\u{b3}", "_lPt\u{b3}"),
            ("com\u{b9}\u{b2}", "com\u{b9}\u{b2}"),
            ("com\u{2074}", "com\u{2074}"),
            ("com10", "com10"),
            ("COMA", "COMA"),
            ("console.txt", "console.txt"),
            ("inv\u{202e}gpj.exe", "invgpj.exe"),
            ("a\r\nb\u{85}.txt", "ab.txt"),
            ("データシート.pdf", "データシート.pdf"),
        ] {
            assert_eq!(safe_filename(text), name, "{text:?}");
        }
    }

    #[test]
    fn long_filenames_keep_their_extension() {
        let name = safe_filename(&format!("{}.step", "a".repeat(200)));
        assert_eq!(name, format!("{}.step", "a".repeat(115)));

        // 115 bytes are left for characters of three bytes: 38 fit, and none is split.
        let name = safe_filename(&format!("{}.step", "部".repeat(60)));
        assert_eq!(name, format!("{}.step", "部".repeat(38)));

        let name = safe_filename(&format!("a.{}", "b".repeat(200)));
        assert_eq!(name, format!("a.{}", "b".repeat(118)));

        let name = safe_filename(&format!("{} .{}", "a".repeat(118), "b".repeat(40)));
        assert_eq!(name, "a".repeat(118));

        // An extension of 32 bytes with its dot is kept, one of 33 is not.
        let kept = format!(".{}", "b".repeat(31));
        let name = safe_filename(&format!("{}{kept}", "a".repeat(100)));
        assert_eq!(name, format!("{}{kept}", "a".repeat(88)));
        let name = safe_filename(&format!("{}{kept}b", "a".repeat(100)));
        assert_eq!(name, format!("{}.{}", "a".repeat(100), "b".repeat(19)));

        // The cut can leave a device name behind.
        let gap = " ".repeat(130);
        assert_eq!(safe_filename(&format!("con{gap}x")), "_con");
        let long_extension = "b".repeat(40);
        assert_eq!(
            safe_filename(&format!("com1{gap}.{long_extension}")),
            "_com1"
        );

        assert_eq!(safe_filename(&"a".repeat(120)).len(), 120);
        assert_eq!(
            safe_filename(&format!("con.{}", "b".repeat(116))).len(),
            120
        );
    }

    /// Text made of the pieces the rules look at, mixed with arbitrary characters.
    fn awkward_text() -> impl Strategy<Value = String> {
        let piece = prop_oneof![
            4 => any::<char>().prop_map(String::from),
            4 => "[a-zA-Z0-9]",
            8 => prop::sample::select(vec![
                "http://", "HTTPS://", "www.", "m.", "/", "\\", ":", ".", "?", "&", "=", "#", "-",
                "_", " ", "\t", "id", "sku", "itemID", "CON", "nul", "com1", "lpt\u{b2}", "n/a", "none", "\u{200b}",
                "\u{202e}", "\u{0}", "\u{a0}", "İ", "ß", "Σ", "K", "ŉ",
            ])
            .prop_map(String::from),
            1 => "[a-z]{30,130}",
            1 => "[ .]{100,130}",
        ];
        prop::collection::vec(piece, 0..24).prop_map(|pieces| pieces.concat())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4096))]

        #[test]
        fn every_function_is_idempotent(text in awkward_text()) {
            for normalize in [
                name_key, term_key, mfr_key, package_key, url_key, slug, safe_filename,
            ] {
                let once = normalize(&text);
                prop_assert_eq!(normalize(&once), once);
            }
            for normalize in [mpn_key, sku_key] {
                let once = normalize(&text);
                prop_assert_eq!(once.as_deref().and_then(normalize), once);
            }
            // Its parts are keys themselves, so an offer stored by its keys keeps its identity.
            let sku = sku_key(&text);
            prop_assert_eq!(offer_key(sku.as_deref(), None), offer_key(Some(&text), None));
            let url = url_key(&text);
            prop_assert_eq!(offer_key(None, Some(&url)), offer_key(None, Some(&text)));
        }

        #[test]
        fn filenames_are_always_safe(text in awkward_text()) {
            let name = safe_filename(&text);
            prop_assert!(!name.is_empty() && name.len() <= MAX_FILENAME_BYTES);
            prop_assert!(!name.contains(['/', '\\', '<', '>', ':', '"', '|', '?', '*']));
            prop_assert!(!name.chars().any(|c| c.is_control() || is_format(c)));
            prop_assert_eq!(name.trim_matches([' ', '.']), &name);
            prop_assert!(!is_device_name(&name));
        }

        #[test]
        fn slugs_are_always_well_formed(text in awkward_text()) {
            let slug = slug(&text);
            prop_assert!(!slug.is_empty() && slug.len() <= MAX_SLUG);
            prop_assert!(slug.split('-').all(|word| !word.is_empty()
                && word.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())));
        }

        // The regex engine carries its own copy of the Unicode tables.
        #[test]
        fn format_characters_are_recognized(c in "\\p{Cf}") {
            prop_assert!(c.chars().all(is_format), "{:?}", c);
        }

        #[test]
        fn other_characters_are_not_format(c in "\\P{Cf}") {
            prop_assert!(!c.chars().any(is_format), "{:?}", c);
        }
    }
}
