use super::*;
use lexmit_protocol::{
    AcceptedEntry, AcceptedList, DraftProblem, EntryKind, KeepAvailability, KeyProblem, Pair,
    ReviewPlaceholders,
};

fn list(snapshot: &str, entries: &[&[&str]]) -> TranslateList {
    TranslateList {
        snapshot: snapshot.to_owned(),
        locale: "de".into(),
        entries: entries
            .iter()
            .map(|keys| Entry {
                kind: if keys.len() == 1 {
                    EntryKind::Single
                } else {
                    EntryKind::Pair
                },
                keys: keys.iter().map(|key| (*key).to_owned()).collect(),
                positions: Default::default(),
                source: Default::default(),
                placeholders: Default::default(),
                placeholder_tokens: Default::default(),
                counterpart: None,
            })
            .collect(),
    }
}

fn validated(session: &mut Session) -> SaveRequest {
    let request = session.validation_request().unwrap();
    assert!(session.apply_validation(&request, PlanResult::Write));
    session.save_request().unwrap()
}

#[test]
fn navigation_keeps_drafts_and_invalidates_validation() {
    let mut session = Session::new("de");
    session.replace_list(list("one", &[&["one", "many"], &["name"]]));
    assert!(session.select(0));
    session.set_text("one", "ein".into());
    let old = session.validation_request().unwrap();
    assert_eq!(old.drafts()[1].text, "");
    session.skip();
    session.set_text("name", "Name".into());
    assert!(!session.apply_validation(&old, PlanResult::Write));
    session.skip();
    assert!(session.current().is_none());
    session.select(0);
    assert_eq!(session.draft_text("one"), "ein");
    assert!(!session.apply_validation(&old, PlanResult::Write));
    assert!(session.save_request().is_none());
    assert_eq!(session.entries().len(), 2);
}

#[test]
fn every_edit_and_refresh_invalidates_pending_validation() {
    let mut session = Session::new("de");
    session.replace_list(list("old", &[&["a"]]));
    assert!(session.select(0));
    let blank = session.validation_request().unwrap();
    session.set_text("a", "grün".into());
    let before_refresh = session.validation_request().unwrap();
    assert!(!session.apply_validation(&blank, PlanResult::Skip));
    session.replace_list(list("changed", &[&["a"]]));
    assert!(!session.apply_validation(&before_refresh, PlanResult::Write));
    assert_eq!(validated(&mut session).snapshot, "changed");
}

#[test]
fn same_locale_in_another_checkout_cannot_consume_reply() {
    let mut first = Session::new("de");
    let mut other = Session::new("de");
    for session in [&mut first, &mut other] {
        session.replace_list(list("one", &[&["a"]]));
        assert!(session.select(0));
    }
    let old = first.validation_request().unwrap();
    assert!(!other.apply_validation(&old, PlanResult::Write));
}

#[test]
fn saved_keys_advance_and_newer_drafts_survive() {
    let mut session = Session::new("de");
    // The work queue: Review first, then Missing in Lexmit's order.
    session.set_filter(Filter::ToDo);
    session.replace_list(list("one", &[&["skipped"], &["a", "b"], &["next"]]));
    assert!(session.select(0));
    session.skip();
    session.set_text("a", "first".into());
    session.set_text("b", "second".into());
    let sent = validated(&mut session);
    assert!(session.save_request().is_none());
    session.set_text("b", "edited after Save".into());
    let saved = SaveResult::Saved {
        keys: vec!["a".into(), "b".into()],
        snapshot: "two".into(),
    };
    assert!(session.finish_save(&sent, &saved));
    assert!(!session.finish_save(&sent, &saved));
    assert!(session.needs_refresh());
    assert_eq!(session.draft_text("a"), "");
    session.replace_list(list("two", &[&["skipped"], &["next"]]));
    assert_eq!(session.current().unwrap().keys, vec!["next"]);
    let unavailable = session.unavailable_drafts();
    assert_eq!(unavailable.len(), 1);
    assert_eq!(unavailable[0].text, "edited after Save");
}

#[test]
fn failed_save_requires_fresh_list_and_validation_for_retry() {
    let mut session = Session::new("de");
    session.replace_list(list("one", &[&["a"]]));
    assert!(session.select(0));
    session.set_text("a", "Hallo".into());
    let sent = validated(&mut session);
    assert!(session.fail_save(&sent));
    assert!(session.validation_request().is_none());
    assert!(session.save_request().is_none());
    session.replace_list(list("two", &[&["a"]]));
    assert!(session.save_request().is_none());
    assert_eq!(session.draft_text("a"), "Hallo");
    let retry = validated(&mut session);
    assert_eq!(retry.snapshot, "two");
    assert!(!session.fail_save(&sent));
    assert!(session.fail_save(&retry));
    session.replace_list(list("three", &[]));
    assert!(session.current().is_none());
    assert!(session.has_drafts());
    assert_eq!(session.unavailable_drafts()[0].text, "Hallo");
    assert!(session.save_request().is_none());
}

