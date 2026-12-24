//! Confirmation, DESIGN section 3.22.

use maud::{Html, html};

use super::button::{Variant, actions, link_button};
use super::form::one_button;
use super::sentence::sentence;

/// The content of a confirmation page.
#[derive(Debug, Clone)]
pub struct Confirmation<'a> {
    /// What happens and whether it can be undone.
    pub sentence: Html,
    /// The address that performs the action, which is that of the page.
    pub action: &'a str,
    /// The CSRF token.
    pub csrf: &'a str,
    /// The key that makes a repeated submit harmless.
    pub idempotency_key: &'a str,
    /// The text of the button, equal to that of the link to the page.
    pub text: &'a str,
    /// The page that "Cancel" leads back to.
    pub cancel: &'a str,
}

/// What will happen, the danger button that does it, and the way back.
pub fn confirmation(content: &Confirmation<'_>) -> Html {
    let form = one_button(
        content.action,
        content.csrf,
        content.idempotency_key,
        content.text,
        Variant::Danger,
    );
    let cancel = link_button("Cancel", content.cancel, Variant::Secondary);
    html! {
        (sentence(content.sentence.clone()))
        (actions(&[form, cancel]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::join;
    use crate::ui::testing::{HOSTILE, assert_escaped, assert_same, example};

    #[test]
    fn renders_the_example() {
        let markup = confirmation(&Confirmation {
            sentence: join(&[
                &"It disappears from searches and cannot be changed until you restore it. \
                  Its stock and history are kept.",
            ]),
            action: "/parts/0193f1c0-0000-7000-8000-000000000001/archive",
            csrf: "example",
            idempotency_key: "example",
            text: "Archive part",
            cancel: "/parts/0193f1c0-0000-7000-8000-000000000001",
        });
        assert_same(&markup, &example("3.22", 0));
    }

    #[test]
    fn escapes_every_text() {
        let markup = confirmation(&Confirmation {
            sentence: join(&[&HOSTILE]),
            action: HOSTILE,
            csrf: HOSTILE,
            idempotency_key: HOSTILE,
            text: HOSTILE,
            cancel: HOSTILE,
        });
        assert_escaped(&markup, 6);
    }
}
