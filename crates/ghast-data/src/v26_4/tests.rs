// The shared modern tests over the 26.4 tables.

macro_rules! golden {
    ($f:literal) => {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/golden/26.4/", $f)
    };
}

macro_rules! reports {
    ($f:literal) => {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../.cache/reports-26.4/generated/reports/",
            $f
        )
    };
}

include!("../modern_tests.rs");
