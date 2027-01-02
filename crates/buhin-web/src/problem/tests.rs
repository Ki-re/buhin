use buhin_core::error::{self, ConflictReason, UnauthorizedReason, UnavailableReason};
use buhin_core::validate;
use serde_json::{Value, json};

use super::*;
use crate::ui::testing::{HOSTILE, assert_escaped, elements, text};

const PART: &str = "0193f1c0-0000-7000-8000-000000000001";
const PART_PAGE: &str = "/parts/0193f1c0-0000-7000-8000-000000000001";

const CONTROLS: &[ControlPlace<'_>] = &[
    ControlPlace::new(Prefix::Part, "name", "Name"),
    ControlPlace::new(Prefix::Part, "params", "Parameters"),
    ControlPlace::new(Prefix::Part, "dimensions-length_mm", "Length in mm"),
    ControlPlace::new(Prefix::Part, "prices", "Price breaks"),
    ControlPlace::new(Prefix::Part, "extra", "Extra data"),
    ControlPlace::new(Prefix::Part, "quantity", "Quantity"),
    ControlPlace {
        selects: Some("project"),
        ..ControlPlace::new(Prefix::Part, "project", "Project")
    },
    ControlPlace {
        path: Some("reason"),
        first_radio: Some("use"),
        ..ControlPlace::new(Prefix::Part, "change", "What happened")
    },
];

const FILE: &[ControlPlace<'_>] = &[
    ControlPlace::new(Prefix::File, "notes", "Notes"),
    ControlPlace {
        path: Some("path"),
        is_file: true,
        ..ControlPlace::new(Prefix::File, "file", "File")
    },
];

const FORM: FormPlace<'_> = FormPlace {
    not_done: "the part was not saved",
    controls: CONTROLS,
    record: Some(Record {
        name: "Resistor",
        archived: false,
    }),
    parts: &[],
    differing: &[],
    lines: &[],
    gone: &[],
};

const FILE_FORM: FormPlace<'_> = FormPlace {
    not_done: "the file was not added",
    controls: FILE,
    ..FORM
};

fn answer_at(path: &str, failure: impl Into<Failure>, form: &FormPlace<'_>) -> Answer {
    explain(At { path, write: true }, &failure.into(), form)
}

#[track_caller]
fn problem(path: &str, failure: impl Into<Failure>, form: &FormPlace<'_>) -> Problem {
    match answer_at(path, failure, form) {
        Answer::Form(problem) => problem,
        other => panic!("{other:?}"),
    }
}

#[track_caller]
fn page_status_of(answer: Answer) -> StatusCode {
    match answer {
        Answer::Page(response) => response.status(),
        other => panic!("{other:?}"),
    }
}

fn error_at(problem: &Problem, control: &str) -> String {
    let error = problem.error(control).expect("an error at the control");
    error.into_string()
}

fn title(problem: &Problem) -> String {
    text(&problem.alert, ".alert-danger > .alert-title")
}

/// The addresses and texts of the links in the summary.
fn links(problem: &Problem) -> Vec<(String, String)> {
    let html = problem.alert.clone().into_string();
    let html = scraper::Html::parse_fragment(&html);
    html.select(&scraper::Selector::parse("li a").unwrap())
        .map(|a| (a.attr("href").unwrap().to_owned(), a.text().collect()))
        .collect()
}

fn link_to(href: &str, text: &str) -> (String, String) {
    (href.to_owned(), text.to_owned())
}

#[test]
fn an_error_is_shown_at_the_control_that_supplied_the_value() {
    let lines = LineNumbers::from([("resistance".to_owned(), 4)]);
    let prices = LineNumbers::from([("2".to_owned(), 6)]);
    let form = FormPlace {
        lines: &[("params", &lines), ("prices", &prices)],
        ..FORM
    };
    for (field, control, shown) in [
        (
            "patch.dimensions.length_mm",
            "dimensions-length_mm",
            "wrong.",
        ),
        ("dimensions.length_mm", "dimensions-length_mm", "wrong."),
        ("params.resistance", "params", "line 4: wrong."),
        ("patch.params.resistance", "params", "line 4: wrong."),
        ("prices[2].pack_price", "prices", "line 6: wrong."),
        ("prices[2]", "prices", "line 6: wrong."),
        ("prices[9]", "prices", "wrong."),
        ("prices", "prices", "wrong."),
        ("extra.reel", "extra", "“reel”: wrong."),
        ("lines[0].quantity", "quantity", "wrong."),
        ("reason", "change", "wrong."),
    ] {
        let problem = problem("/parts", Error::invalid_input(field, "wrong"), &form);
        assert_eq!(problem.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(title(&problem), "Error: the part was not saved.");
        assert_eq!(error_at(&problem, control), shown, "{field}");
        let href = match control {
            "change" => "#part-change-use".to_owned(),
            _ => format!("#part-{control}"),
        };
        let links = links(&problem);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].0, href);
        assert!(links[0].1.ends_with(&format!(": {shown}")), "{links:?}");
    }
}

