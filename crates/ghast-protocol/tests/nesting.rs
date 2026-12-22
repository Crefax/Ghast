//! Types that contain themselves (an item in a bundle in a bundle, an effect behind an effect)
//! are read by recursion, and a server chooses the depth. A stack overflow aborts the whole
//! process, so too deep a value has to be a [`DecodeError`]. Every read runs on a 2 MiB stack,
//! what a tokio worker has.
#![cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]

use bytes::{Bytes, BytesMut};
use ghast_protocol::Decode;
use ghast_protocol::codec::{DecodeResult, McWrite, Reader};
use ghast_protocol::types::slot::v775::ItemStack;

/// Far beyond any stack; still a packet of less than 1 MiB.
const HOSTILE: usize = 100_000;
/// As deep as a player can build (16 bundles in a container), with room; it has to be read.
const LEGAL: usize = 20;

/// The start of a slot with one added component: count, item id, added, removed.
const ITEM: [i32; 4] = [1, 1, 1, 0];

fn varints(w: &mut BytesMut, v: &[i32]) {
    for &v in v {
        w.put_varint(v);
    }
}

/// A slot holding a bundle in a bundle, `depth` times; the innermost item is plain.
fn bundles(bundle_contents: i32, depth: usize) -> Bytes {
    let mut w = BytesMut::new();
    varints(&mut w, &ITEM);
    for _ in 1..depth {
        varints(&mut w, &[bundle_contents, 1]);
        varints(&mut w, &ITEM);
    }
    varints(&mut w, &[bundle_contents, 1, 1, 1, 0, 0]);
    w.freeze()
}

/// A slot holding a potion whose effect hides an effect, `depth` times.
fn effects(potion_contents: i32, depth: usize) -> Bytes {
    let mut w = BytesMut::new();
    varints(&mut w, &ITEM);
    // No potion, no colour, one effect (its type), then the details.
    varints(&mut w, &[potion_contents, 0, 0, 1, 1]);
    for i in 0..=depth {
        // Amplifier, duration, three flags, "hides another one".
        varints(&mut w, &[0, 1, 0, 0, 0, i32::from(i < depth)]);
    }
    // No custom name.
    varints(&mut w, &[0]);
    w.freeze()
}

/// Runs `read` on a small stack; the error, or `None` once every byte was read.
fn on_small_stack<T: 'static>(
    b: Bytes,
    read: fn(&mut Reader<'_>) -> DecodeResult<T>,
) -> Option<String> {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let mut r = Reader::new(&b);
            match read(&mut r) {
                Ok(_) => {
                    assert_eq!(r.remaining(), 0, "bytes left over");
                    None
                }
                Err(e) => Some(e.to_string()),
            }
        })
        .unwrap()
        .join()
        .unwrap()
}

fn check<T: 'static>(
    what: &str,
    read: fn(&mut Reader<'_>) -> DecodeResult<T>,
    bundle: i32,
    potion: i32,
) {
    for (kind, legal, hostile) in [
        ("bundles", bundles(bundle, LEGAL), bundles(bundle, HOSTILE)),
        ("effects", effects(potion, LEGAL), effects(potion, HOSTILE)),
    ] {
        assert_eq!(on_small_stack(legal, read), None, "{what}: legal {kind}");
        let e = on_small_stack(hostile, read);
        assert!(
            e.as_deref().is_some_and(|e| e.contains("nest")),
            "{what}: hostile {kind}: {e:?}"
        );
    }
}

macro_rules! version {
    ($name:ident, $feature:literal, $defs:ident, $read:ident, $bundle:literal, $potion:literal) => {
        #[cfg(feature = $feature)]
        #[test]
        fn $name() {
            use ghast_protocol::defs::$defs::types::Slot;
            check("lazy", ItemStack::$read, $bundle, $potion);
            check("skip", Slot::skip, $bundle, $potion);
            check("decode", <Slot as Decode>::decode, $bundle, $potion);

            // A recipe's display: `with_any_potion` of `with_any_potion` of ... `empty`.
            use ghast_protocol::defs::$defs::play::clientbound::SlotDisplay;
            let display = |depth| {
                let mut b = vec![2u8; depth];
                b.push(0);
                on_small_stack(b.into(), <SlotDisplay as Decode>::decode)
            };
            assert_eq!(display(LEGAL), None);
            assert!(display(HOSTILE).is_some_and(|e| e.contains("nest")));
        }
    };
}

version!(nested_items_26_1, "v26_1", p775, read, 50, 51);
version!(nested_items_26_2, "v26_2", p776, read_776, 50, 51);
version!(nested_items_26_3, "v26_3", p777, read_777, 52, 53);
version!(nested_items_26_4, "v26_4", p778, read_778, 53, 54);
