use kartta_graph::confidence::{
    self, Certainty, FIRST_PARTY, IMPORT, PARENT_DIR, SAME_DIR, SAME_FILE, UNIQUE,
};

#[test]
fn a_confidence_from_the_same_file_tier_up_is_certain_and_unmarked() {
    assert_eq!(Certainty::of(IMPORT), Certainty::Certain);
    assert_eq!(Certainty::of(SAME_FILE), Certainty::Certain);
    assert_eq!(Certainty::of(SAME_FILE).mark(), None);
}

#[test]
fn a_confidence_from_the_same_directory_tier_up_to_below_the_same_file_tier_is_likely() {
    assert_eq!(Certainty::of(SAME_FILE - 1), Certainty::Likely);
    assert_eq!(Certainty::of(confidence::PACKAGE), Certainty::Likely);
    assert_eq!(Certainty::of(UNIQUE), Certainty::Likely);
    assert_eq!(Certainty::of(SAME_DIR), Certainty::Likely);
    assert_eq!(Certainty::of(SAME_DIR).mark(), Some("likely"));
}

#[test]
fn a_confidence_below_the_same_directory_tier_is_a_guess() {
    assert_eq!(Certainty::of(SAME_DIR - 1), Certainty::Guess);
    assert_eq!(Certainty::of(PARENT_DIR), Certainty::Guess);
    assert_eq!(Certainty::of(FIRST_PARTY), Certainty::Guess);
    assert_eq!(Certainty::of(0).mark(), Some("guess"));
}