#[test]
fn failed_validation_at_save_preserves_all_forms_and_problems() {
    let mut session = Session::new("de");
    session.replace_list(list("one", &[&["a", "b"]]));
    assert!(session.select(0));
    session.set_text("a", "eins".into());
    session.set_text("b", "zwei".into());
    let sent = validated(&mut session);
    let errors = vec!["whole locale failed validation".to_owned()];
    let result = SaveResult::Rejected {
        errors: errors.clone(),
        snapshot: "one".into(),
    };
    assert!(session.finish_save(&sent, &result));
    assert_eq!(session.validation(), Some(&PlanResult::Rejected { errors }));
    assert_eq!(session.draft_text("a"), "eins");
    assert_eq!(session.draft_text("b"), "zwei");
    assert!(session.save_request().is_none());
}

#[test]
fn overlapping_entries_count_shared_keys_once() {
    assert_eq!(missing_count(&list("one", &[&["a", "b"], &["b", "c"]])), 3);
}

#[test]
fn drafts_remain_available_to_copy_when_a_locale_cannot_be_listed() {
    let mut session = Session::new("de");
    let list = list("one", &[&["a", "b"]]);
    session.replace_list(list.clone());
    assert!(session.select(0));
    session.set_text("a", "eins".into());
    session.set_text("b", "zwei".into());
    assert!(session.unavailable_drafts().is_empty());

    session.fail_list();
    let drafts = session.unavailable_drafts();
    assert_eq!(drafts.len(), 2);
    assert_eq!(drafts[0].text, "eins");
    assert_eq!(drafts[1].text, "zwei");
    assert!(session.save_request().is_none());

    session.replace_list(list);
    assert!(session.unavailable_drafts().is_empty());
    assert_eq!(session.draft_text("a"), "eins");
}

fn searchable_list() -> TranslateList {
    let mut queue = list(
        "before",
        &[
            &["account.title"],
            &["item.one", "item.other"],
            &["save.as"],
            &["quit"],
        ],
    );
    for (entry, values) in queue.entries.iter_mut().zip([
        vec!["Account"],
        vec!["One item", "Save items"],
        vec!["Save as…"],
        vec!["Quit"],
    ]) {
        entry.source.extend(
            entry
                .keys
                .iter()
                .cloned()
                .zip(values.into_iter().map(str::to_owned)),
        );
    }
    queue
}

#[test]
fn search_matches_keys_and_english_in_either_form_without_splitting_pairs() {
    let mut s = Session::new("de");
    s.replace_list(searchable_list());
    assert!(s.set_query("  sAvE  ".into()));
    assert_eq!(s.visible_indices(), &[1, 2]);
    assert!(s.select(1));
    assert_eq!(s.current().unwrap().keys, ["item.one", "item.other"]);
    assert_eq!(s.validation_request().unwrap().drafts().len(), 2);
    assert!(!s.select(0));
    s.set_query("ITEM.oNe".into());
    assert_eq!(s.visible_indices(), &[1]);
    assert!(!s.set_query("ITEM.oNe".into()));
}

#[test]
fn filtering_retains_drafts_and_hides_nonmatching_entries_from_validation_and_save() {
    let mut s = Session::new("de");
    // The work queue: Review first, then Missing in Lexmit's order.
    s.set_filter(Filter::ToDo);
    s.replace_list(searchable_list());
    assert!(s.select(0));
    s.set_text("account.title", "Konto".into());
    let previous = s.validation_request().unwrap();
    s.set_query("not in this queue".into());
    assert!(s.visible_indices().is_empty());
    assert!(s.current().is_none());
    assert!(!s.select(0));
    assert!(!s.skip());
    assert!(!s.set_text("account.title", "ignored".into()));
    assert!(s.validation_request().is_none());
    assert!(!s.apply_validation(&previous, PlanResult::Write));
    assert!(s.save_request().is_none());
    assert!(s.unavailable_drafts().is_empty());
    s.set_query(" ".into());
    assert_eq!(s.visible_indices(), &[0, 1, 2, 3]);
    assert_eq!(s.current_index(), None);
    assert_eq!(s.draft_text("account.title"), "Konto");
}

#[test]
fn skip_and_save_follow_sparse_matches_across_reordering() {
    let mut s = Session::new("de");
    // The work queue: Review first, then Missing in Lexmit's order.
    s.set_filter(Filter::ToDo);
    s.replace_list(list(
        "old",
        &[
            &["match.one"],
            &["other"],
            &["match.two"],
            &["other2"],
            &["match.three"],
        ],
    ));
    s.set_query("match".into());
    assert!(s.select(0));
    s.skip();
    assert_eq!(s.current_index(), Some(2));
    assert_eq!(s.current_visible_index(), Some(1));
    s.set_text("match.two", "zwei".into());
    let sent = validated(&mut s);
    s.finish_save(
        &sent,
        &SaveResult::Saved {
            keys: vec!["match.two".into()],
            snapshot: "new".into(),
        },
    );
    s.replace_list(list(
        "new",
        &[
            &["other2"],
            &["match.four"],
            &["match.one"],
            &["other"],
            &["match.three"],
        ],
    ));
    assert_eq!(s.current().unwrap().keys, ["match.three"]);
    assert_eq!(s.current_visible_index(), Some(2));
    assert!(s.skip());
    assert!(s.current().is_none());
    assert!(!s.skip());
}