#[test]
fn a_message_at_a_control_does_not_name_the_path_of_the_input() {
    for field in ["quantity", "patch.quantity", "lines[0].quantity"] {
        let error = validate::quantity(field, 0).unwrap_err();
        let shown = problem("/parts", error, &FORM);
        let expected = "this value must be from 1 to 1000000000.";
        assert_eq!(error_at(&shown, "quantity"), expected, "{field}");
    }
    // Without a control the path is all that says which value it is.
    let error = validate::quantity("other", 0).unwrap_err();
    let shown = problem("/parts", error, &FORM);
    assert!(text(&shown.alert, "li").starts_with("`other` must"));
}

#[test]
fn an_error_without_a_control_is_in_the_summary_only() {
    for field in ["other", "dimensions", "change", "[", "", "."] {
        let problem = problem("/parts", Error::invalid_input(field, "wrong"), &FORM);
        assert_eq!(links(&problem), []);
        assert_eq!(text(&problem.alert, "li"), "wrong.");
        assert!(CONTROLS.iter().all(|c| problem.error(c.name).is_none()));
    }
}

#[test]
fn several_errors_are_in_the_order_of_the_form() {
    let failure = Failure::Invalid(vec![
        Error::invalid_input("quantity", "enter a quantity."),
        Error::invalid_input("nowhere", "last."),
        Error::invalid_input("name", "enter a name."),
    ]);
    let problem = problem("/parts", failure, &FORM);
    assert_eq!(
        links(&problem),
        [
            link_to("#part-name", "Name: enter a name."),
            link_to("#part-quantity", "Quantity: enter a quantity."),
        ]
    );
    assert_eq!(text(&problem.alert, "li:last-child"), "last.");
    assert_eq!(error_at(&problem, "name"), "enter a name.");
}

#[test]
fn a_form_with_a_file_asks_for_it_again() {
    let too_large = "the file is larger than 256 MiB. Choose a smaller file.";
    let limit = buhin_core::validate::MAX_FILE_BYTES;
    for (failure, status) in [
        (Failure::Csrf, 403),
        (Failure::TooLarge(limit), 413),
        (Error::invalid_input("notes", "too long").into(), 422),
        (
            error::package_invalid("/parts/0", "no manifest").into(),
            422,
        ),
        (Error::busy().into(), 503),
    ] {
        let problem = problem(PART_PAGE, failure, &FILE_FORM);
        assert_eq!(problem.status, status);
        assert!(title(&problem).ends_with(". Choose the file again."));
        match status {
            413 => assert_eq!(error_at(&problem, "file"), too_large),
            422 => assert_eq!(links(&problem).len(), 1),
            _ => assert_eq!(links(&problem), []),
        }
    }
    let package = error::package_invalid("/parts/0", "no manifest");
    let shown = problem("/sharing/import", package.clone(), &FILE_FORM);
    assert_eq!(error_at(&shown, "file"), "no manifest.");
    assert_eq!(page_status_of(answer_at("/x", package, &FORM)), 422);
    let too_large = answer_at("/x", Failure::TooLarge(limit), &FORM);
    assert_eq!(page_status_of(too_large), 413);
}

#[test]
fn an_old_form_is_shown_again() {
    let problem = problem("/parts", Failure::Csrf, &FORM);
    assert_eq!(problem.status, 403);
    assert_eq!(
        title(&problem),
        "Error: this form was open for too long and nothing was saved. Submit it again."
    );
}

