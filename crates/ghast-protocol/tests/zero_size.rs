//! Array elements that take no bytes: the input does not bound how many there are, so a small
//! packet could ask for any amount of memory. 1.16.5's shaped recipes have them (the rows of a
//! recipe of width 0).
#![cfg(feature = "v1_16_5")]

use bytes::{Bytes, BytesMut};
use ghast_protocol::codec::{McWrite, decode_exact};
use ghast_protocol::v1_16_5::play::clientbound::{DeclareRecipes, DeclareRecipesRecipesData};

/// `n` shaped recipes of the given size with empty ingredients and no result.
fn recipes(n: i32, width: i32, height: i32) -> Bytes {
    let mut w = BytesMut::new();
    w.put_varint(n);
    for _ in 0..n {
        w.put_string("minecraft:crafting_shaped").unwrap();
        w.put_string("a").unwrap();
        w.put_varint(width);
        w.put_varint(height);
        w.put_string("").unwrap();
        for _ in 0..width * height {
            w.put_varint(0);
        }
        w.extend_from_slice(&[0]);
    }
    w.freeze()
}

/// The rows of all recipes, `None` when the packet is refused.
fn rows(b: &Bytes) -> Option<usize> {
    let p = decode_exact::<DeclareRecipes>(b).ok()?;
    let rows = p.recipes.iter().map(|r| match &r.data {
        DeclareRecipesRecipesData::CraftingShaped(s) => s.ingredients.len(),
        other => panic!("{other:?}"),
    });
    Some(rows.sum())
}

#[test]
fn rows_of_no_bytes_are_limited_for_the_whole_packet() {
    // 65536 rows (1.5 MiB) for 34 bytes, 40 times.
    let b = recipes(40, 0, 65536);
    assert!(b.len() < 2000);
    assert_eq!(rows(&b), None);
    // A few are harmless; vanilla reads them.
    assert_eq!(rows(&recipes(40, 0, 3)), Some(120));
}

#[test]
fn rows_with_bytes_do_not_count() {
    // More rows than the limit, but every one of them is in the packet.
    assert_eq!(rows(&recipes(30_000, 3, 3)), Some(90_000));
    assert_eq!(rows(&recipes(70_000, 1, 1)), Some(70_000));
}