#[test]
fn sessions_isolate_search_and_match_a_newly_changed_source_on_refresh() {
    let mut s = Session::new("de");
    s.set_query("Brötchen".into());
    s.replace_list(searchable_list());
    assert!(s.current().is_none());
    let mut updated = searchable_list();
    updated.entries[1]
        .source
        .insert("item.other".into(), "BRÖTCHEN".into());
    s.replace_list(updated);
    assert_eq!(s.visible_indices(), &[1]);
    assert_eq!(s.current_index(), None);

    let mut other = Session::new("de");
    other.replace_list(searchable_list());
    assert!(other.query().is_empty());
    assert_eq!(other.current_index(), None);
}

#[test]
fn large_sparse_filter_keeps_queue_order_and_draft_membership() {
    let keys: Vec<_> = (0..10_000).map(|i| format!("catalog.{i}")).collect();
    let rows: Vec<_> = keys.iter().map(|s| [s.as_str()]).collect();
    let mut entries = list(
        "large",
        &rows.iter().map(|r| r.as_slice()).collect::<Vec<_>>(),
    );
    for i in [111, 5_001, 9_999] {
        let entry = &mut entries.entries[i];
        entry.source.insert(entry.keys[0].clone(), "Needle".into());
    }
    let mut s = Session::new("de");
    s.replace_list(entries);
    assert!(s.select(0));
    s.set_text("catalog.0", "Draft".into());
    s.set_query("needle".into());
    assert_eq!(s.visible_indices(), &[111, 5_001, 9_999]);
    assert!(s.select(111));
    s.skip();
    assert_eq!(s.current_index(), Some(5_001));
    assert!(s.unavailable_drafts().is_empty());
}

fn review(key: &str, source: &str, target: &str) -> ReviewEntry {
    ReviewEntry {
        key: key.into(),
        position: 1,
        source: source.into(),
        last_accepted_source: Some(format!("old {source}")),
        target: target.into(),
        placeholder_tokens: vec![],
        placeholders: ReviewPlaceholders {
            missing: vec![],
            unexpected: vec![],
            missing_tokens: vec![],
            unexpected_tokens: vec![],
            compatible: true,
        },
        unicode: vec![],
        keep: KeepAvailability {
            available: true,
            reason: None,
            remediation: None,
        },
        pairs: vec![],
    }
}

fn reviews(snapshot: &str, entries: Vec<ReviewEntry>) -> ReviewList {
    ReviewList {
        snapshot: snapshot.into(),
        locale: "de".into(),
        entries,
    }
}

#[test]
fn review_rows_come_first_and_filters_split_the_two_worklists() {
    let mut s = Session::new("de");
    // The work queue: Review first, then Missing in Lexmit's order.
    s.set_filter(Filter::ToDo);
    s.replace_list(searchable_list());
    assert!(s.select(0));
    s.replace_reviews(reviews(
        "r1",
        vec![review("menu.save", "Save all", "Alles speichern")],
    ));
    assert_eq!(s.visible_indices(), &[0, 1, 2, 3, 4]);
    // The missing selection survives the review list arriving afterwards.
    assert_eq!(s.current().unwrap().keys, ["account.title"]);
    assert_eq!(s.current_index(), Some(1));
    s.set_filter(Filter::Review);
    assert_eq!(s.visible_indices(), &[0]);
    assert!(s.select(0));
    assert_eq!(s.current_review().unwrap().key, "menu.save");
    s.set_filter(Filter::Missing);
    assert_eq!(s.visible_indices(), &[1, 2, 3, 4]);
    s.set_filter(Filter::ToDo);
    s.set_query("speichern".into());
    assert_eq!(s.visible_indices(), &[0]);
}

#[test]
fn review_keep_needs_no_draft_and_an_edit_is_only_a_difference() {
    let mut s = Session::new("de");
    s.replace_reviews(reviews("r1", vec![review("a", "Open", "Öffnen")]));
    assert!(s.select(0));
    assert_eq!(s.field_text("a"), "Öffnen");
    let keep = s.validation_request().unwrap();
    assert_eq!(
        keep.check,
        Check::Review {
            key: "a".into(),
            action: ReviewAction::Keep,
            text: None
        }
    );
    assert!(!s.has_drafts());

    assert!(s.set_text("a", "Aufmachen".into()));
    assert!(s.has_drafts());
    assert!(!s.apply_validation(&keep, PlanResult::Write));
    let edit = s.validation_request().unwrap();
    assert_eq!(
        edit.check,
        Check::Review {
            key: "a".into(),
            action: ReviewAction::Edit,
            text: Some("Aufmachen".into())
        }
    );
    // Typing the stored text back is no longer an edit.
    assert!(s.set_text("a", "Öffnen".into()));
    assert!(!s.has_drafts());
    s.set_text("a", "".into());
    assert!(s.is_edited("a"));
    assert!(s.revert());
    assert_eq!(s.field_text("a"), "Öffnen");
    assert!(!s.revert());
}