#[test]
fn a_choice_that_is_gone_is_named_beside_every_other_failure() {
    let form = FormPlace {
        gone: &["project"],
        ..FORM
    };
    let gone = link_to(
        "#part-project",
        "Project: this choice is no longer available. Choose again.",
    );
    // The failure keeps its status and its title.
    for (failure, status, starts) in [
        (Failure::Csrf, 403, "Error: this form was open for too long"),
        (Error::busy().into(), 503, "Error: the inventory is busy"),
    ] {
        let problem = problem(PART_PAGE, failure, &form);
        assert_eq!(problem.status, status);
        assert!(title(&problem).starts_with(starts));
        assert_eq!(links(&problem), std::slice::from_ref(&gone));
        assert_eq!(
            error_at(&problem, "project"),
            "this choice is no longer available. Choose again."
        );
    }
    // With errors at other controls it takes its place in the order of the form.
    let invalid = Failure::Invalid(vec![
        Error::invalid_input("reason", "choose what happened."),
        Error::invalid_input("name", "enter a name."),
    ]);
    let several = problem(PART_PAGE, invalid, &form);
    assert_eq!(several.status, 422);
    let hrefs: Vec<_> = links(&several).into_iter().map(|(href, _)| href).collect();
    assert_eq!(hrefs, ["#part-name", "#part-project", "#part-change-use"]);
    // The select shows its first option, so an error about the value would puzzle.
    let other = Error::invalid_input("project", "it is not a slug");
    let other = problem(PART_PAGE, other, &form);
    assert_eq!(links(&other), std::slice::from_ref(&gone));
    // The operation found it too: one error is enough.
    let missing = Error::not_found("project", "lamp");
    assert_eq!(links(&problem(PART_PAGE, missing, &form)), [gone]);
}

#[test]
fn a_choice_that_is_gone_saves_no_form_from_a_broken_store() {
    let form = FormPlace {
        gone: &["project"],
        ..FORM
    };
    let broken = Error::store("corrupt", "x");
    assert_eq!(page_status_of(answer_at(PART_PAGE, broken, &form)), 500);
}

#[test]
fn possible_duplicates_are_links_before_the_checkbox() {
    let candidates = json!([
        { "id": PART, "name": "Resistor", "stock_unit": "pcs", "on_hand": 250 },
        { "id": "x", "name": HOSTILE, "stock_unit": "m", "on_hand": 0 },
        { "id": "incomplete" },
    ]);
    let problem = problem("/parts", error::possible_duplicate(candidates), &FORM);
    assert_eq!(problem.status, 409);
    assert!(problem.allow_duplicate);
    assert!(title(&problem).starts_with("Error: the part was not saved. "));
    assert_eq!(
        links(&problem),
        [
            link_to(PART_PAGE, "Resistor"),
            link_to("/parts/x", HOSTILE),
            link_to(
                "#part-allow_duplicate",
                "This is a different component. Save it anyway."
            ),
        ]
    );
    let first = text(&problem.alert, "li:first-child");
    assert_eq!(first, "Resistor, 250\u{a0}pcs");
    assert_escaped(&problem.alert, 1);
}

#[test]
fn a_unique_key_links_to_the_record_that_has_it() {
    let taken = |existing: Value| {
        Error::conflict(ConflictReason::UniqueKey.as_str(), "it is taken")
            .with_detail("existing", existing)
    };
    let offer = format!("{PART_PAGE}/offers/o1");
    let listing = "this part already has an offer for this listing";
    for (existing, href, name, says) in [
        (
            taken(json!({ "id": PART, "name": "Resistor" })),
            PART_PAGE,
            "Resistor",
            "it is taken",
        ),
        (
            taken(json!({ "id": "p", "slug": "lamp", "name": "Desk lamp" })),
            "/projects/lamp",
            "Desk lamp",
            "it is taken",
        ),
        (
            taken(json!({ "id": "o1", "supplier": "Example Parts", "sku": "C1" })),
            &offer,
            "Example Parts, C1",
            listing,
        ),
        (
            taken(
                json!({ "id": "o1", "supplier": "Example Parts", "url": "https://example.com/1" }),
            ),
            &offer,
            "Example Parts, example.com/1",
            listing,
        ),
    ] {
        let problem = problem(PART_PAGE, existing, &FORM);
        assert_eq!(problem.status, 409);
        assert_eq!(links(&problem), [link_to(href, name)]);
        assert_eq!(text(&problem.alert, "li"), format!("{says}. Open {name}."));
    }
    let hostile = problem(
        "/x",
        taken(json!({ "id": HOSTILE, "name": HOSTILE })),
        &FORM,
    );
    assert_escaped(&hostile.alert, 2);
    let unknown = problem("/x", taken(json!({})), &FORM);
    assert_eq!(text(&unknown.alert, "li"), "it is taken.");
    let file = problem(PART_PAGE, taken(json!({ "filename": "a.png" })), &FILE_FORM);
    assert_eq!(
        error_at(&file, "file"),
        "this part already has another file with this name. Rename your file, or remove the \
         other one first."
    );
}

