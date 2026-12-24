//! G22: the main line, what waits and an interrupted write once more, while the pages of the App
//! are open on both machines. Reading neither gets into the way nor sees anything it should not.
use crate::{
    freeze::freeze,
    killed::{cut_short, many_pages},
    lab::{Pair, SHARED, TWO},
    mainline::mainline,
    record::Case,
};
use serde_json::json;

fn looked_at(id: &'static str, pair: Pair, body: fn(&mut Case, &Pair)) {
    let mut case = Case::new(id);
    let looks = [&pair.a, &pair.b].map(|m| m.looked_at());
    body(&mut case, &pair);
    for look in looks {
        let (answers, mut refused) = look.end();
        assert!(answers > 20, "{answers}");
        // Somebody writes at that moment, or a write was cut short and nobody finished it yet.
        refused.retain(|e| {
            !["busy:", "journal_pending:"]
                .iter()
                .any(|c| e.starts_with(c))
        });
        case.fact("what could not be read", json!([]), json!(refused));
    }
}

#[test]
fn the_main_line_goes_on_while_somebody_looks() {
    looked_at("G22-G1", Pair::new(), mainline);
}

#[test]
fn what_waits_goes_on_waiting_while_somebody_looks() {
    looked_at("G22-G9", Pair::sharing(&SHARED, &TWO), freeze);
}

#[test]
fn a_write_cut_short_is_recovered_while_somebody_looks() {
    looked_at("G22-G7", many_pages(), cut_short);
}