#[test]
fn saving_a_review_uses_the_review_snapshot_and_moves_to_the_next_review() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["missing"]]));
    s.replace_reviews(reviews(
        "r1",
        vec![review("a", "One", "Eins"), review("b", "Two", "Zwei")],
    ));
    s.select(0);
    s.set_text("a", "Ein".into());
    let sent = validated(&mut s);
    assert_eq!(sent.snapshot, "r1");
    s.set_text("a", "typed while saving".into());
    assert!(s.finish_save(
        &sent,
        &SaveResult::Saved {
            keys: vec!["a".into()],
            snapshot: "r2".into()
        }
    ));
    assert!(s.needs_refresh());
    assert_eq!(s.draft_text("a"), "typed while saving");
    s.replace_list(list("t2", &[&["missing"]]));
    assert!(s.needs_refresh());
    s.replace_reviews(reviews("r2", vec![review("b", "Two", "Zwei")]));
    assert!(!s.needs_refresh());
    assert_eq!(s.current_review().unwrap().key, "b");
    assert_eq!(s.unavailable_drafts()[0].text, "typed while saving");
}

#[test]
fn a_review_that_lexmit_cannot_prepare_leaves_missing_entries_usable() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["a"]]));
    assert!(s.select(0));
    s.fail_reviews("history-incomplete".into());
    assert_eq!(s.review_error(), Some("history-incomplete"));
    assert!(!s.needs_refresh());
    s.set_text("a", "A".into());
    assert_eq!(validated(&mut s).snapshot, "t1");
}

#[test]
fn a_rejected_keep_keeps_the_problem_for_its_key() {
    let mut s = Session::new("de");
    s.replace_reviews(reviews("r1", vec![review("a", "{n} mods", "{count} Mods")]));
    assert!(s.select(0));
    let keep = s.validation_request().unwrap();
    let problems = vec![KeyProblem {
        key: "a".into(),
        problem: DraftProblem::PlaceholderMismatch,
    }];
    s.apply_validation(
        &keep,
        PlanResult::Invalid {
            problems: problems.clone(),
        },
    );
    assert!(s.save_request().is_none());
    assert_eq!(s.validation(), Some(&PlanResult::Invalid { problems }));
}

#[test]
fn a_pending_refresh_after_a_save_keeps_other_drafts_in_place() {
    let mut session = Session::new("de");
    session.replace_list(list("one", &[&["a"], &["b"]]));
    assert!(session.select(0));
    session.skip();
    session.set_text("b", "zwei".into());
    session.select(0);
    session.set_text("a", "eins".into());
    let sent = validated(&mut session);
    let saved = SaveResult::Saved {
        keys: vec!["a".into()],
        snapshot: "two".into(),
    };
    assert!(session.finish_save(&sent, &saved));
    assert!(session.needs_refresh());
    // Until the new list arrives, "b" is still a normal draft, not an orphan to copy out.
    assert!(session.unavailable_drafts().is_empty());
    session.replace_list(list("two", &[&["b"]]));
    assert!(session.unavailable_drafts().is_empty());
    assert_eq!(session.draft_text("b"), "zwei");
}

#[test]
fn missing_keys_count_both_forms_of_a_pair() {
    let mut session = Session::new("de");
    session.replace_list(list("one", &[&["one", "other"], &["name"]]));
    assert_eq!(session.entries().len(), 2);
    assert_eq!(session.missing_keys(), 3);
}

#[test]
fn query_counts_follow_the_search_under_any_filter() {
    let mut s = Session::new("de");
    s.replace_list(list("one", &[&["menu.one", "menu.other"], &["name"]]));
    s.replace_reviews(reviews(
        "r1",
        vec![
            review("menu.save", "Save all", "Alles speichern"),
            review("title", "Title", "Titel"),
        ],
    ));
    assert_eq!(counts(&s), (3, 2));
    s.set_filter(Filter::Review);
    s.set_query("menu".into());
    assert_eq!(counts(&s), (2, 1));
    s.set_query("nothing".into());
    assert_eq!(counts(&s), (0, 0));
}

fn counts(s: &Session) -> (usize, usize) {
    let counts = s.query_counts();
    (counts.missing, counts.review)
}

fn accepted_entry(key: &str, source: &str, target: &str) -> AcceptedEntry {
    AcceptedEntry {
        key: key.into(),
        position: 1,
        source: source.into(),
        target: target.into(),
        placeholder_tokens: vec![],
        unicode: vec![],
        pairs: vec![],
    }
}