#[test]
fn an_archived_record_is_the_one_in_the_address_or_a_choice() {
    let archived = Error::conflict(ConflictReason::Archived.as_str(), "`x` is archived");
    let of_address = FormPlace {
        record: Some(Record {
            name: "x",
            archived: true,
        }),
        ..FORM
    };
    for (path, title) in [
        (
            PART_PAGE,
            "Error: this part is archived. Restore it to change it.",
        ),
        (
            "/projects/lamp",
            "Error: this project is archived. Restore it to change it.",
        ),
    ] {
        match answer_at(path, archived.clone(), &of_address) {
            Answer::Record { status, alert } => {
                assert_eq!(status, 409);
                assert_eq!(text(&alert, ".alert-danger > .alert-title"), title);
            }
            other => panic!("{other:?}"),
        }
    }
    let choice = problem(PART_PAGE, archived.clone(), &FORM);
    assert_eq!(choice.status, 409);
    assert_eq!(
        error_at(&choice, "project"),
        "this choice is no longer available. Choose again."
    );
    // A project's form fails because of a part in its BOM.
    let other = problem("/projects/lamp", archived, &FORM);
    assert_eq!(other.status, 409);
    assert!(other.error("project").is_none());
    assert_eq!(text(&other.alert, "li"), "`x` is archived.");
}

#[test]
fn the_other_conflicts() {
    let error = Error::conflict(ConflictReason::ReturnExceedsUse.as_str(), "at most 3");
    let problem = problem(PART_PAGE, error, &FORM);
    assert_eq!(problem.status, 409);
    assert_eq!(error_at(&problem, "quantity"), "at most 3.");
    let exists = Error::conflict(ConflictReason::FileExists.as_str(), "x");
    assert_eq!(page_status_of(answer_at("/sharing", exists, &FORM)), 500);
}

#[test]
fn a_changed_record_links_to_the_fields_that_differ() {
    let form = FormPlace {
        differing: &["quantity", "name"],
        ..FORM
    };
    let problem = problem(PART_PAGE, error::revision_conflict(1, 2), &form);
    assert_eq!(problem.status, 409);
    assert_eq!(
        title(&problem),
        "Error: this record was changed while the form was open, and nothing was saved. \
         Compare the fields below. Saving again replaces the stored values."
    );
    assert_eq!(
        links(&problem),
        [
            link_to("#part-name", "Name: another value is stored now."),
            link_to("#part-quantity", "Quantity: another value is stored now."),
        ]
    );
    // Nothing is wrong with the values.
    assert!(problem.error("name").is_none());
}

#[test]
fn a_reused_key_links_to_what_was_saved() {
    let new = FormPlace {
        record: None,
        ..FORM
    };
    for (path, form, says, link) in [
        (
            "/parts",
            &new,
            "Look for the part in the list.",
            link_to("/parts", "Parts"),
        ),
        (
            "/projects",
            &new,
            "Look for the project in the list.",
            link_to("/projects", "Projects"),
        ),
        // The first submit changed the slug.
        (
            "/projects/lamp",
            &new,
            "Look for the project in the list.",
            link_to("/projects", "Projects"),
        ),
        (
            &format!("{PART_PAGE}/stock"),
            &FORM,
            "Open the record to see it.",
            link_to(PART_PAGE, "Resistor"),
        ),
        (
            "/projects/lamp/bom",
            &FORM,
            "Open the record to see it.",
            link_to("/projects/lamp", "Resistor"),
        ),
    ] {
        let problem = problem(path, Error::idempotency_conflict(), form);
        assert_eq!(problem.status, 409);
        assert_eq!(
            title(&problem),
            format!("Error: this form was already saved with other values. {says}")
        );
        assert_eq!(links(&problem), [link]);
    }
}

