//! Dates and times, DESIGN section 6.2.

use buhin_core::time::Timestamp;
use maud::{Html, html};

/// The date of a stored timestamp: `2026-12-24`.
pub fn date(at: Timestamp) -> Html {
    let stored = at.to_string();
    html! { time datetime=(stored) { (stored.get(..10).unwrap_or_default()) } }
}

/// The date and time of a stored timestamp, to the minute: `2026-12-24 10:00 UTC`.
pub fn date_time(at: Timestamp) -> Html {
    let stored = at.to_string();
    html! {
        time datetime=(stored) {
            (stored.get(..10).unwrap_or_default()) " "
            (stored.get(11..16).unwrap_or_default()) " UTC"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::assert_same;

    #[test]
    fn renders_both_formats_with_the_stored_timestamp() {
        let at = "2026-12-24T10:09:59.999Z".parse().unwrap();
        assert_same(
            &date(at),
            r#"<time datetime="2026-12-24T10:09:59.999Z">2026-12-24</time>"#,
        );
        assert_same(
            &date_time(at),
            r#"<time datetime="2026-12-24T10:09:59.999Z">2026-12-24 10:09 UTC</time>"#,
        );
    }
}