fn accepted(snapshot: &str, entries: Vec<AcceptedEntry>) -> AcceptedList {
    AcceptedList {
        snapshot: snapshot.into(),
        locale: "de".into(),
        entries,
    }
}

fn count_pair() -> Pair {
    Pair {
        single: "countSingle".into(),
        plural: "count".into(),
    }
}

#[test]
fn all_shows_every_key_in_key_order_and_to_do_keeps_only_the_work() {
    let mut s = Session::new("de");
    assert_eq!(s.filter(), Filter::All);
    s.replace_list(list("t1", &[&["missing"]]));
    s.replace_reviews(reviews("r1", vec![review("changed", "New", "Alt")]));
    assert!(!s.wants_accepted());
    s.replace_accepted(accepted(
        "a1",
        vec![
            accepted_entry("title", "Mods", "Mods"),
            accepted_entry("quit", "Quit", "Beenden"),
        ],
    ));
    assert!(s.wants_accepted());
    // Rows 0 changed (Review), 1 missing, 2 title and 3 quit (Accepted), by key.
    assert_eq!(s.visible_indices(), &[0, 1, 3, 2]);
    assert_eq!(
        s.query_counts(),
        QueryCounts {
            all: 4,
            missing: 1,
            review: 1,
            accepted: 2
        }
    );
    assert!(s.select(3));
    assert_eq!(s.current_visible_index(), Some(2));
    assert!(s.skip());
    assert_eq!(s.current_accepted().unwrap().key, "title");

    assert!(s.set_filter(Filter::ToDo));
    assert_eq!(s.visible_indices(), &[0, 1]);
    assert!(s.set_filter(Filter::Accepted));
    assert_eq!(s.visible_indices(), &[2, 3]);
    assert!(s.set_query("beend".into()));
    assert_eq!(s.visible_indices(), &[3]);
    assert_eq!(
        s.query_counts(),
        QueryCounts {
            all: 1,
            missing: 0,
            review: 0,
            accepted: 1
        }
    );
    assert!(s.set_filter(Filter::ToDo));
    assert!(s.visible_indices().is_empty());
    assert!(s.set_filter(Filter::All));
    assert_eq!(s.visible_indices(), &[3]);
}

#[test]
fn saving_in_all_moves_on_even_when_the_saved_row_stays_listed() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["b.missing"]]));
    s.replace_accepted(accepted(
        "a1",
        vec![
            accepted_entry("a.quit", "Quit", "Beenden"),
            accepted_entry("c.save", "Save", "Sichern"),
        ],
    ));
    // Key order: a.quit, b.missing, c.save.
    assert!(s.select(1));
    assert_eq!(s.current_accepted().unwrap().key, "a.quit");
    s.set_text("a.quit", "Schließen".into());
    let sent = validated(&mut s);
    assert!(s.finish_save(
        &sent,
        &SaveResult::Saved {
            keys: vec!["a.quit".into()],
            snapshot: "a2".into()
        }
    ));
    s.replace_list(list("t2", &[&["b.missing"]]));
    s.replace_accepted(accepted(
        "a2",
        vec![
            accepted_entry("a.quit", "Quit", "Schließen"),
            accepted_entry("c.save", "Save", "Sichern"),
        ],
    ));
    assert_eq!(s.current().unwrap().keys, ["b.missing"]);

    // A translated Missing row comes back as Accepted in place; the selection moves on.
    s.set_text("b.missing", "Fehlt".into());
    let sent = validated(&mut s);
    assert!(s.finish_save(
        &sent,
        &SaveResult::Saved {
            keys: vec!["b.missing".into()],
            snapshot: "t3".into()
        }
    ));
    s.replace_list(list("t3", &[]));
    s.replace_accepted(accepted(
        "a3",
        vec![
            accepted_entry("a.quit", "Quit", "Schließen"),
            accepted_entry("b.missing", "Missing", "Fehlt"),
            accepted_entry("c.save", "Save", "Sichern"),
        ],
    ));
    assert_eq!(s.current_accepted().unwrap().key, "c.save");
    let keys: Vec<_> = s
        .visible_indices()
        .iter()
        .map(|&i| s.item(i).unwrap().keys()[0].to_owned())
        .collect();
    assert_eq!(keys, ["a.quit", "b.missing", "c.save"]);
}