#[test]
fn a_shortage_names_the_stock_or_the_parts() {
    let error = error::insufficient_stock(json!([
        { "part_id": PART, "requested": 6, "on_hand": 4, "shortage": 2 }
    ]));
    let id = PART.parse().unwrap();
    let form = FormPlace {
        parts: &[(id, "Resistor", "pcs")],
        ..FORM
    };
    let one = problem(PART_PAGE, error.clone(), &form);
    assert_eq!(one.status, 409);
    assert_eq!(
        error_at(&one, "quantity"),
        "the stock on hand is 4\u{a0}pcs. Enter a smaller quantity."
    );
    let bom = FormPlace {
        not_done: "nothing was taken",
        controls: &[],
        ..form
    };
    let bom = problem("/projects/lamp/take", error, &bom);
    assert_eq!(
        title(&bom),
        "Error: there is not enough stock, and nothing was taken."
    );
    assert_eq!(text(&bom.alert, "li"), "“Resistor”: 2\u{a0}pcs short");

    // An error that names its parts needs nothing from the page.
    let named = error::insufficient_stock(json!([
        { "part_id": PART, "name": "Wire", "stock_unit": "m", "on_hand": 4, "shortage": 2 }
    ]));
    let none = FormPlace {
        not_done: "nothing was taken",
        ..FormPlace::default()
    };
    let named = problem("/projects/lamp/take", named, &none);
    assert_eq!(text(&named.alert, "li"), "“Wire”: 2\u{a0}m short");
}

#[test]
fn a_record_that_is_gone_is_a_choice_or_the_address() {
    let gone = problem(PART_PAGE, Error::not_found("project", "lamp"), &FORM);
    assert_eq!(gone.status, 422);
    assert_eq!(
        error_at(&gone, "project"),
        "this choice is no longer available. Choose again."
    );
    let part = answer_at(PART_PAGE, Error::not_found("part", PART), &FORM);
    assert_eq!(page_status_of(part), 404);
}

#[test]
fn a_busy_store_keeps_the_form() {
    let problem = problem("/parts", Error::busy(), &FORM);
    assert_eq!(problem.status, 503);
    assert_eq!(
        title(&problem),
        "Error: the inventory is busy and nothing was saved. Submit the form again."
    );
    assert_eq!(elements(&problem.alert, "li"), 0);
}

#[test]
fn what_no_form_can_mend_is_an_error_page() {
    for error in [
        Error::io("x"),
        error::unavailable(UnavailableReason::Network, "x"),
        error::unauthorized(UnauthorizedReason::Token, "x"),
        Error::store("corrupt", "x"),
        Error::internal("x"),
        Error::unknown_op(),
        Error::idempotency_key_required("x"),
    ] {
        assert_eq!(page_status_of(answer_at("/parts", error, &FORM)), 500);
    }
}

/// What a new code gets has to be decided here.
#[test]
fn every_code_has_its_answer() {
    for code in error::CODES {
        let (status, is_form) = match code.as_str() {
            "invalid_input" => (422, true),
            "possible_duplicate"
            | "revision_conflict"
            | "idempotency_conflict"
            | "insufficient_stock" => (409, true),
            "busy" => (503, true),
            // A conflict with a reason and a missing choice have tests of their own.
            "conflict" => (409, false),
            "not_found" => (404, false),
            "package_invalid" => (422, false),
            "io"
            | "store"
            | "internal"
            | "unavailable"
            | "unauthorized"
            | "unknown_op"
            | "idempotency_key_required" => (500, false),
            other => panic!("no answer for {other}"),
        };
        match answer_at("/parts", Error::new(*code, "m"), &FORM) {
            Answer::Form(problem) => assert_eq!((problem.status.as_u16(), true), (status, is_form)),
            Answer::Page(page) => assert_eq!((page.status().as_u16(), false), (status, is_form)),
            other => panic!("{code:?}: {other:?}"),
        }
    }
}

#[test]
fn an_address_names_a_record_only_when_it_is_one() {
    let record = |path: &str| At { path, write: true }.record().map(|named| named.href);
    assert_eq!(record(&format!("{PART_PAGE}/stock")).unwrap(), PART_PAGE);
    assert_eq!(record("/projects/lamp").unwrap(), "/projects/lamp");
    for path in [
        "/",
        "/parts",
        "/parts/new",
        "/projects/",
        "/projects/A%22",
        "/stock/lamp",
    ] {
        assert!(record(path).is_none(), "{path}");
    }
}