#[test]
fn an_accepted_edit_is_a_difference_from_the_stored_text_and_saves_with_its_snapshot() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["missing"]]));
    s.replace_accepted(accepted(
        "a1",
        vec![
            accepted_entry("quit", "Quit", "Beenden"),
            accepted_entry("save", "Save", "Sichern"),
        ],
    ));
    s.set_filter(Filter::Accepted);
    assert!(s.select(1));
    assert_eq!(s.field_text("quit"), "Beenden");
    // Unchanged text still goes to Lexmit, which answers Skip.
    assert_eq!(
        s.validation_request().unwrap().check,
        Check::Accepted {
            key: "quit".into(),
            text: "Beenden".into()
        }
    );
    assert!(!s.set_text("quit", "Beenden".into()));
    assert!(s.set_text("quit", "Schließen".into()));
    assert!(s.is_edited("quit"));
    assert!(s.revert());
    assert!(!s.is_edited("quit"));
    assert!(s.set_text("quit", "Schließen".into()));

    let sent = validated(&mut s);
    assert_eq!(sent.snapshot, "a1");
    assert_eq!(
        sent.check,
        Check::Accepted {
            key: "quit".into(),
            text: "Schließen".into()
        }
    );
    assert!(s.finish_save(
        &sent,
        &SaveResult::Saved {
            keys: vec!["quit".into()],
            snapshot: "a2".into()
        }
    ));
    assert!(!s.is_edited("quit"));
    // The file changed, so every list needs a fresh snapshot, Accepted included.
    assert!(s.needs_refresh());
    s.replace_list(list("t2", &[&["missing"]]));
    assert!(s.needs_refresh());
    s.replace_accepted(accepted(
        "a2",
        vec![
            accepted_entry("quit", "Quit", "Schließen"),
            accepted_entry("save", "Save", "Sichern"),
        ],
    ));
    assert!(!s.needs_refresh());
    // The saved row stays listed, and Save moves on to the next one.
    assert_eq!(s.current_accepted().unwrap().key, "save");
}

#[test]
fn a_review_required_refusal_keeps_the_accepted_draft() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[]));
    s.replace_accepted(accepted(
        "a1",
        vec![accepted_entry("quit", "Quit", "Beenden")],
    ));
    s.set_filter(Filter::Accepted);
    assert!(s.select(0));
    s.set_text("quit", "Quit".into());
    let request = s.validation_request().unwrap();
    let refused = PlanResult::Invalid {
        problems: vec![KeyProblem {
            key: "quit".into(),
            problem: DraftProblem::ReviewRequired,
        }],
    };
    assert!(s.apply_validation(&request, refused.clone()));
    assert_eq!(s.validation(), Some(&refused));
    assert!(s.save_request().is_none());
    assert_eq!(s.draft_text("quit"), "Quit");
}

#[test]
fn a_failed_accepted_list_leaves_the_work_lists_usable() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["missing"]]));
    assert!(s.select(0));
    s.fail_accepted("no accepted".into());
    assert_eq!(s.accepted_error(), Some("no accepted"));
    assert_eq!(s.current().unwrap().keys, ["missing"]);
    assert!(!s.needs_refresh());
}

#[test]
fn pairs_name_the_other_form_and_reveal_opens_it_in_all() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["missing"]]));
    let mut changed = review("count", "{count} mods installed", "{count} Mods");
    changed.pairs = vec![count_pair()];
    s.replace_reviews(reviews("r1", vec![changed]));
    let mut single = accepted_entry("countSingle", "One mod", "Ein Mod");
    single.pairs = vec![count_pair()];
    s.replace_accepted(accepted(
        "a1",
        vec![accepted_entry("title", "Mods", "Mods"), single],
    ));
    assert!(s.select(0));
    assert_eq!(s.current_item().unwrap().partners(), ["countSingle"]);
    assert_eq!(s.row_of("countSingle"), Some(3));
    // A search that hides the other form is cleared, and All shows it.
    assert!(s.set_query("installed".into()));
    assert!(s.reveal("countSingle"));
    assert_eq!(s.filter(), Filter::All);
    assert_eq!(s.query(), "");
    assert_eq!(s.current_accepted().unwrap().key, "countSingle");
    assert_eq!(s.current_item().unwrap().partners(), ["count"]);
    // From a filter that hides it, too.
    assert!(s.set_filter(Filter::Accepted));
    assert!(s.reveal("count"));
    assert_eq!(s.filter(), Filter::All);
    assert_eq!(s.current_review().unwrap().key, "count");
    // A search that still shows it is kept.
    assert!(s.set_query("count".into()));
    assert!(s.reveal("countSingle"));
    assert_eq!(s.query(), "count");
    assert!(!s.reveal("nowhere"));
}

#[test]
fn clearing_accepted_drops_its_rows_and_snapshot_and_leaves_its_filter() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["missing"]]));
    s.replace_accepted(accepted(
        "a1",
        vec![accepted_entry("quit", "Quit", "Beenden")],
    ));
    s.set_filter(Filter::Accepted);
    assert!(s.select(1));
    s.set_text("quit", "Schließen".into());
    s.clear_accepted();
    assert!(!s.wants_accepted());
    assert_eq!(s.filter(), Filter::All);
    assert_eq!(s.visible_indices(), &[0]);
    assert_eq!(s.current_index(), None);
    // The draft is no longer reachable from a row, so it stays available to copy.
    assert_eq!(s.unavailable_drafts()[0].text, "Schließen");
}

#[test]
fn a_failed_accepted_refresh_does_not_keep_the_old_snapshot() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[]));
    s.replace_accepted(accepted(
        "a1",
        vec![accepted_entry("quit", "Quit", "Beenden")],
    ));
    s.set_filter(Filter::Accepted);
    assert!(s.select(0));
    s.set_text("quit", "Schließen".into());
    s.invalidate_list();
    s.replace_list(list("t2", &[]));
    s.fail_accepted("timed out".into());
    assert!(s.validation_request().is_none());
    assert_eq!(s.accepted_error(), Some("timed out"));
}

#[test]
fn a_missing_failure_keeps_listed_accepted_drafts_editable() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["missing"]]));
    s.replace_accepted(accepted(
        "a1",
        vec![accepted_entry("quit", "Quit", "Beenden")],
    ));
    assert!(s.select(0));
    s.set_text("missing", "Fehlt".into());
    s.set_filter(Filter::Accepted);
    assert!(s.select(1));
    s.set_text("quit", "Schließen".into());
    s.fail_list();
    s.replace_accepted(accepted(
        "a2",
        vec![accepted_entry("quit", "Quit", "Beenden")],
    ));
    let unavailable: Vec<_> = s.unavailable_drafts().into_iter().map(|d| d.key).collect();
    assert_eq!(unavailable, ["missing"]);
    assert!(s.validation_request().is_some());
}

#[test]
fn a_missing_failure_keeps_listed_review_rows_and_their_drafts_reachable() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["missing"]]));
    s.replace_reviews(reviews("r1", vec![review("changed", "New", "Alt")]));
    s.select(0);
    s.set_text("changed", "Neu".into());
    s.fail_list();
    s.replace_reviews(reviews("r2", vec![review("changed", "New", "Alt")]));
    assert!(s.reviews_listed());
    assert!(s.unavailable_drafts().is_empty());
    assert!(s.set_filter(Filter::Review));
    assert_eq!(s.field_text("changed"), "Neu");
    assert!(s.validation_request().is_some());
}

#[test]
fn a_pair_link_to_a_row_from_a_failed_list_cannot_open() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["count"]]));
    let mut single = accepted_entry("countSingle", "One mod", "Ein Mod");
    single.pairs = vec![count_pair()];
    s.replace_accepted(accepted("a1", vec![single]));
    assert!(s.can_reveal("count"));
    s.fail_list();
    s.replace_accepted(accepted("a2", s.accepted().to_vec()));
    assert!(!s.can_reveal("count"));
    assert!(s.can_reveal("countSingle"));
    s.set_filter(Filter::Accepted);
    assert!(!s.reveal("count"));
    assert_eq!(s.filter(), Filter::Accepted);
}

#[test]
fn a_current_accepted_row_wins_over_a_cached_missing_row_for_the_same_key() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["count"]]));
    s.replace_accepted(accepted("a1", vec![]));
    s.fail_list();
    s.replace_accepted(accepted(
        "a2",
        vec![accepted_entry("count", "{count} mods", "{count} Mods")],
    ));
    let row = s.row_of("count").unwrap();
    assert!(matches!(s.item(row), Some(Item::Accepted(_))));
    assert!(s.can_reveal("count"));
    assert!(s.reveal("count"));
    assert_eq!(s.current_accepted().unwrap().key, "count");
}

#[test]
fn all_leaves_out_missing_rows_from_a_failed_list_but_keeps_their_drafts() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["count"], &["title"]]));
    s.replace_accepted(accepted("a1", vec![]));
    assert!(s.select(1));
    s.set_text("title", "Titel".into());
    s.fail_list();
    s.replace_accepted(accepted(
        "a2",
        vec![accepted_entry("count", "{count} mods", "{count} Mods")],
    ));
    // Only the current Accepted row for `count`, not the cached Missing one too.
    assert_eq!(s.visible_indices(), &[2]);
    assert_eq!(s.query_counts().all, 1);
    assert_eq!(s.current_index(), None);
    assert!(s.select(2));
    assert_eq!(s.current_accepted().unwrap().key, "count");
    assert_eq!(s.unavailable_drafts()[0].text, "Titel");
    // To do and Missing still show the cached rows, under the list's error.
    assert!(s.set_filter(Filter::Missing));
    assert_eq!(s.visible_indices(), &[0, 1]);
}

#[test]
fn a_save_with_nothing_after_it_closes_the_row() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[]));
    s.replace_accepted(accepted(
        "a1",
        vec![
            accepted_entry("a", "A", "Ah"),
            accepted_entry("b", "B", "Beh"),
        ],
    ));
    assert!(s.select(1));
    s.set_text("b", "Be".into());
    let sent = validated(&mut s);
    assert!(s.finish_save(
        &sent,
        &SaveResult::Saved {
            keys: vec!["b".into()],
            snapshot: "a2".into()
        }
    ));
    s.replace_list(list("t2", &[]));
    s.replace_accepted(accepted(
        "a2",
        vec![
            accepted_entry("a", "A", "Ah"),
            accepted_entry("b", "B", "Be"),
        ],
    ));
    assert_eq!(s.current_index(), None);
    assert_eq!(s.visible_indices().len(), 2);
}

#[test]
fn a_closed_row_stays_closed_while_the_saved_key_moves_to_accepted() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["only"]]));
    s.replace_accepted(accepted("a1", vec![]));
    assert!(s.select(0));
    s.set_text("only", "Einzig".into());
    let sent = validated(&mut s);
    assert!(s.finish_save(
        &sent,
        &SaveResult::Saved {
            keys: vec!["only".into()],
            snapshot: "t2".into()
        }
    ));
    // Missing refreshes first and All is empty for a moment.
    s.replace_list(list("t2", &[]));
    assert!(s.visible_indices().is_empty());
    s.replace_accepted(accepted(
        "a2",
        vec![accepted_entry("only", "Only", "Einzig")],
    ));
    assert_eq!(s.visible_indices().len(), 1);
    assert_eq!(s.current_index(), None);
    // Switching filters keeps the row closed.
    assert!(s.set_filter(Filter::Accepted));
    assert_eq!(s.current_index(), None);
    assert!(s.select(0));
    assert_eq!(s.current_accepted().unwrap().key, "only");
}

#[test]
fn browse_mode_lists_every_row_without_opening_one() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["b"], &["d"]]));
    s.replace_reviews(reviews("r1", vec![review("c", "C", "Ceh")]));
    s.replace_accepted(accepted("a1", vec![accepted_entry("a", "A", "Ah")]));
    assert_eq!(s.visible_indices().len(), 4);
    assert_eq!(s.current_index(), None);
    assert!(s.validation_request().is_none());
    // Neither a filter nor a search picks a row.
    assert!(s.set_filter(Filter::ToDo));
    assert_eq!(s.current_index(), None);
    assert!(s.set_query("d".into()));
    assert_eq!(s.current_index(), None);
    assert!(s.set_query(String::new()));
    assert!(s.set_filter(Filter::All));
    assert_eq!(s.current_index(), None);
    // A later refresh of every list still opens nothing.
    s.replace_list(list("t2", &[&["b"], &["d"]]));
    s.replace_reviews(reviews("r2", vec![review("c", "C", "Ceh")]));
    assert_eq!(s.current_index(), None);
}

#[test]
fn browse_mode_closes_a_row_its_search_hides_and_keeps_the_draft() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["alpha"], &["beta"]]));
    assert!(s.select(0));
    s.set_text("alpha", "Alpha".into());
    // A search that still shows the row keeps it open.
    assert!(s.set_query("alp".into()));
    assert_eq!(s.current().unwrap().keys, vec!["alpha"]);
    assert!(s.set_query("beta".into()));
    assert_eq!(s.current_index(), None);
    assert!(s.save_request().is_none());
    assert!(s.set_query(String::new()));
    assert_eq!(s.current_index(), None);
    assert!(s.select(0));
    assert_eq!(s.field_text("alpha"), "Alpha");
}

#[test]
fn deselect_keeps_drafts_and_a_refresh_does_not_reopen_the_row() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["a"], &["b"]]));
    assert!(s.select(1));
    s.set_text("b", "Beh".into());
    let request = s.validation_request().unwrap();
    assert!(s.deselect());
    assert!(!s.deselect());
    assert_eq!(s.current_index(), None);
    assert!(!s.apply_validation(&request, PlanResult::Write));
    assert!(s.save_request().is_none());
    s.replace_list(list("t2", &[&["a"], &["b"]]));
    assert_eq!(s.current_index(), None);
    assert_eq!(s.draft_text("b"), "Beh");
    assert!(s.unavailable_drafts().is_empty());
}

#[test]
fn browse_mode_keeps_the_save_and_skip_flow() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["a"], &["b"], &["c"]]));
    assert!(s.select(0));
    s.set_text("a", "Ah".into());
    let sent = validated(&mut s);
    assert!(s.finish_save(
        &sent,
        &SaveResult::Saved {
            keys: vec!["a".into()],
            snapshot: "t2".into()
        }
    ));
    s.replace_list(list("t2", &[&["b"], &["c"]]));
    assert_eq!(s.current().unwrap().keys, vec!["b"]);
    assert!(s.skip());
    assert_eq!(s.current().unwrap().keys, vec!["c"]);
    assert!(s.skip());
    assert_eq!(s.current_index(), None);
}

#[test]
fn browse_mode_moves_on_from_a_row_removed_elsewhere_but_never_wraps_to_the_top() {
    let mut s = Session::new("de");
    s.replace_list(list("t1", &[&["a"], &["b"], &["c"]]));
    assert!(s.select(1));
    s.replace_list(list("t2", &[&["a"], &["c"]]));
    assert_eq!(s.current().unwrap().keys, vec!["c"]);
    s.replace_list(list("t3", &[&["a"]]));
    assert_eq!(s.current_index(), None);
}
